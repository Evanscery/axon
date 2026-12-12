//! What the main model is shown for one run.
//!
//! ```text
//! system   who the assistant is · instructions for this kind of run · the user's own
//!          instructions · stable sections (profile, skills index) · summary of old turns
//! history  the session's turns that still fit
//! turn     the time · volatile sections (what happened in the background) · the input,
//!          or the items that arrived with the judge's verdicts and confidence
//! ```
//!
//! The system message does not change between runs of the same kind (so a provider's
//! prompt cache keeps hitting); everything that changes goes into the turn. Sections come
//! from whatever capabilities the config lists: that is how another plugin adds itself to
//! the prompt.

use axon_contracts::agent::{RunKind, Verdict};
use axon_contracts::context::{
    self, BuildRequest, Built, Chunk, Compacted, ReadArgs, Section, SectionArgs, Spill, Spilled,
};
use axon_contracts::models::{self, ChatRequest, ChatResponse, Message, Role, RoleInfo};
use axon_contracts::{wake, Item};
use axon_kernel::capability::FnCapability;
use axon_kernel::envelope::{new_id, now_ms};
use axon_kernel::{async_trait, json, Ctx, Egress, FluentValue, Manifest, Plugin, Result, Value};
use rusqlite::{params, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ContextConfig {
    /// What the assistant calls itself.
    #[schemars(extend("x-level" = "basic"))]
    pub name: String,
    /// Your own standing instructions to the assistant, in your words.
    #[schemars(extend("x-level" = "basic"))]
    pub instructions: String,
    /// Capabilities that add a section to the prompt. `stable` sections change rarely and
    /// sit in the cached part; the others are shown with each turn.
    #[schemars(extend("x-level" = "internal"))]
    pub sections: Vec<SectionRef>,
    /// Characters of an item's text shown in a wake run.
    #[schemars(extend("x-level" = "internal"))]
    pub item_chars: usize,
    /// Characters of each item's text shown in a batch run.
    #[schemars(extend("x-level" = "internal"))]
    pub batch_item_chars: usize,
    /// Old turns are folded into a summary when the conversation fills this share of the
    /// space left for it …
    #[schemars(extend("x-level" = "advanced"))]
    pub compact_at: f64,
    /// … down to this share.
    #[schemars(extend("x-level" = "advanced"))]
    pub compact_to: f64,
    /// Window assumed for a role the model gateway does not describe.
    #[schemars(extend("x-level" = "internal"))]
    pub default_window: u32,
    /// Below this confidence the model is told the judge was unsure.
    #[schemars(extend("x-level" = "internal"))]
    pub unsure_below: f64,
    /// Days a text kept out of the context stays readable.
    #[schemars(extend("x-level" = "internal"))]
    pub spill_days: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct SectionRef {
    pub capability: String,
    #[serde(default)]
    pub stable: bool,
}

impl Default for ContextConfig {
    fn default() -> Self {
        let s = |capability: &str, stable| SectionRef {
            capability: capability.into(),
            stable,
        };
        ContextConfig {
            name: "Axon".into(),
            instructions: String::new(),
            sections: vec![
                s("memory.snapshot", true),
                s("skills.index", true),
                s("agent.digest", false),
            ],
            item_chars: 4000,
            batch_item_chars: 800,
            compact_at: 0.8,
            compact_to: 0.4,
            default_window: 16_000,
            unsure_below: 0.6,
            spill_days: 14,
        }
    }
}

/// A rough token count without a tokenizer: about four Latin characters per token, about
/// one token per CJK character. It only has to be on the safe side.
pub fn estimate(text: &str) -> u32 {
    let (mut ascii, mut wide) = (0u32, 0u32);
    for c in text.chars() {
        if c.is_ascii() {
            ascii += 1;
        } else {
            wide += 1;
        }
    }
    ascii.div_ceil(4) + wide
}

fn message_tokens(m: &Message) -> u32 {
    let calls: u32 = m
        .tool_calls
        .iter()
        .map(|c| estimate(&c.name) + estimate(&c.arguments.to_string()) + 8)
        .sum();
    estimate(&m.content) + calls + 4
}

fn cut_chars(text: &str, chars: usize) -> (String, bool) {
    let mut it = text.char_indices();
    match it.nth(chars) {
        Some((at, _)) => (text[..at].to_string(), true),
        None => (text.to_string(), false),
    }
}

const SPILL_CHUNK: usize = 4000;

#[derive(Default)]
pub struct Context;

#[async_trait]
impl Plugin for Context {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "context".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [context::BUILD, context::SPILL, context::READ].map(String::from).to_vec(),
            egress: Egress::None,
            config_schema: serde_json::to_value(schemars::schema_for!(ContextConfig))
                .unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: ContextConfig = ctx.config_as()?;
        ctx.i18n.load(
            "context",
            &[
                ("en", include_str!("../../../locales/en/prompts/context.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/prompts/context.ftl")),
                ("ja", include_str!("../../../locales/ja/prompts/context.ftl")),
            ],
        )?;
        ctx.store.migrate(
            "context",
            &["CREATE TABLE context_spill (handle TEXT PRIMARY KEY, ts INTEGER NOT NULL, text TEXT NOT NULL);"],
        )?;
        let old = now_ms() - cfg.spill_days as i64 * 24 * 60 * 60 * 1000;
        ctx.store.with(|c| {
            c.execute("DELETE FROM context_spill WHERE ts < ?1", [old])?;
            Ok(())
        })?;
        let inner = Arc::new(Inner { ctx: ctx.clone(), cfg });

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            context::BUILD,
            "Build what the model is shown for a run.",
            move |req: BuildRequest, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.build(req).await?)?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            context::SPILL,
            "Keep a long text out of the context, leaving a handle to read the rest.",
            move |args: Spill, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.spill(args)?)?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            context::READ,
            "Read more of a text that was cut. The note at the cut gives the handle and the offset to continue from.",
            move |args: ReadArgs, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.read(args)?)?) }
            },
        ))
    }
}

