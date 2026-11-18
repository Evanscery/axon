//! The assistant's notifications, sent on to the user's phone through a push service:
//! for a desktop they are away from (on Android the system's own notifications do this).
//! Two plugins, one per service, built the same way: each follows `notify.sent`, keeps
//! what is below the urgency the user chose, and posts the rest.
//!
//! * `notify-ntfy`: ntfy (https://ntfy.sh, or the user's own server). The user installs
//!   the ntfy app and subscribes to a topic; the settings make up a long random one,
//!   since anyone who knows a topic on ntfy.sh can read it.
//! * `notify-telegram`: a Telegram bot the user made with @BotFather, writing to their
//!   chat with it. `telegram.chats` finds that chat once they wrote to the bot.
//!
//! The text goes to the service, so both count as sending data to a third party (ntfy
//! on this machine does not), and do nothing until set up.

use axon_contracts::notify::{self, Notification, Urgency};
use axon_contracts::push::{self, Chat};
use axon_kernel::capability::FnCapability;
use axon_kernel::{async_trait, Ctx, Egress, Error, Manifest, Plugin, Result, Secret, Value};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinHandle;

/// Tries of one notification, and the waits between them.
const RETRIES: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(60)];
/// Both services take about 4000 characters.
const MOST_CHARS: usize = 3500;

fn rank(u: Urgency) -> u8 {
    match u {
        Urgency::Digest => 0,
        Urgency::Normal => 1,
        Urgency::Urgent => 2,
    }
}

fn least_default() -> Urgency {
    Urgency::Normal
}

fn cut(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap_or_default()
}

fn locales(ctx: &Ctx) -> Result<()> {
    ctx.i18n.load(
        "push",
        &[
            ("en", include_str!("../../../locales/en/push.ftl")),
            ("zh-CN", include_str!("../../../locales/zh-CN/push.ftl")),
            ("ja", include_str!("../../../locales/ja/push.ftl")),
        ],
    )
}

/// One push service.
#[async_trait]
trait Service: Send + Sync + 'static {
    /// Whether it is set up.
    fn ready(&self) -> bool;
    /// What to tell the user when it is not.
    fn missing(&self) -> &'static str;
    fn least(&self) -> Urgency;
    async fn post(&self, title: &str, body: &str, urgency: Urgency) -> std::result::Result<(), String>;
}

/// Follows `notify.sent` and posts what is urgent enough.
fn follow(ctx: &Ctx, service: Arc<dyn Service>) -> JoinHandle<()> {
    let mut sent = ctx.subscribe(notify::TOPIC_SENT);
    tokio::spawn(async move {
        while let Some(event) = sent.recv().await {
            let Ok(n) = serde_json::from_value::<Notification>(event.payload.clone()) else { continue };
            if !service.ready() || rank(n.content.urgency) < rank(service.least()) {
                continue;
            }
            let service = service.clone();
            // One at a time would hold the next behind a slow retry.
            tokio::spawn(async move {
                let (title, body) = (cut(&n.content.title, 200), cut(&n.content.body, MOST_CHARS));
                let mut waits = RETRIES.iter();
                loop {
                    match service.post(&title, &body, n.content.urgency).await {
                        Ok(()) => break,
                        Err(e) => match waits.next() {
                            Some(wait) => {
                                tracing::info!(id = %n.id, error = %e, "push: trying again");
                                tokio::time::sleep(*wait).await;
                            }
                            None => {
                                tracing::warn!(id = %n.id, error = %e, "push: not delivered");
                                break;
                            }
                        },
                    }
                }
            });
        }
    })
}

/// The test capability: a notification now, or why not.
fn provide_test(ctx: &Ctx, capability: &'static str, service: Arc<dyn Service>) -> Result<()> {
    let c = ctx.clone();
    ctx.provide(FnCapability::new(
        capability,
        "Send the user a test notification through this push service.",
        move |_: Value, _cx| {
            let (c, service) = (c.clone(), service.clone());
            async move {
                if !service.ready() {
                    return Err(Error::Refused(c.i18n.t(service.missing(), &[])));
                }
                let (title, body) = (c.i18n.t("push-test-title", &[]), c.i18n.t("push-test-body", &[]));
                service
                    .post(&title, &body, Urgency::Normal)
                    .await
                    .map_err(|e| Error::Plugin(c.i18n.t("push-failed", &[("error", e.into())])))?;
                Ok(json!({}))
            }
        },
    ))
}

