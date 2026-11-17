//! Signing in to a server that asks for it, the way MCP specifies (OAuth 2.1). rmcp does
//! the protocol: it finds the service's authorization server, registers the app with it
//! and builds the PKCE request; it also renews an expired token on its own. What is ours:
//! the tokens live in the secret store (the server's `oauth` field), and the browser comes
//! back to a page on loopback that the app opens for one sign-in. A phone's browser
//! reaches the app's loopback as a desktop's does, so this works everywhere.

use crate::config::Server;
use axon_kernel::{async_trait, Ctx};
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationRequest, CredentialStore, OAuthState, StoredCredentials,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// How long a sign-in page waits for the user.
pub const SIGN_IN_PATIENCE: Duration = Duration::from_secs(600);
/// The name the app registers under; the service shows it on its consent page.
const CLIENT_NAME: &str = "Axon";

/// The server's tokens, in the secret store.
pub struct Kept {
    ctx: Ctx,
    field: String,
}

impl Kept {
    pub fn new(ctx: &Ctx, server: &Server) -> Self {
        Kept { ctx: ctx.clone(), field: server.oauth_field() }
    }

    pub fn present(&self) -> bool {
        matches!(self.ctx.secret(&self.field), Ok(Some(_)))
    }
}

fn store_error(e: impl std::fmt::Display) -> AuthError {
    AuthError::CredentialStoreError(e.to_string())
}

#[async_trait]
impl CredentialStore for Kept {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        match self.ctx.secret(&self.field).map_err(store_error)? {
            Some(text) => serde_json::from_str(&text).map(Some).map_err(store_error),
            None => Ok(None),
        }
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let text = serde_json::to_string(&credentials).map_err(store_error)?;
        self.ctx.set_secret(&self.field, &text).map_err(store_error)
    }

    async fn clear(&self) -> Result<(), AuthError> {
        self.ctx.set_secret(&self.field, "").map_err(store_error)
    }
}

/// The manager that adds the kept token to each request and renews it, when the user has
/// signed in to this server. `Ok(None)`: not signed in.
pub async fn signed_in(ctx: &Ctx, server: &Server) -> Result<Option<AuthorizationManager>, String> {
    let kept = Kept::new(ctx, server);
    if !kept.present() {
        return Ok(None);
    }
    let mut manager = AuthorizationManager::new(server.url.trim()).await.map_err(|e| e.to_string())?;
    manager.set_credential_store(kept);
    match manager.initialize_from_store().await {
        Ok(true) => Ok(Some(manager)),
        // Kept for another authorization server: signing in again is the way out.
        Ok(false) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// A sign-in under way: the page to open, and the wait for the browser to come back.
pub struct Started {
    pub page: String,
    listener: TcpListener,
    state: OAuthState,
}

pub async fn begin(ctx: &Ctx, server: &Server) -> Result<Started, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let mut manager = AuthorizationManager::new(server.url.trim()).await.map_err(|e| e.to_string())?;
    manager.set_credential_store(Kept::new(ctx, server));
    let mut state = OAuthState::Unauthorized(manager);
    state
        .start_authorization(AuthorizationRequest::new(redirect).with_client_name(CLIENT_NAME))
        .await
        .map_err(|e| e.to_string())?;
    let page = state.get_authorization_url().await.map_err(|e| e.to_string())?;
    Ok(Started { page, listener, state })
}

impl Started {
    /// Waits for the browser to come back, answers it with `page(Ok|Err)` and trades the
    /// code for tokens, which the store keeps.
    pub async fn finish(mut self, page: impl Fn(Result<(), &str>) -> String) -> Result<(), String> {
        let port = self.listener.local_addr().map_err(|e| e.to_string())?.port();
        loop {
            let (mut stream, _) = self.listener.accept().await.map_err(|e| e.to_string())?;
            let Some(path) = request_path(&mut stream).await else { continue };
            if !path.starts_with("/callback") {
                // The browser also asks for an icon and the like.
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                continue;
            }
            let result = self
                .state
                .handle_callback_url(&format!("http://127.0.0.1:{port}{path}"))
                .await
                .map_err(|e| denied(&path).unwrap_or_else(|| e.to_string()));
            let body = page(result.as_ref().map(|_| ()).map_err(String::as_str));
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(body.as_bytes()).await;
            let _ = stream.shutdown().await;
            return result;
        }
    }
}

/// The path of an HTTP request (`GET /callback?code=… HTTP/1.1`).
async fn request_path(stream: &mut tokio::net::TcpStream) -> Option<String> {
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

/// The service's own reason when the user declined (`error=access_denied&error_description=…`).
fn denied(path: &str) -> Option<String> {
    let query = path.split_once('?')?.1;
    let mut error = None;
    let mut description = None;
    for (k, v) in query.split('&').filter_map(|p| p.split_once('=')) {
        let v = v.replace('+', " ");
        let v = percent_decode(&v);
        match k {
            "error" => error = Some(v),
            "error_description" => description = Some(v),
            _ => {}
        }
    }
    error.map(|e| description.unwrap_or(e))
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
    fn a_declined_sign_in_gives_the_services_reason() {
        assert_eq!(denied("/callback?error=access_denied&error_description=The%20user+said%20no"), Some("The user said no".into()));
        assert_eq!(denied("/callback?error=access_denied"), Some("access_denied".into()));
        assert_eq!(denied("/callback?code=1&state=2"), None);
        assert_eq!(percent_decode("a%2"), "a%2");
    }
}