struct Inner {
    ctx: Ctx,
    cfg: ContextConfig,
}

impl Inner {
    fn t(&self, key: &str) -> String {
        self.ctx.i18n.t(key, &[])
    }

    fn t1(&self, key: &str, name: &str, value: &str) -> String {
        self.ctx.i18n.t(key, &[(name, FluentValue::from(value))])
    }

    async fn window(&self, role: &str) -> u32 {
        let roles: Vec<RoleInfo> = match self.ctx.invoke(models::ROLES, json!({})).await {
            Ok(v) => serde_json::from_value(v).unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        roles
            .iter()
            .find(|r| r.role == role)
            .or_else(|| roles.iter().find(|r| r.role == "chat"))
            .map(|r| r.window)
            .unwrap_or(self.cfg.default_window)
    }

    /// Texts of the configured sections: (stable, volatile).
    async fn sections(&self, req: &BuildRequest) -> (Vec<String>, Vec<String>) {
        let args = json!(SectionArgs {
            kind: req.kind,
            query: req.input.clone(),
        });
        let (mut stable, mut volatile) = (Vec::new(), Vec::new());
        for s in &self.cfg.sections {
            if !self.ctx.has(&s.capability) {
                continue;
            }
            let text = match self.ctx.invoke(&s.capability, args.clone()).await {
                Ok(v) => serde_json::from_value::<Section>(v).map(|s| s.text).unwrap_or_default(),
                Err(e) => {
                    tracing::warn!("context: section {} failed: {e}", s.capability);
                    String::new()
                }
            };
            let text = text.trim().to_string();
            if text.is_empty() {
                continue;
            }
            if s.stable {
                stable.push(text);
            } else {
                volatile.push(text);
            }
        }
        (stable, volatile)
    }

    fn system(&self, kind: RunKind, stable: &[String], summary: Option<&str>) -> String {
        let mut parts = vec![
            self.t1("prompt-system", "name", &self.cfg.name),
            self.t(&format!("prompt-{}", kind.as_str())),
        ];
        let own = self.cfg.instructions.trim();
        if !own.is_empty() {
            parts.push(format!("{}\n{own}", self.t("persona-header")));
        }
        parts.extend(stable.iter().cloned());
        if let Some(s) = summary.map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(format!("{}\n{s}", self.t("summary-header")));
        }
        parts.join("\n\n")
    }

    fn local_time(ms: i64) -> String {
        use chrono::{Local, TimeZone};
        match Local.timestamp_millis_opt(ms).single() {
            Some(t) => t.format("%Y-%m-%d %H:%M (%a, UTC%:z)").to_string(),
            None => ms.to_string(),
        }
    }