// ── ntfy ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct NtfyConfig {
    /// The topic the ntfy app on the phone subscribes to. Empty: off. On ntfy.sh anyone
    /// who knows it can read it, so keep it long and random.
    #[schemars(extend("x-level" = "basic"))]
    pub topic: String,
    /// The ntfy server.
    #[schemars(extend("x-level" = "advanced"))]
    pub server: String,
    /// Access token, for a server that asks for one. Kept in the secret store.
    #[schemars(extend("x-level" = "advanced"))]
    pub token: Secret,
    /// Send only notifications at least this urgent.
    #[serde(default = "least_default")]
    #[schemars(extend("x-level" = "basic"))]
    pub least: Urgency,
}

impl Default for NtfyConfig {
    fn default() -> Self {
        NtfyConfig { topic: String::new(), server: "https://ntfy.sh".into(), token: Secret, least: Urgency::Normal }
    }
}

struct Ntfy {
    ctx: Ctx,
    cfg: NtfyConfig,
    http: reqwest::Client,
}

#[async_trait]
impl Service for Ntfy {
    fn ready(&self) -> bool {
        !self.cfg.topic.trim().is_empty()
    }
    fn missing(&self) -> &'static str {
        "push-no-topic"
    }
    fn least(&self) -> Urgency {
        self.cfg.least
    }

    async fn post(&self, title: &str, body: &str, urgency: Urgency) -> std::result::Result<(), String> {
        // JSON publishing: the one way ntfy takes any language in the title.
        let message = json!({
            "topic": self.cfg.topic.trim(),
            "title": title,
            "message": if body.trim().is_empty() { title } else { body },
            "priority": match urgency { Urgency::Urgent => 5, Urgency::Normal => 3, Urgency::Digest => 2 },
        });
        let mut request = self.http.post(self.cfg.server.trim().trim_end_matches('/')).json(&message);
        if let Ok(Some(token)) = self.ctx.secret("token") {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.map_err(|e| e.to_string())?;
        if response.status().is_success() {
            return Ok(());
        }
        let status = response.status();
        let said: Value = response.json().await.unwrap_or(Value::Null);
        Err(said["error"].as_str().map(String::from).unwrap_or_else(|| status.to_string()))
    }
}

#[derive(Default)]
pub struct NotifyNtfy {
    task: Mutex<Option<JoinHandle<()>>>,
}

