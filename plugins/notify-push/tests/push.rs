//! Both push services against stand-ins on loopback (axum): ntfy's JSON publishing and
//! the Telegram Bot API. No real service is reached.

use axon_contracts::notify::{self, Notification, Send, Urgency};
use axon_contracts::push::{self, Chat};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{async_trait, Ctx, Kernel, Layer, Manifest, MemorySecrets, Plugin, SecretStore};
use axon_notify_push::{NotifyNtfy, NotifyTelegram};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::Json;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Stands in for the notify plugin: emits what the assistant wrote.
#[derive(Clone, Default)]
struct Writer {
    ctx: Arc<Mutex<Option<Ctx>>>,
}

#[async_trait]
impl Plugin for Writer {
    fn manifest(&self) -> Manifest {
        Manifest { name: "notify".into(), version: "0".into(), emits: vec![notify::TOPIC_SENT.into()], ..Default::default() }
    }
    async fn start(&self, ctx: Ctx) -> axon_kernel::Result<()> {
        *self.ctx.lock().unwrap() = Some(ctx);
        Ok(())
    }
}

impl Writer {
    fn write(&self, id: &str, urgency: Urgency, title: &str, body: &str) {
        let n = Notification {
            id: id.into(),
            content: Send { urgency, title: title.into(), body: body.into(), ..Default::default() },
            ..Default::default()
        };
        let ctx = self.ctx.lock().unwrap().clone().unwrap();
        ctx.emit(notify::TOPIC_SENT, serde_json::to_value(n).unwrap()).unwrap();
    }
}

#[derive(Default)]
struct Seen {
    /// (authorization, body) of each publish to ntfy.
    ntfy: Vec<(Option<String>, Value)>,
    /// Publishes to turn down before taking one.
    ntfy_refuse: u32,
    /// (token, method, body) of each Bot API call.
    telegram: Vec<(String, String, Value)>,
}

type Shared = Arc<Mutex<Seen>>;

async fn services() -> (String, Shared) {
    let seen: Shared = Default::default();
    let app = axum::Router::new()
        .route(
            "/ntfy",
            post(|State(s): State<Shared>, headers: HeaderMap, Json(body): Json<Value>| async move {
                let mut s = s.lock().unwrap();
                let auth = headers.get("authorization").map(|v| v.to_str().unwrap().to_string());
                s.ntfy.push((auth, body));
                if s.ntfy_refuse > 0 {
                    s.ntfy_refuse -= 1;
                    return (StatusCode::TOO_MANY_REQUESTS, Json(json!({ "error": "limit reached" })));
                }
                (StatusCode::OK, Json(json!({ "id": "x" })))
            }),
        )
        .route(
            "/{bot}/{method}",
            post(|State(s): State<Shared>, Path((bot, method)): Path<(String, String)>, Json(body): Json<Value>| async move {
                let token = bot.trim_start_matches("bot").to_string();
                s.lock().unwrap().telegram.push((token.clone(), method.clone(), body.clone()));
                if token != "123:abc" {
                    return (StatusCode::UNAUTHORIZED, Json(json!({ "ok": false, "description": "Unauthorized" })));
                }
                let result = match method.as_str() {
                    "getUpdates" => json!([
                        { "update_id": 1, "message": { "chat": { "id": 42, "first_name": "Ann", "last_name": "Lee", "type": "private" } } },
                        { "update_id": 2, "message": { "chat": { "id": -7, "title": "Family", "type": "group" } } },
                        { "update_id": 3, "message": { "chat": { "id": 42, "first_name": "Ann", "type": "private" } } },
                    ]),
                    _ => json!({ "message_id": 1 }),
                };
                (StatusCode::OK, Json(json!({ "ok": true, "result": result })))
            }),
        )
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, seen)
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what}");
}

