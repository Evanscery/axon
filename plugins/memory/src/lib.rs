//! What the assistant knows about its user: two short lists that are always in the
//! prompt. The profile holds facts and standing preferences, the notes hold lessons
//! from doing things. Each list has a character limit; when it is full the model is
//! told so and has to merge or drop entries, which keeps the lists worth reading.
//!
//! The full history is not here: every session is searchable through `agent.recall`.

use axon_contracts::context::{Section, SectionArgs};
use axon_contracts::memory::{self, Changed, Edit, Entry, Remember, State, Target};
use axon_contracts::sync::{self, Apply, Item};
use axon_kernel::capability::FnCapability;
use axon_kernel::envelope::now_ms;
use axon_kernel::{async_trait, Ctx, Egress, Error, FluentValue, Manifest, Plugin, Result, Value};
use rusqlite::params;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MemoryConfig {
    /// Characters the profile may hold.
    #[schemars(extend("x-level" = "advanced", "x-evolvable" = false))]
    pub profile_chars: usize,
    /// Characters the notes may hold.
    #[schemars(extend("x-level" = "advanced", "x-evolvable" = false))]
    pub notes_chars: usize,
    /// Longest single entry, in characters.
    #[schemars(extend("x-level" = "advanced"))]
    pub entry_chars: usize,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        MemoryConfig { profile_chars: 1500, notes_chars: 2500, entry_chars: 300 }
    }
}

#[derive(Default)]
pub struct Memory;

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

#[derive(Clone)]
struct Inner {
    ctx: Ctx,
    cfg: MemoryConfig,
}

fn name(t: Target) -> &'static str {
    match t {
        Target::Profile => "profile",
        Target::Notes => "notes",
    }
}

fn size(list: &[Entry]) -> usize {
    list.iter().map(|e| e.text.chars().count()).sum()
}

impl Inner {
    fn limit(&self, t: Target) -> usize {
        match t {
            Target::Profile => self.cfg.profile_chars,
            Target::Notes => self.cfg.notes_chars,
        }
    }

    fn list(&self, t: Target) -> Result<Vec<Entry>> {
        self.ctx.store.with(|db| {
            let mut stmt = db.prepare("SELECT id, text, ts, by FROM memory_entries WHERE target = ?1 ORDER BY id")?;
            let rows = stmt.query_map([name(t)], |r| {
                Ok(Entry { id: r.get(0)?, text: r.get(1)?, ts: r.get(2)?, by: r.get(3)? })
            })?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        })
    }

    fn state(&self) -> Result<State> {
        Ok(State {
            profile: self.list(Target::Profile)?,
            notes: self.list(Target::Notes)?,
            profile_limit: self.cfg.profile_chars,
            notes_limit: self.cfg.notes_chars,
        })
    }

    /// The message goes back to the model, in the user's language like the rest of
    /// its prompt.
    fn refuse(&self, key: &str, args: &[(&str, FluentValue)]) -> Error {
        Error::InvalidArgs { capability: memory::REMEMBER.into(), message: self.ctx.i18n.t(key, args) }
    }

