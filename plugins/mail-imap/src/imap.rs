//! IMAP connections over async-imap: TLS (rustls, webpki roots), STARTTLS or plain.

use crate::config::{Account, Security};
use async_imap::error::Error as ImapError;
use async_imap::imap_proto::{MailboxDatum, NameAttribute, Response, Status};
use async_imap::types::{Fetch, Mailbox};
use async_imap::{Client, Session};
use futures_util::TryStreamExt;
use std::fmt;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::TlsConnector;

/// Time allowed for one command or for connecting and logging in.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

pub enum Stream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Stream::Plain(_) => "Stream::Plain",
            Stream::Tls(_) => "Stream::Tls",
        })
    }
}

impl AsyncRead for Stream {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Stream::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Stream::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Stream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Stream::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Stream::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Stream::Plain(s) => Pin::new(s).poll_flush(cx),
            Stream::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Stream::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Stream::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

pub type Imap = Session<Stream>;

#[derive(Debug)]
pub enum Failure {
    /// The server refused the login.
    Auth(String),
    /// Anything else: network, TLS, protocol.
    Other(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Auth(m) => write!(f, "login refused: {m}"),
            Failure::Other(m) => f.write_str(m),
        }
    }
}

impl From<ImapError> for Failure {
    fn from(e: ImapError) -> Self {
        Failure::Other(e.to_string())
    }
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Failure::Other(e.to_string())
    }
}

impl From<Failure> for axon_kernel::Error {
    fn from(f: Failure) -> Self {
        axon_kernel::Error::plugin(f)
    }
}

fn tls_config() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
            Arc::new(
                ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .expect("the default protocol versions are supported")
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            )
        })
        .clone()
}

async fn tls(host: &str, tcp: TcpStream) -> Result<Stream, Failure> {
    let name = ServerName::try_from(host.to_string()).map_err(|e| Failure::Other(format!("{host}: {e}")))?;
    let s = TlsConnector::from(tls_config()).connect(name, tcp).await?;
    Ok(Stream::Tls(Box::new(s)))
}

async fn greeting(client: &mut Client<Stream>) -> Result<(), Failure> {
    match client.read_response().await? {
        Some(r) => match r.parsed() {
            Response::Data { status: Status::Ok | Status::PreAuth, .. } => Ok(()),
            other => Err(Failure::Other(format!("unexpected greeting: {other:?}"))),
        },
        None => Err(Failure::Other("the server closed the connection".into())),
    }
}

/// What the account logs in with.
pub enum Login {
    Password(String),
    /// An OAuth access token, given as XOAUTH2.
    Token(String),
}

/// XOAUTH2 (RFC 7628's predecessor that Gmail and Outlook speak): the user and the token
/// at once. A server that refuses sends its reason as a challenge and waits for an empty
/// answer before saying NO.
struct XOAuth2<'a> {
    user: &'a str,
    token: &'a str,
    sent: bool,
}

impl async_imap::Authenticator for XOAuth2<'_> {
    type Response = String;
    fn process(&mut self, _: &[u8]) -> String {
        if std::mem::replace(&mut self.sent, true) {
            return String::new();
        }
        format!("user={}\x01auth=Bearer {}\x01\x01", self.user, self.token)
    }
}

/// Connects and logs in.
pub async fn connect(acc: &Account, login: &Login) -> Result<Imap, Failure> {
    match tokio::time::timeout(COMMAND_TIMEOUT, connect_inner(acc, login)).await {
        Ok(r) => r,
        Err(_) => Err(Failure::Other(format!("{}:{} did not answer", acc.imap_host, acc.imap_port))),
    }
}

async fn connect_inner(acc: &Account, login: &Login) -> Result<Imap, Failure> {
    let host = acc.imap_host.trim();
    let tcp = TcpStream::connect((host, acc.imap_port)).await?;
    let client = match acc.imap_security {
        Security::Tls => {
            let mut c = Client::new(tls(host, tcp).await?);
            greeting(&mut c).await?;
            c
        }
        Security::Starttls => {
            let mut c = Client::new(Stream::Plain(tcp));
            greeting(&mut c).await?;
            c.run_command_and_check_ok("STARTTLS", None).await?;
            let Stream::Plain(tcp) = c.into_inner() else {
                unreachable!("a plain stream before STARTTLS")
            };
            Client::new(tls(host, tcp).await?)
        }
        Security::None => {
            let mut c = Client::new(Stream::Plain(tcp));
            greeting(&mut c).await?;
            c
        }
    };
    let logged_in = match login {
        Login::Password(password) => client.login(acc.login(), password).await,
        Login::Token(token) => client.authenticate("XOAUTH2", XOAuth2 { user: acc.login(), token, sent: false }).await,
    };
    logged_in.map_err(|(e, _)| match e {
        ImapError::No(m) | ImapError::Bad(m) => Failure::Auth(m),
        other => Failure::Other(other.to_string()),
    })
}

pub async fn select(s: &mut Imap, folder: &str) -> Result<Mailbox, Failure> {
    Ok(s.select(folder).await?)
}

pub async fn examine(s: &mut Imap, folder: &str) -> Result<Mailbox, Failure> {
    Ok(s.examine(folder).await?)
}