#[tokio::test]
async fn notifications_go_to_ntfy_and_telegram_from_the_chosen_urgency_on() {
    let (base, seen) = services().await;
    let secrets = Arc::new(MemorySecrets::default());
    secrets.set("ntfy/token", "tk_1").unwrap();
    secrets.set("telegram/token", "123:abc").unwrap();
    let writer = Writer::default();
    let w = writer.clone();
    let k = Kernel::builder()
        .secrets(secrets.clone())
        .plugin(move || w.clone())
        .plugin(NotifyNtfy::default)
        .plugin(NotifyTelegram::default)
        .build()
        .unwrap();
    let text = format!(
        r#"
[[entry]]
id = "notify"
name = "notify"
[[entry]]
id = "ntfy"
name = "notify-ntfy"
[entry.config]
topic = "axon-q8f2k"
server = "{base}/ntfy"
least = "digest"
[[entry]]
id = "telegram"
name = "notify-telegram"
[entry.config]
chat = "42"
api = "{base}"
"#
    );
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    for r in &reports {
        assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
    }

    // The user finds their chat with the bot.
    let chats: Vec<Chat> = serde_json::from_value(k.invoke(push::TELEGRAM_CHATS, json!({}), "ui").await.unwrap()).unwrap();
    assert_eq!(chats, [Chat { id: "42".into(), name: "Ann".into() }, Chat { id: "-7".into(), name: "Family".into() }]);

    writer.write("n1", Urgency::Urgent, "合同明天到期", "Ann 要求今天确认。");
    writer.write("n2", Urgency::Digest, "Today", "Three newsletters.");
    until("both reached ntfy", || seen.lock().unwrap().ntfy.len() == 2).await;
    until("one reached Telegram", || seen.lock().unwrap().telegram.iter().filter(|t| t.1 == "sendMessage").count() == 1).await;
    {
        let s = seen.lock().unwrap();
        let mut ntfy = s.ntfy.clone();
        ntfy.sort_by_key(|(_, b)| b["priority"].as_i64());
        assert_eq!(ntfy[1].0.as_deref(), Some("Bearer tk_1"));
        assert_eq!(
            ntfy[1].1,
            json!({ "topic": "axon-q8f2k", "title": "合同明天到期", "message": "Ann 要求今天确认。", "priority": 5 })
        );
        assert_eq!(ntfy[0].1["priority"], 2);
        let sent: Vec<_> = s.telegram.iter().filter(|t| t.1 == "sendMessage").collect();
        // The digest is below Telegram's default (normal).
        assert_eq!(
            sent[0].2,
            json!({ "chat_id": "42", "text": "合同明天到期\n\nAnn 要求今天确认。", "disable_notification": false })
        );
    }

    // ntfy turns one away: it is tried again.
    seen.lock().unwrap().ntfy_refuse = 1;
    writer.write("n3", Urgency::Normal, "Invoice paid", "");
    until("tried again after a refusal", || seen.lock().unwrap().ntfy.len() == 4).await;
    assert_eq!(seen.lock().unwrap().ntfy[3].1["message"], "Invoice paid");

    // The test button, and a bot token that is wrong.
    k.invoke(push::NTFY_TEST, json!({}), "ui").await.unwrap();
    assert_eq!(seen.lock().unwrap().ntfy.last().unwrap().1["title"], "Axon test notification");
    secrets.set("telegram/token", "999:wrong").unwrap();
    let err = k.invoke(push::TELEGRAM_TEST, json!({}), "ui").await.unwrap_err().to_string();
    assert!(err.contains("Unauthorized") && !err.contains("999:wrong"), "{err}");
    k.stop().await;
}

#[tokio::test]
async fn a_service_not_set_up_sends_nothing_and_says_what_is_missing() {
    let k = Kernel::builder()
        .secrets(Arc::new(MemorySecrets::default()))
        .plugin(NotifyNtfy::default)
        .plugin(NotifyTelegram::default)
        .build()
        .unwrap();
    let text = "[[entry]]\nid = \"ntfy\"\nname = \"notify-ntfy\"\n[[entry]]\nid = \"telegram\"\nname = \"notify-telegram\"\n";
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, text).unwrap()]).await.unwrap();
    for r in &reports {
        assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
        assert_eq!(serde_json::to_value(r.egress).unwrap(), "none", "nothing leaves until it is set up");
    }
    let err = k.invoke(push::NTFY_TEST, json!({}), "ui").await.unwrap_err().to_string();
    assert!(err.contains("topic"), "{err}");
    let err = k.invoke(push::TELEGRAM_CHATS, json!({}), "ui").await.unwrap_err().to_string();
    assert!(err.contains("bot"), "{err}");
    k.stop().await;
}