    /// The one entry of the list that contains `old`.
    fn find<'a>(&self, list: &'a [Entry], old: Option<&str>) -> Result<&'a Entry> {
        let old = old.map(str::trim).unwrap_or_default();
        let arg = [("old", FluentValue::from(old.to_string()))];
        if old.is_empty() {
            return Err(self.refuse("memory-no-match", &arg));
        }
        let mut hits = list.iter().filter(|e| e.text.contains(old));
        match (hits.next(), hits.next()) {
            (Some(e), None) => Ok(e),
            // The same text twice cannot happen (adding an existing entry does nothing),
            // so a longer fragment always tells them apart.
            (Some(_), Some(_)) => Err(self.refuse("memory-many-match", &arg)),
            _ => Err(self.refuse("memory-no-match", &arg)),
        }
    }

    fn remember(&self, r: Remember, by: &str) -> Result<State> {
        let text = r.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let list = self.list(r.target)?;
        let (limit, used) = (self.limit(r.target), size(&list));
        let len = text.chars().count();
        let fits = |freed: usize| -> Result<()> {
            if len == 0 || len > self.cfg.entry_chars {
                return Err(self.refuse("memory-too-long", &[("limit", FluentValue::from(self.cfg.entry_chars))]));
            }
            if used - freed + len > limit {
                return Err(self.refuse(
                    "memory-full",
                    &[("limit", FluentValue::from(limit)), ("used", FluentValue::from(used))],
                ));
            }
            Ok(())
        };
        let target = name(r.target);
        let changed = match r.action {
            Edit::Add => {
                if list.iter().any(|e| e.text == text) {
                    false
                } else {
                    fits(0)?;
                    self.ctx.store.with(|db| {
                        db.execute(
                            "INSERT INTO memory_entries (target, text, ts, by) VALUES (?1, ?2, ?3, ?4)",
                            params![target, text, now_ms(), by],
                        )?;
                        Ok(())
                    })?;
                    true
                }
            }
            Edit::Replace => {
                let e = self.find(&list, r.old.as_deref())?;
                fits(e.text.chars().count())?;
                self.ctx.store.with(|db| {
                    db.execute(
                        "UPDATE memory_entries SET text = ?2, ts = ?3, by = ?4 WHERE id = ?1",
                        params![e.id, text, now_ms(), by],
                    )?;
                    Ok(())
                })?;
                true
            }
            Edit::Remove => {
                let e = self.find(&list, r.old.as_deref())?;
                self.ctx.store.with(|db| {
                    db.execute("DELETE FROM memory_entries WHERE id = ?1", [e.id])?;
                    Ok(())
                })?;
                true
            }
        };
        if changed {
            let ev = Changed { target: r.target, action: r.action, text, by: by.to_string() };
            self.ctx.emit(memory::TOPIC_CHANGED, serde_json::to_value(ev)?)?;
        }
        self.state()
    }

    fn sync_state(&self) -> Result<Vec<Item>> {
        let mut out = Vec::new();
        for t in [Target::Profile, Target::Notes] {
            for e in self.list(t)? {
                let value = serde_json::json!({ "target": name(t), "text": e.text });
                out.push(Item { key: format!("{}:{}", name(t), e.text), value });
            }
        }
        Ok(out)
    }

    /// Entries are their text: a changed one is the old removed and the new added.
    fn sync_apply(&self, a: Apply) -> Result<()> {
        let target = |s: &str| match s {
            "profile" => Some(Target::Profile),
            "notes" => Some(Target::Notes),
            _ => None,
        };
        let mut changed = Vec::new();
        for key in a.delete {
            let Some((t, text)) = key.split_once(':') else { continue };
            let Some(t) = target(t) else { continue };
            let n = self.ctx.store.with(|db| {
                Ok(db.execute("DELETE FROM memory_entries WHERE target = ?1 AND text = ?2", params![name(t), text])?)
            })?;
            if n > 0 {
                changed.push(Changed { target: t, action: Edit::Remove, text: text.to_string(), by: sync::BY.into() });
            }
        }
        for item in a.put {
            let (Some(t), Some(text)) = (item.value["target"].as_str().and_then(target), item.value["text"].as_str()) else { continue };
            let n = self.ctx.store.with(|db| {
                Ok(db.execute(
                    "INSERT INTO memory_entries (target, text, ts, by) SELECT ?1, ?2, ?3, ?4
                     WHERE NOT EXISTS (SELECT 1 FROM memory_entries WHERE target = ?1 AND text = ?2)",
                    params![name(t), text, now_ms(), sync::BY],
                )?)
            })?;
            if n > 0 {
                changed.push(Changed { target: t, action: Edit::Add, text: text.to_string(), by: sync::BY.into() });
            }
        }
        for ev in changed {
            self.ctx.emit(memory::TOPIC_CHANGED, serde_json::to_value(ev)?)?;
        }
        Ok(())
    }

    /// Both lists as the prompt shows them. The headers carry how full each list is, so
    /// the model tidies up before it runs out of room.
    fn snapshot(&self) -> Result<String> {
        let mut out = String::new();
        for (t, key) in [(Target::Profile, "memory-profile"), (Target::Notes, "memory-notes")] {
            let list = self.list(t)?;
            let args = [("used", FluentValue::from(size(&list))), ("limit", FluentValue::from(self.limit(t)))];
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&self.ctx.i18n.t(key, &args));
            out.push('\n');
            if list.is_empty() {
                out.push_str(&self.ctx.i18n.t("memory-empty", &[]));
                out.push('\n');
            }
            for e in &list {
                out.push_str("- ");
                out.push_str(&e.text);
                out.push('\n');
            }
        }
        Ok(out.trim_end().to_string())
    }
}

#[async_trait]
impl Plugin for Memory {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "memory".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [memory::SNAPSHOT, memory::REMEMBER, memory::STATE, memory::SYNC_STATE, memory::SYNC_APPLY]
                .map(String::from)
                .to_vec(),
            emits: vec![memory::TOPIC_CHANGED.into()],
            egress: Egress::None,
            config_schema: serde_json::to_value(schemars::schema_for!(MemoryConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: MemoryConfig = ctx.config_as()?;
        ctx.i18n.load(
            "memory",
            &[
                ("en", include_str!("../../../locales/en/memory.ftl")), ("en", include_str!("../../../locales/en/prompts/memory.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/memory.ftl")), ("zh-CN", include_str!("../../../locales/zh-CN/prompts/memory.ftl")),
                ("ja", include_str!("../../../locales/ja/memory.ftl")), ("ja", include_str!("../../../locales/ja/prompts/memory.ftl")),
            ],
        )?;
        ctx.store.migrate(
            "memory",
            &["CREATE TABLE memory_entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT, target TEXT NOT NULL,
                text TEXT NOT NULL, ts INTEGER NOT NULL, by TEXT NOT NULL
            );"],
        )?;
        let inner = Inner { ctx: ctx.clone(), cfg };

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            memory::SNAPSHOT,
            "What is known about the user, as shown in the prompt.",
            move |_: SectionArgs, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(Section { text: i.snapshot()? })?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            memory::REMEMBER,
            "Keep something for every future conversation. target profile: a lasting fact about the user (who they are, \
             people around them, preferences, standing instructions). target notes: a lesson from doing something for \
             them (what worked, what they corrected). One short self-contained sentence per entry. Not for things that \
             only matter today, and not for what a search of past sessions would find anyway. When something changed, \
             replace the old entry (action replace, old = a fragment of it) instead of adding a second one.",
            move |r: Remember, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.remember(r, &cx.caller)?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(memory::STATE, "Both lists and their limits.", move |_: NoArgs, _cx| {
            let i = i.clone();
            async move { Ok(serde_json::to_value(i.state()?)?) }
        }))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(memory::SYNC_STATE, "Both lists, for the user's other devices.", move |_: NoArgs, _cx| {
            let i = i.clone();
            async move { Ok(serde_json::to_value(i.sync_state()?)?) }
        }))?;
        let i = inner;
        ctx.provide(FnCapability::new(memory::SYNC_APPLY, "What another device changed.", move |a: Apply, _cx| {
            let i = i.clone();
            async move {
                i.sync_apply(a)?;
                Ok(serde_json::json!({}))
            }
        }))
    }
}
