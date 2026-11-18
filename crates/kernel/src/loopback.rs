//! The browser coming back to the app after a sign-in (OAuth): a page on loopback that a
//! plugin opens for one sign-in. A phone's browser reaches the app's loopback as a
//! desktop's does, so this works everywhere. Shared by every plugin that signs the user
//! in to a service (MCP servers, mail accounts).

use std::collections::BTreeMap;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// How long a sign-in page waits for the user.
pub const PATIENCE: Duration = Duration::from_secs(600);

pub struct Loopback {
    listener: TcpListener,
    port: u16,
}

/// The browser came back: `path` is the request's (`/callback?code=…`), `query` its
/// decoded parameters. Answer it with [`Callback::answer`].
pub struct Callback {
    pub path: String,
    pub query: BTreeMap<String, String>,
    stream: TcpStream,
}

impl Loopback {
    pub async fn open() -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        Ok(Loopback { listener, port })
    }

    /// The address to give the service as the redirect.
    pub fn redirect(&self) -> String {
        format!("http://127.0.0.1:{}/callback", self.port)
    }

    /// `http://127.0.0.1:<port>` followed by `path`.
    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// Waits for the browser to come to `/callback`; other requests (an icon) get a 404.
    pub async fn next(&self) -> std::io::Result<Callback> {
        loop {
            let (mut stream, _) = self.listener.accept().await?;
            let Some(path) = request_path(&mut stream).await else { continue };
            if !path.starts_with("/callback") {
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                continue;
            }
            let query = path.split_once('?').map(|(_, q)| parse_query(q)).unwrap_or_default();
            return Ok(Callback { path, query, stream });
        }
    }
}

impl Callback {
    /// The service's own reason when the user declined (`error=access_denied&error_description=…`).
    pub fn denied(&self) -> Option<String> {
        let error = self.query.get("error")?;
        Some(self.query.get("error_description").unwrap_or(error).clone())
    }

    /// Shows the browser a short page: what happened, and what to do now.
    pub async fn answer(mut self, title: &str, text: &str) {
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let body = format!(
            "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\"><title>Axon</title>\
             <body style=\"font:16px/1.5 system-ui,sans-serif;max-width:32rem;margin:15vh auto;padding:0 1rem\">\
             <h1 style=\"font-size:1.3rem\">{}</h1><p>{}</p></body>",
            esc(title),
            esc(text)
        );
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = self.stream.write_all(head.as_bytes()).await;
        let _ = self.stream.write_all(body.as_bytes()).await;
        let _ = self.stream.shutdown().await;
    }
}

/// The path of an HTTP request (`GET /callback?code=… HTTP/1.1`).
async fn request_path(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut buf = [0u8; 2048];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 16 * 1024 {
        let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf)).await.ok()?.ok()?;
        if n == 0 {
            break;
        }
        head.extend_from_slice(&buf[..n]);
    }
    let line = String::from_utf8_lossy(&head).lines().next()?.to_string();
    let mut words = line.split_whitespace();
    (words.next()? == "GET").then(|| words.next().map(String::from)).flatten()
}

fn parse_query(query: &str) -> BTreeMap<String, String> {
    query
        .split('&')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (percent_decode(&k.replace('+', " ")), percent_decode(&v.replace('+', " "))))
        .collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_is_decoded() {
        let q = parse_query("error=access_denied&error_description=The%20user+said%20no&state=a%2Fb");
        assert_eq!(q["error_description"], "The user said no");
        assert_eq!(q["state"], "a/b");
        assert_eq!(percent_decode("a%2"), "a%2");
    }

    #[tokio::test]
    async fn the_browser_comes_back_and_is_answered() {
        let lb = Loopback::open().await.unwrap();
        let port = lb.redirect().rsplit(':').next().unwrap().trim_end_matches("/callback").to_string();
        let browser = tokio::spawn(async move {
            let ask = |path: &'static str| {
                let port = port.clone();
                async move {
                    let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
                    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).await.unwrap();
                    let mut out = String::new();
                    s.read_to_string(&mut out).await.unwrap();
                    out
                }
            };
            assert!(ask("/favicon.ico").await.starts_with("HTTP/1.1 404"));
            ask("/callback?error=access_denied").await
        });
        let back = lb.next().await.unwrap();
        assert_eq!(back.denied().as_deref(), Some("access_denied"));
        back.answer("Not signed in", "<x>").await;
        let page = browser.await.unwrap();
        assert!(page.contains("Not signed in") && page.contains("&lt;x&gt;"));
    }
}
