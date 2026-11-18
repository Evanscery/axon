//! Signing in to a server that asks for it, the way MCP specifies (OAuth 2.1). rmcp does
//! the protocol: it finds the service's authorization server, registers the app with it
//! and builds the PKCE request; it also renews an expired token on its own. What is ours:
//! the tokens live in the secret store (the server's `oauth` field), and the browser comes
//! back to the kernel's loopback page.

use crate::config::Server;
use axon_kernel::{async_trait, Ctx};
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationRequest, CredentialStore, OAuthState, StoredCredentials,
};
use axon_kernel::loopback::Loopback;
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
    back: Loopback,
    state: OAuthState,
}

pub async fn begin(ctx: &Ctx, server: &Server) -> Result<Started, String> {
    let back = Loopback::open().await.map_err(|e| e.to_string())?;
    let mut manager = AuthorizationManager::new(server.url.trim()).await.map_err(|e| e.to_string())?;
    manager.set_credential_store(Kept::new(ctx, server));
    let mut state = OAuthState::Unauthorized(manager);
    state
        .start_authorization(AuthorizationRequest::new(back.redirect()).with_client_name(CLIENT_NAME))
        .await
        .map_err(|e| e.to_string())?;
    let page = state.get_authorization_url().await.map_err(|e| e.to_string())?;
    Ok(Started { page, back, state })
}

impl Started {
    /// Waits for the browser to come back, answers it with `page(Ok|Err)` (title, text)
    /// and trades the code for tokens, which the store keeps.
    pub async fn finish(mut self, page: impl Fn(Result<(), &str>) -> (String, String)) -> Result<(), String> {
        let back = self.back.next().await.map_err(|e| e.to_string())?;
        let result = self
            .state
            .handle_callback_url(&self.back.url(&back.path))
            .await
            .map_err(|e| back.denied().unwrap_or_else(|| e.to_string()));
        let (title, text) = page(result.as_ref().map(|_| ()).map_err(String::as_str));
        back.answer(&title, &text).await;
        result
    }
}