    fn verdict_line(&self, v: &Verdict) -> String {
        let confidence = format!("{:.2}", v.confidence);
        let args = |condition: &str| -> Vec<(&str, FluentValue<'_>)> {
            vec![
                ("choice", FluentValue::from(v.choice.clone())),
                ("confidence", FluentValue::from(confidence.clone())),
                ("condition", FluentValue::from(condition.to_string())),
            ]
        };
        if v.question == wake::Q_WAKE {
            self.ctx.i18n.t("verdict-wake", &args(""))
        } else {
            self.ctx.i18n.t("verdict-watch", &args(&v.instructions))
        }
    }

    fn item_block(&self, n: usize, item: &Item, verdicts: &[Verdict], chars: usize) -> String {
        let mut lines = vec![
            self.t1("item-header", "n", &n.to_string()),
            self.ctx.i18n.t(
                "item-id",
                &[
                    ("id", FluentValue::from(item.id.clone())),
                    ("source", FluentValue::from(item.source.clone())),
                ],
            ),
        ];
        if let Some(from) = &item.from {
            lines.push(self.t1("item-from", "from", from));
        }
        if !item.title.is_empty() {
            lines.push(self.t1("item-title", "title", &item.title));
        }
        lines.push(self.t1("item-time", "time", &Self::local_time(item.ts)));
        for (on, key) in [
            (item.hints.bulk, "item-bulk"),
            (item.hints.automated, "item-automated"),
            (item.hints.known_sender, "item-known"),
            (item.hints.in_thread, "item-thread"),
        ] {
            if on {
                lines.push(self.t(key));
            }
        }
        let (text, was_cut) = cut_chars(item.text.trim(), chars);
        lines.push(String::new());
        lines.push(text);
        if was_cut {
            lines.push(self.t("item-cut"));
        }
        let mine: Vec<&Verdict> = verdicts.iter().filter(|v| v.item == item.id).collect();
        if !mine.is_empty() {
            lines.push(String::new());
            lines.extend(mine.iter().map(|v| self.verdict_line(v)));
            // Unsure means: no verdict that fired was confident.
            let best = mine.iter().map(|v| v.confidence).fold(0.0, f64::max);
            if best < self.cfg.unsure_below {
                lines.push(self.t("verdict-unsure"));
            }
        }
        lines.join("\n")
    }

    fn turn(&self, req: &BuildRequest, volatile: &[String]) -> String {
        let mut parts = vec![self.t1("turn-now", "time", &Self::local_time(now_ms()))];
        if !volatile.is_empty() {
            parts.push(format!("{}\n{}", self.t("turn-digest"), volatile.join("\n")));
        }
        if let Some(level) = &req.level {
            parts.push(self.t1("turn-level", "level", level));
        }
        let chars = if req.kind == RunKind::Batch {
            self.cfg.batch_item_chars
        } else {
            self.cfg.item_chars
        };
        for (i, item) in req.items.iter().enumerate() {
            parts.push(self.item_block(i + 1, item, &req.verdicts, chars));
        }
        let input = req.input.trim();
        if !input.is_empty() {
            match req.kind {
                RunKind::Chat => parts.push(input.to_string()),
                _ => parts.push(format!("{}\n{input}", self.t("turn-task"))),
            }
        }
        parts.join("\n\n")
    }

    async fn build(&self, req: BuildRequest) -> Result<Built> {
        let (stable, volatile) = self.sections(&req).await;
        let turn = self.turn(&req, &volatile);
        let window = self.window(&req.role).await;
        let mut summary = req.summary.clone();
        let mut history = req.history.as_slice();
        let mut compacted = None;

        let fixed = estimate(&self.system(req.kind, &stable, summary.as_deref())) + estimate(&turn) + 16;
        let room = window.saturating_sub(req.reserve).saturating_sub(fixed) as f64;
        let used: u32 = history.iter().map(message_tokens).sum();
        if used as f64 > room * self.cfg.compact_at {
            let dropped = Self::fold_point(history, (room * self.cfg.compact_to) as u32);
            if dropped > 0 {
                let text = self.summarise(summary.as_deref(), &history[..dropped]).await;
                summary = Some(text.clone());
                history = &history[dropped..];
                compacted = Some(Compacted { summary: text, dropped });
            }
        }

        let mut messages = vec![Message::system(self.system(req.kind, &stable, summary.as_deref()))];
        messages.extend(history.iter().cloned());
        messages.push(Message::user(turn.clone()));
        let tokens = messages.iter().map(message_tokens).sum();
        Ok(Built {
            messages,
            turn,
            compacted,
            tokens,
        })
    }

