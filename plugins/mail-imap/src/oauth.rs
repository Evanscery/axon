//! Signing in to a mail account in the browser (OAuth 2.0 with PKCE), for providers that
//! no longer take passwords over IMAP and SMTP (Outlook.com, Microsoft 365) or where the
//! user prefers it (Gmail). The token is then given to the servers as XOAUTH2.
//!
//! The app needs a client id registered with the provider. One can be built in
//! (`AXON_MICROSOFT_CLIENT_ID`, `AXON_GOOGLE_CLIENT_ID` and `AXON_GOOGLE_CLIENT_SECRET` at
//! build time); the user can always enter their own in the advanced settings. Google's
//! "client secret" of an installed app is not secret, but it is kept in the secret store
//! all the same.
//!
//! The tokens live in the secret store (the account's `oauth` field); the browser comes
//! back to the kernel's loopback page.

use crate::config::{Account, SignIn};
use crate::imap::Failure;
use axon_kernel::loopback::Loopback;
use axon_kernel::Ctx;
use oauth2::basic::{BasicClient, BasicErrorResponseType};
use oauth2::{
    AuthUrl, AuthorizationCode, ClientId, ClientSecret, CsrfToken, HttpRequest, HttpResponse, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, RefreshToken, RequestTokenError, Scope, StandardErrorResponse, TokenResponse,
    TokenUrl,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A token this close to its end is renewed first.
const EARLY: i64 = 120;

/// Where a provider signs the user in, and what the app asks for.
pub struct Provider {
    pub authorize: String,
    pub token: String,
    pub scopes: Vec<String>,
    pub client_id: String,
    pub client_secret: Option<String>,
    /// Parameters the provider needs to hand out a refresh token.
    extra: &'static [(&'static str, &'static str)],
}

/// The providers this build carries a client for.
pub fn built_in() -> axon_contracts::mail::SignIns {
    axon_contracts::mail::SignIns {
        microsoft: option_env!("AXON_MICROSOFT_CLIENT_ID").is_some_and(|s| !s.is_empty()),
        google: option_env!("AXON_GOOGLE_CLIENT_ID").is_some_and(|s| !s.is_empty()),
    }
}

/// What the account's settings say, filled in from the provider's own where left empty.
pub fn provider(ctx: &Ctx, acc: &Account) -> Option<Provider> {
    let (authorize, token, scopes, client_id, client_secret, extra): (&str, &str, &[&str], _, _, &'static [_]) = match acc.sign_in {
        SignIn::Password => return None,
        SignIn::Microsoft => (
            "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            &[
                "https://outlook.office.com/IMAP.AccessAsUser.All",
                "https://outlook.office.com/SMTP.Send",
                "offline_access",
            ],
            option_env!("AXON_MICROSOFT_CLIENT_ID"),
            None,
            &[],
        ),
        SignIn::Google => (
            "https://accounts.google.com/o/oauth2/v2/auth",
            "https://oauth2.googleapis.com/token",
            &["https://mail.google.com/"],
            option_env!("AXON_GOOGLE_CLIENT_ID"),
            option_env!("AXON_GOOGLE_CLIENT_SECRET"),
            &[("access_type", "offline"), ("prompt", "consent")],
        ),
        SignIn::Other => ("", "", &[], None, None, &[]),
    };
    let or = |mine: &str, theirs: &str| if mine.trim().is_empty() { theirs.to_string() } else { mine.trim().to_string() };
    let own_secret = ctx.secret(&acc.client_secret_field()).ok().flatten();
    let own_id = !acc.oauth_client_id.trim().is_empty();
    Some(Provider {
        authorize: or(&acc.oauth_authorize_url, authorize),
        token: or(&acc.oauth_token_url, token),
        scopes: if acc.oauth_scopes.trim().is_empty() {
            scopes.iter().map(|s| s.to_string()).collect()
        } else {
            acc.oauth_scopes.split_whitespace().map(String::from).collect()
        },
        client_id: or(&acc.oauth_client_id, client_id.unwrap_or("")),
        // The built-in secret belongs to the built-in id only.
        client_secret: if own_id { own_secret } else { own_secret.or(client_secret.map(String::from)) },
        extra,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Tokens {
    access: String,
    #[serde(default)]
    refresh: Option<String>,
    /// Seconds since the epoch.
    #[serde(default)]
    expires_at: Option<i64>,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[derive(Debug)]
struct HttpFailed(String);

impl std::fmt::Display for HttpFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HttpFailed {}

type Sent = Pin<Box<dyn Future<Output = Result<HttpResponse, HttpFailed>> + Send>>;

/// The provider's token endpoint over reqwest; never follows a redirect.
fn http() -> impl Fn(HttpRequest) -> Sent {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_default();
    move |request: HttpRequest| {
        let client = client.clone();
        Box::pin(async move {
            let request = reqwest::Request::try_from(request).map_err(|e| HttpFailed(e.to_string()))?;
            let response = client.execute(request).await.map_err(|e| HttpFailed(e.to_string()))?;
            let mut out = http::Response::builder().status(response.status());
            for (name, value) in response.headers() {
                out = out.header(name, value);
            }
            let body = response.bytes().await.map_err(|e| HttpFailed(e.to_string()))?;
            out.body(body.to_vec()).map_err(|e| HttpFailed(e.to_string()))
        })
    }
}

type Client = oauth2::basic::BasicClient<
    oauth2::EndpointSet,
    oauth2::EndpointNotSet,
    oauth2::EndpointNotSet,
    oauth2::EndpointNotSet,
    oauth2::EndpointSet,
>;

fn client(p: &Provider, redirect: Option<String>) -> Result<Client, String> {
    if p.client_id.is_empty() {
        return Err("no client id".into());
    }
    let mut c = BasicClient::new(ClientId::new(p.client_id.clone()))
        .set_auth_uri(AuthUrl::new(p.authorize.clone()).map_err(|e| format!("{}: {e}", p.authorize))?)
        .set_token_uri(TokenUrl::new(p.token.clone()).map_err(|e| format!("{}: {e}", p.token))?);
    if let Some(secret) = &p.client_secret {
        c = c.set_client_secret(ClientSecret::new(secret.clone()));
    }
    if let Some(r) = redirect {
        c = c.set_redirect_uri(RedirectUrl::new(r).map_err(|e| e.to_string())?);
    }
    Ok(c)
}

fn keep(ctx: &Ctx, acc: &Account, tokens: &Tokens) -> Result<(), String> {
    let text = serde_json::to_string(tokens).map_err(|e| e.to_string())?;
    ctx.set_secret(&acc.oauth_field(), &text).map_err(|e| e.to_string())
}

fn tokens_from(r: &impl TokenResponse, earlier_refresh: Option<String>) -> Tokens {
    Tokens {
        access: r.access_token().secret().clone(),
        // A renewal may not hand out a new refresh token: the old one stays good.
        refresh: r.refresh_token().map(|t| t.secret().clone()).or(earlier_refresh),
        expires_at: r.expires_in().map(|d| now() + d.as_secs() as i64),
    }
}

/// A token for the servers, renewed first when it is about to end. `Failure::Auth`: the
/// user has to sign in (again).
pub async fn access(ctx: &Ctx, acc: &Account) -> Result<String, Failure> {
    let kept = ctx.secret(&acc.oauth_field()).map_err(|e| Failure::Other(e.to_string()))?;
    let Some(kept) = kept else {
        return Err(Failure::Auth(NOT_SIGNED_IN.into()));
    };
    let tokens: Tokens = serde_json::from_str(&kept).map_err(|_| Failure::Auth(NOT_SIGNED_IN.into()))?;
    if tokens.expires_at.is_none_or(|at| at - EARLY > now()) {
        return Ok(tokens.access);
    }
    let Some(refresh) = tokens.refresh.clone() else {
        return Err(Failure::Auth("the sign-in has ended".into()));
    };
    let p = provider(ctx, acc).ok_or_else(|| Failure::Auth(NOT_SIGNED_IN.into()))?;
    let c = client(&p, None).map_err(Failure::Auth)?;
    let refresh_token = RefreshToken::new(refresh.clone());
    match c.exchange_refresh_token(&refresh_token).request_async(&http()).await {
        Ok(r) => {
            let renewed = tokens_from(&r, Some(refresh));
            keep(ctx, acc, &renewed).map_err(Failure::Other)?;
            Ok(renewed.access)
        }
        // The provider no longer honours it (revoked, password changed, expired).
        Err(RequestTokenError::ServerResponse(e)) if refused(&e) => {
            Err(Failure::Auth(e.error_description().cloned().unwrap_or_else(|| e.error().to_string())))
        }
        Err(e) => Err(Failure::Other(format!("renewing the sign-in: {}", reason(&e)))),
    }
}

/// What `mail.state` says before the user has signed in.
pub const NOT_SIGNED_IN: &str = "not signed in";

fn refused(e: &StandardErrorResponse<BasicErrorResponseType>) -> bool {
    matches!(
        e.error(),
        BasicErrorResponseType::InvalidGrant | BasicErrorResponseType::InvalidClient | BasicErrorResponseType::UnauthorizedClient
    )
}

fn reason<E: std::error::Error>(e: &RequestTokenError<E, StandardErrorResponse<BasicErrorResponseType>>) -> String {
    match e {
        RequestTokenError::ServerResponse(r) => r.error_description().cloned().unwrap_or_else(|| r.error().to_string()),
        RequestTokenError::Request(e) => e.to_string(),
        RequestTokenError::Parse(e, _) => e.to_string(),
        RequestTokenError::Other(m) => m.clone(),
    }
}

/// A sign-in under way: the page to open, and the wait for the browser to come back.
pub struct Started {
    pub page: String,
    back: Loopback,
    client: Client,
    verifier: PkceCodeVerifier,
    csrf: CsrfToken,
}

/// `Err("no client id")` when neither the app nor the user has one for this provider.
pub async fn begin(ctx: &Ctx, acc: &Account) -> Result<Started, String> {
    let p = provider(ctx, acc).ok_or("the account signs in with a password")?;
    let back = Loopback::open().await.map_err(|e| e.to_string())?;
    let client = client(&p, Some(back.redirect()))?;
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let mut request = client
        .authorize_url(CsrfToken::new_random)
        .add_scopes(p.scopes.iter().cloned().map(Scope::new))
        .set_pkce_challenge(challenge)
        .add_extra_param("login_hint", acc.address.trim());
    for (k, v) in p.extra {
        request = request.add_extra_param(*k, *v);
    }
    let (url, csrf) = request.url();
    Ok(Started { page: url.to_string(), back, client, verifier, csrf })
}

impl Started {
    /// Waits for the browser to come back, answers it with `page(Ok|Err)` (title, text)
    /// and trades the code for tokens, which the secret store keeps.
    pub async fn finish(
        self,
        ctx: &Ctx,
        acc: &Account,
        page: impl Fn(Result<(), &str>) -> (String, String),
    ) -> Result<(), String> {
        let back = self.back.next().await.map_err(|e| e.to_string())?;
        let result = async {
            if let Some(why) = back.denied() {
                return Err(why);
            }
            if back.query.get("state") != Some(self.csrf.secret()) {
                return Err("the answer was not for this sign-in".to_string());
            }
            let code = back.query.get("code").ok_or("no code came back")?;
            let r = self
                .client
                .exchange_code(AuthorizationCode::new(code.clone()))
                .set_pkce_verifier(self.verifier)
                .request_async(&http())
                .await
                .map_err(|e| reason(&e))?;
            keep(ctx, acc, &tokens_from(&r, None))
        }
        .await;
        let (title, text) = page(result.as_ref().map(|_| ()).map_err(String::as_str));
        back.answer(&title, &text).await;
        result
    }
}