#[async_trait]
impl Plugin for NotifyNtfy {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "notify-ntfy".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: vec![push::NTFY_TEST.into()],
            egress: Egress::ThirdParty,
            config_schema: serde_json::to_value(schemars::schema_for!(NtfyConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    fn egress(&self, config: &Value) -> Egress {
        let cfg: NtfyConfig = serde_json::from_value(config.clone()).unwrap_or_default();
        if cfg.topic.trim().is_empty() {
            Egress::None
        } else {
            Egress::of_url(cfg.server.trim())
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        locales(&ctx)?;
        let cfg: NtfyConfig = ctx.config_as()?;
        let service: Arc<dyn Service> = Arc::new(Ntfy { ctx: ctx.clone(), cfg, http: client() });
        provide_test(&ctx, push::NTFY_TEST, service.clone())?;
        *self.task.lock().unwrap() = Some(follow(&ctx, service));
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        if let Some(t) = self.task.lock().unwrap().take() {
            t.abort();
        }
        Ok(())
    }
}

// ── Telegram ─────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TelegramConfig {
    /// The bot's token from @BotFather. Kept in the secret store.
    #[schemars(extend("x-level" = "basic"))]
    pub token: Secret,
    /// The chat the bot writes to: yours with the bot. Empty: off.
    #[schemars(extend("x-level" = "basic"))]
    pub chat: String,
    /// Send only notifications at least this urgent.
    #[serde(default = "least_default")]
    #[schemars(extend("x-level" = "basic"))]
    pub least: Urgency,
    /// The Bot API's address.
    #[schemars(extend("x-level" = "advanced"))]
    pub api: String,
}

impl Default for TelegramConfig {
    fn default() -> Self {
        TelegramConfig { token: Secret, chat: String::new(), least: Urgency::Normal, api: "https://api.telegram.org".into() }
    }
}

struct Telegram {
    ctx: Ctx,
    cfg: TelegramConfig,
    http: reqwest::Client,
}

impl Telegram {
    fn token(&self) -> Option<String> {
        self.ctx.secret("token").ok().flatten()
    }

    async fn call(&self, method: &str, args: Value) -> std::result::Result<Value, String> {
        let token = self.token().ok_or("no bot token")?;
        let url = format!("{}/bot{token}/{method}", self.cfg.api.trim().trim_end_matches('/'));
        // The token is in the address: errors must not repeat it.
        let hide = |e: reqwest::Error| e.without_url().to_string();
        let response = self.http.post(url).json(&args).send().await.map_err(hide)?;
        let status = response.status();
        let said: Value = response.json().await.map_err(hide)?;
        if said["ok"].as_bool() == Some(true) {
            Ok(said["result"].clone())
        } else {
            Err(said["description"].as_str().map(String::from).unwrap_or_else(|| status.to_string()))
        }
    }

    /// The chats that wrote to the bot lately, newest first.
    async fn chats(&self) -> std::result::Result<Vec<Chat>, String> {
        let updates = self.call("getUpdates", json!({ "allowed_updates": ["message"] })).await?;
        let mut chats: Vec<Chat> = Vec::new();
        for u in updates.as_array().into_iter().flatten().rev() {
            let chat = &u["message"]["chat"];
            let Some(id) = chat["id"].as_i64() else { continue };
            let name = chat["title"].as_str().map(String::from).unwrap_or_else(|| {
                [chat["first_name"].as_str(), chat["last_name"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(" ")
            });
            if !chats.iter().any(|c| c.id == id.to_string()) {
                chats.push(Chat { id: id.to_string(), name });
            }
        }
        Ok(chats)
    }
}

#[async_trait]
impl Service for Telegram {
    fn ready(&self) -> bool {
        !self.cfg.chat.trim().is_empty() && self.token().is_some()
    }
    fn missing(&self) -> &'static str {
        "push-no-chat"
    }
    fn least(&self) -> Urgency {
        self.cfg.least
    }

    async fn post(&self, title: &str, body: &str, urgency: Urgency) -> std::result::Result<(), String> {
        let text = if body.trim().is_empty() { title.to_string() } else { format!("{title}\n\n{body}") };
        let args = json!({ "chat_id": self.cfg.chat.trim(), "text": text, "disable_notification": urgency == Urgency::Digest });
        self.call("sendMessage", args).await.map(|_| ())
    }
}

#[derive(Default)]
pub struct NotifyTelegram {
    task: Mutex<Option<JoinHandle<()>>>,
}

#[async_trait]
impl Plugin for NotifyTelegram {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "notify-telegram".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: vec![push::TELEGRAM_TEST.into(), push::TELEGRAM_CHATS.into()],
            egress: Egress::ThirdParty,
            config_schema: serde_json::to_value(schemars::schema_for!(TelegramConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    fn egress(&self, config: &Value) -> Egress {
        let cfg: TelegramConfig = serde_json::from_value(config.clone()).unwrap_or_default();
        if cfg.chat.trim().is_empty() {
            Egress::None
        } else {
            Egress::of_url(cfg.api.trim())
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        locales(&ctx)?;
        let cfg: TelegramConfig = ctx.config_as()?;
        let telegram = Arc::new(Telegram { ctx: ctx.clone(), cfg, http: client() });
        provide_test(&ctx, push::TELEGRAM_TEST, telegram.clone())?;
        let (t, c) = (telegram.clone(), ctx.clone());
        ctx.provide(FnCapability::new(
            push::TELEGRAM_CHATS,
            "The chats that wrote to the user's Telegram bot lately.",
            move |_: Value, _cx| {
                let (t, c) = (t.clone(), c.clone());
                async move {
                    if t.token().is_none() {
                        return Err(Error::Refused(c.i18n.t("push-no-bot", &[])));
                    }
                    let chats = t.chats().await.map_err(|e| Error::Plugin(c.i18n.t("push-failed", &[("error", e.into())])))?;
                    Ok(serde_json::to_value(chats)?)
                }
            },
        ))?;
        *self.task.lock().unwrap() = Some(follow(&ctx, telegram));
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        if let Some(t) = self.task.lock().unwrap().take() {
            t.abort();
        }
        Ok(())
    }
}