    /// How many messages to fold so that the rest fits `target` tokens. The rest always
    /// starts at a user message, so a tool call is never separated from its result.
    fn fold_point(history: &[Message], target: u32) -> usize {
        let mut rest: u32 = history.iter().map(message_tokens).sum();
        for (i, m) in history.iter().enumerate() {
            if rest <= target && m.role == Role::User {
                return i;
            }
            rest -= message_tokens(m);
        }
        history.len()
    }

    /// A summary of the folded turns, merged with the earlier summary. If the model
    /// cannot be reached the earlier summary stands: the old turns are lost to the prompt
    /// but remain searchable in the session store.
    async fn summarise(&self, earlier: Option<&str>, turns: &[Message]) -> String {
        let earlier = earlier.unwrap_or("").trim();
        let mut text = String::new();
        if !earlier.is_empty() {
            text.push_str(&format!("{}\n{earlier}\n\n", self.t("compact-earlier")));
        }
        text.push_str(&self.t("compact-turns"));
        for m in turns {
            let (role, keep) = match m.role {
                Role::User => ("user", 2000),
                Role::Assistant => ("assistant", 2000),
                Role::Tool => ("tool", 400),
                Role::System => continue,
            };
            let mut body = cut_chars(&m.content, keep).0;
            for c in &m.tool_calls {
                body.push_str(&format!(" [{} {}]", c.name, cut_chars(&c.arguments.to_string(), 200).0));
            }
            text.push_str(&format!("\n{role}: {body}"));
        }
        let request = ChatRequest {
            role: "compact".into(),
            messages: vec![Message::system(self.t("compact-prompt")), Message::user(text)],
            tools: Vec::new(),
            max_tokens: Some(800),
            temperature: None,
            stream: false,
            purpose: "compact".into(),
        };
        let reply = match serde_json::to_value(&request) {
            Ok(v) => self.ctx.invoke(models::CHAT, v).await,
            Err(e) => Err(e.into()),
        };
        match reply.and_then(|v| Ok(serde_json::from_value::<ChatResponse>(v)?)) {
            Ok(r) if !r.message.content.trim().is_empty() => r.message.content.trim().to_string(),
            Ok(_) => earlier.to_string(),
            Err(e) => {
                tracing::warn!("context: could not summarise old turns: {e}");
                earlier.to_string()
            }
        }
    }

    fn spill(&self, args: Spill) -> Result<Spilled> {
        let total = args.text.chars().count();
        if total <= args.keep {
            return Ok(Spilled {
                text: args.text,
                handle: None,
            });
        }
        let handle = new_id();
        self.ctx.store.with(|c| {
            c.execute(
                "INSERT INTO context_spill (handle, ts, text) VALUES (?1, ?2, ?3)",
                params![handle, now_ms(), args.text],
            )?;
            Ok(())
        })?;
        let (kept, _) = cut_chars(&args.text, args.keep);
        let note = self.ctx.i18n.t(
            "spill-note",
            &[
                ("total", FluentValue::from(total.to_string())),
                ("handle", FluentValue::from(handle.clone())),
                ("offset", FluentValue::from(args.keep.to_string())),
            ],
        );
        Ok(Spilled {
            text: format!("{kept}\n{note}"),
            handle: Some(handle),
        })
    }

    fn read(&self, args: ReadArgs) -> Result<Chunk> {
        let text: Option<String> = self.ctx.store.with(|c| {
            Ok(c.query_row("SELECT text FROM context_spill WHERE handle = ?1", [&args.handle], |r| r.get(0))
                .optional()?)
        })?;
        let Some(text) = text else {
            return Err(axon_kernel::Error::InvalidArgs {
                capability: context::READ.into(),
                message: format!("no text is kept under the handle {}", args.handle),
            });
        };
        let chunk: String = text.chars().skip(args.offset).take(SPILL_CHUNK).collect();
        let end = args.offset + chunk.chars().count();
        Ok(Chunk {
            text: chunk,
            next: (end < text.chars().count()).then_some(end),
        })
    }
}
