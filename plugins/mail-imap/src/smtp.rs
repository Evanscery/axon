//! Building and sending a mail with lettre.

use crate::config::{Account, Security};
use axon_kernel::{Error, Result};
use lettre::message::header::ContentType;
use lettre::message::Mailbox;
use crate::imap::Login;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{CertificateStore, Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::time::Duration;

pub struct Outgoing<'a> {
    pub to: &'a [String],
    pub cc: &'a [String],
    pub subject: &'a str,
    pub body: &'a str,
    /// Without brackets.
    pub message_id: &'a str,
    pub in_reply_to: &'a str,
    /// Space-separated, without brackets.
    pub refs: &'a str,
}

pub fn mailbox(addr: &str, capability: &str) -> Result<Mailbox> {
    addr.trim().parse::<Mailbox>().map_err(|e| Error::InvalidArgs {
        capability: capability.into(),
        message: format!("{addr:?} is not a mail address: {e}"),
    })
}

fn bracketed(ids: &str) -> String {
    ids.split_whitespace().map(|id| format!("<{id}>")).collect::<Vec<_>>().join(" ")
}

/// The message as it goes out (and into the Sent folder).
pub fn build(acc: &Account, m: &Outgoing<'_>, capability: &str) -> Result<Message> {
    let from = Mailbox::new(
        Some(acc.name.clone()).filter(|n| !n.trim().is_empty()),
        acc.address.parse().map_err(|e| Error::Config(format!("account {}: address: {e}", acc.id)))?,
    );
    let mut b = Message::builder()
        .from(from)
        .subject(m.subject)
        .message_id(Some(format!("<{}>", m.message_id)))
        .date_now();
    for to in m.to {
        b = b.to(mailbox(to, capability)?);
    }
    for cc in m.cc {
        b = b.cc(mailbox(cc, capability)?);
    }
    if !m.in_reply_to.is_empty() {
        b = b.in_reply_to(bracketed(m.in_reply_to));
    }
    if !m.refs.trim().is_empty() {
        b = b.references(bracketed(m.refs));
    }
    b.header(ContentType::TEXT_PLAIN)
        .body(m.body.to_string())
        .map_err(|e| Error::InvalidArgs {
            capability: capability.into(),
            message: e.to_string(),
        })
}

pub async fn send(acc: &Account, login: Option<&Login>, message: Message) -> Result<()> {
    let host = acc.smtp_host.trim();
    let tls = |host: &str| {
        TlsParameters::builder(host.to_string())
            .certificate_store(CertificateStore::WebpkiRoots)
            .build_rustls()
            .map_err(Error::plugin)
    };
    let tls = match acc.smtp_security {
        Security::Tls => Tls::Wrapper(tls(host)?),
        Security::Starttls => Tls::Required(tls(host)?),
        Security::None => Tls::None,
    };
    let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
        .port(acc.smtp_port)
        .tls(tls)
        .timeout(Some(Duration::from_secs(60)));
    match login {
        Some(Login::Password(pw)) => {
            builder = builder.credentials(Credentials::new(acc.login().to_string(), pw.to_string()));
        }
        Some(Login::Token(token)) => {
            builder = builder
                .credentials(Credentials::new(acc.login().to_string(), token.to_string()))
                .authentication(vec![Mechanism::Xoauth2]);
        }
        None => {}
    }
    builder
        .build()
        .send(message)
        .await
        .map_err(|e| Error::plugin(format!("sending failed: {e}")))?;
    Ok(())
}