pub async fn uid_fetch(s: &mut Imap, set: &str, query: &str) -> Result<Vec<Fetch>, Failure> {
    let stream = s.uid_fetch(set, query).await?;
    let mut out: Vec<Fetch> = stream.try_collect().await?;
    out.sort_by_key(|f| f.uid);
    Ok(out)
}

pub fn unread(f: &Fetch) -> bool {
    !f.flags().any(|fl| matches!(fl, async_imap::types::Flag::Seen))
}

pub fn internal_ms(f: &Fetch) -> Option<i64> {
    f.internal_date().map(|d| d.timestamp_millis())
}

/// A search key's argument.
pub enum Arg {
    Atom(String),
    Str(String),
}

/// `UID SEARCH` with string arguments sent as literals when they are not plain ASCII,
/// so `CHARSET UTF-8` searches in Chinese or Japanese reach the server intact.
pub async fn uid_search(s: &mut Imap, args: &[Arg]) -> Result<Vec<u32>, Failure> {
    // Command text up to each literal, then the literal.
    let mut segments: Vec<(String, Option<Vec<u8>>)> = Vec::new();
    let mut text = String::from("UID SEARCH");
    for a in args {
        text.push(' ');
        match a {
            Arg::Atom(atom) => text.push_str(atom),
            Arg::Str(v) if v.bytes().all(|b| (0x20..0x7f).contains(&b) && b != b'"' && b != b'\\') => {
                text.push('"');
                text.push_str(v);
                text.push('"');
            }
            Arg::Str(v) => {
                text.push_str(&format!("{{{}}}", v.len()));
                segments.push((std::mem::take(&mut text), Some(v.as_bytes().to_vec())));
            }
        }
    }
    segments.push((text, None));

    let mut parts = segments.into_iter();
    let (first, mut literal) = parts.next().expect("at least one segment");
    let tag = s.run_command(&first).await?;
    for (text, next_literal) in parts {
        let bytes = literal.take().expect("a literal between segments");
        wait_continue(s, &tag).await?;
        let raw = s.get_mut();
        raw.write_all(&bytes).await?;
        raw.write_all(text.as_bytes()).await?;
        raw.write_all(b"\r\n").await?;
        raw.flush().await?;
        literal = next_literal;
    }

    let mut uids = Vec::new();
    loop {
        let Some(resp) = s.read_response().await? else {
            return Err(Failure::Other("the server closed the connection".into()));
        };
        match resp.parsed() {
            Response::MailboxData(MailboxDatum::Search(ids)) => uids.extend(ids.iter().copied()),
            Response::Done { tag: t, status, outcome } if *t == tag => {
                return match status {
                    Status::Ok => {
                        uids.sort_unstable();
                        uids.dedup();
                        Ok(uids)
                    }
                    _ => Err(Failure::Other(format!(
                        "search refused: {}",
                        outcome.information.as_deref().unwrap_or("")
                    ))),
                };
            }
            _ => {}
        }
    }
}

async fn wait_continue(s: &mut Imap, tag: &async_imap::imap_proto::RequestId) -> Result<(), Failure> {
    loop {
        let Some(resp) = s.read_response().await? else {
            return Err(Failure::Other("the server closed the connection".into()));
        };
        match resp.parsed() {
            Response::Continue { .. } => return Ok(()),
            Response::Done { tag: t, outcome, .. } if t == tag => {
                return Err(Failure::Other(format!(
                    "search refused: {}",
                    outcome.information.as_deref().unwrap_or("")
                )))
            }
            _ => {}
        }
    }
}

/// The folder the server marks `\Sent`, if any.
pub async fn sent_folder(s: &mut Imap) -> Result<Option<String>, Failure> {
    let names: Vec<_> = s.list(Some(""), Some("*")).await?.try_collect().await?;
    Ok(names
        .iter()
        .find(|n| n.attributes().iter().any(|a| matches!(a, NameAttribute::Sent)))
        .map(|n| n.name().to_string()))
}

pub async fn append(s: &mut Imap, folder: &str, raw: &[u8]) -> Result<(), Failure> {
    Ok(s.append(folder, Some("(\\Seen)"), None, raw).await?)
}

/// IMAP date for SEARCH SINCE: `1-Jan-2024`.
pub fn imap_date(ms: i64) -> String {
    let d = mail_parser::DateTime::from_timestamp(ms.div_euclid(1000));
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{}-{}-{}", d.day, MONTHS[(d.month.clamp(1, 12) - 1) as usize], d.year)
}

/// Mail ids: `<uidvalidity>:<uid>:<folder>`.
pub fn mail_id(folder: &str, validity: u32, uid: u32) -> String {
    format!("{validity}:{uid}:{folder}")
}

pub fn parse_id(id: &str) -> Option<(String, u32, u32)> {
    let mut parts = id.splitn(3, ':');
    let validity = parts.next()?.parse().ok()?;
    let uid = parts.next()?.parse().ok()?;
    let folder = parts.next().filter(|f| !f.is_empty())?;
    Some((folder.to_string(), validity, uid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_with_any_folder_name() {
        let id = mail_id("Archive:2024/客户", 1700000000, 42);
        assert_eq!(parse_id(&id), Some(("Archive:2024/客户".to_string(), 1700000000, 42)));
        assert_eq!(parse_id("garbage"), None);
    }

    #[test]
    fn search_dates() {
        assert_eq!(imap_date(1_704_103_200_000), "1-Jan-2024");
    }
}
