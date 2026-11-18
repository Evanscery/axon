//! What the assistant tells the user.
//!
//! Only a model run can write a notification: `notify.send` refuses every other caller,
//! so no plugin can push raw material (a mail as it arrived) at the user. This plugin
//! keeps the notifications and announces them on `notify.sent`; putting them on screen
//! is the shell's job (system notifications on Android and Windows) or a channel
//! plugin's (reserved: Telegram, ntfy), which listen for that event.
//!
//! What the user does with a notification comes back through `notify.feedback` and goes
//! out as `feedback.given`: that is what the wake thresholds are tuned from.

use axon_contracts::agent::caller_kind;
use axon_contracts::notify::{self, Feedback, ListQuery, Notification, Send, Sent};
use axon_kernel::capability::FnCapability;
use axon_kernel::envelope::{new_id, now_ms};
use axon_kernel::{async_trait, json, Ctx, Egress, Error, Manifest, Plugin, Result, Value};
use rusqlite::{params, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct NotifyConfig {
    /// Notifications kept in the history.
    #[schemars(extend("x-level" = "advanced"))]
    pub keep: u32,
    /// Longest body, in characters. A longer one is refused so the model shortens it.
    #[schemars(extend("x-level" = "advanced"))]
    pub body_chars: usize,
}

impl Default for NotifyConfig {
    fn default() -> Self {
        NotifyConfig { keep: 500, body_chars: 1200 }
    }
}

#[derive(Default)]
pub struct Notify;

fn refuse(message: impl Into<String>) -> Error {
    Error::InvalidArgs { capability: notify::SEND.into(), message: message.into() }
}

#[async_trait]
impl Plugin for Notify {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "notify".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [notify::SEND, notify::LIST, notify::FEEDBACK].map(String::from).to_vec(),
            emits: [notify::TOPIC_SENT, notify::TOPIC_FEEDBACK].map(String::from).to_vec(),
            egress: Egress::None,
            config_schema: serde_json::to_value(schemars::schema_for!(NotifyConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: NotifyConfig = ctx.config_as()?;
        ctx.store.migrate(
            "notify",
            &["CREATE TABLE notify_items (
                id TEXT PRIMARY KEY, ts INTEGER NOT NULL, run TEXT NOT NULL,
                content TEXT NOT NULL, signal TEXT
            );
            CREATE INDEX notify_items_ts ON notify_items (ts);"],
        )?;

        let (c, keep, max) = (ctx.clone(), cfg.keep, cfg.body_chars);
        ctx.provide(FnCapability::new(
            notify::SEND,
            "Tell the user something. Write the conclusion first, then what you suggest doing; a few sentences at most. \
             `refs` point back to the originals (the user can open them); `actions` offer the user a draft you wrote \
             (mail.send with {\"draft\": id}) or a call you recorded (call.dial with {\"call\": id}) to \
             review and confirm; nothing else can be offered. urgency: urgent = needs the user now, normal = should see it soon, \
             digest = a summary to read at leisure.",
            move |args: Send, cx| {
                let c = c.clone();
                async move {
                    // The one rule this plugin exists for.
                    if caller_kind(&cx.caller).is_none() {
                        return Err(Error::Refused(format!(
                            "notify.send: only a model run may notify the user (caller: {})",
                            cx.caller
                        )));
                    }
                    if args.title.trim().is_empty() || args.body.trim().is_empty() {
                        return Err(refuse("title and body are both required"));
                    }
                    if let Some(bad) = args.actions.iter().find(|o| o.target().is_none()) {
                        return Err(refuse(format!(
                            "an action may only be mail.send with {{\"draft\": id}} or call.dial with {{\"call\": id}}; got {} {}",
                            bad.capability, bad.arguments
                        )));
                    }
                    let len = args.body.chars().count();
                    if len > max {
                        return Err(refuse(format!("the body has {len} characters; at most {max}. Shorten it.")));
                    }
                    let n = Notification {
                        id: new_id(),
                        ts: now_ms(),
                        run: cx.caller.rsplit(':').next().unwrap_or_default().to_string(),
                        content: args,
                        signal: None,
                    };
                    let content = serde_json::to_string(&n.content)?;
                    c.store.with(|db| {
                        db.execute(
                            "INSERT INTO notify_items (id, ts, run, content) VALUES (?1, ?2, ?3, ?4)",
                            params![n.id, n.ts, n.run, content],
                        )?;
                        db.execute(
                            "DELETE FROM notify_items WHERE id NOT IN (SELECT id FROM notify_items ORDER BY ts DESC, id DESC LIMIT ?1)",
                            [keep],
                        )?;
                        Ok(())
                    })?;
                    let payload = serde_json::to_value(&n)?;
                    match &cx.corr {
                        Some(corr) => c.emit_following(notify::TOPIC_SENT, corr, payload)?,
                        None => c.emit(notify::TOPIC_SENT, payload)?,
                    };
                    Ok(serde_json::to_value(Sent { id: n.id })?)
                }
            },
        ))?;

        let c = ctx.clone();
        ctx.provide(FnCapability::new(notify::LIST, "Notifications, newest first.", move |q: ListQuery, _cx| {
            let c = c.clone();
            async move {
                let list = c.store.with(|db| {
                    let mut stmt = db.prepare(
                        "SELECT id, ts, run, content, signal FROM notify_items WHERE ts >= ?1 ORDER BY ts DESC, id DESC LIMIT ?2",
                    )?;
                    let rows = stmt.query_map(params![q.since.unwrap_or(0), q.limit.unwrap_or(50).min(500)], |r| {
                        Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?))
                    })?;
                    let mut out = Vec::new();
                    for row in rows {
                        let (id, ts, run, content, signal) = row?;
                        out.push(Notification {
                            id,
                            ts,
                            run,
                            content: serde_json::from_str(&content)?,
                            signal: signal.and_then(|s| serde_json::from_value(Value::String(s)).ok()),
                        });
                    }
                    Ok(out)
                })?;
                Ok(serde_json::to_value(list)?)
            }
        }))?;

        let c = ctx.clone();
        ctx.provide(FnCapability::new(
            notify::FEEDBACK,
            "Record what the user did with a notification.",
            move |f: Feedback, _cx| {
                let c = c.clone();
                async move {
                    let signal = serde_json::to_value(f.signal)?.as_str().unwrap_or_default().to_string();
                    let run: Option<String> = c.store.with(|db| {
                        db.execute("UPDATE notify_items SET signal = ?2 WHERE id = ?1", params![f.id, signal])?;
                        Ok(db.query_row("SELECT run FROM notify_items WHERE id = ?1", [&f.id], |r| r.get(0)).optional()?)
                    })?;
                    let Some(run) = run else {
                        return Err(Error::InvalidArgs {
                            capability: notify::FEEDBACK.into(),
                            message: format!("no notification {}", f.id),
                        });
                    };
                    // Tagged with the run that wrote it, so the wake log can be matched up.
                    c.emit_following(notify::TOPIC_FEEDBACK, &run, serde_json::to_value(&f)?)?;
                    Ok(json!({}))
                }
            },
        ))
    }
}
