//! Procedural memory: how to do a recurring kind of task for this user. The prompt
//! carries one line per skill (name and when to use it); the model reads the body when
//! the task at hand matches, and writes or patches a skill after it worked something
//! out or was corrected.
//!
//! The list of names and descriptions is bounded like the memory lists: when it is
//! full the model has to remove, merge or shorten, which keeps the index worth its
//! place in every prompt. Every change keeps the state before it (`skills.revert`).
//!
//! A skill is stored as its three parts; `skills.import` and `skills.export` speak the
//! `SKILL.md` text form, so skills move between Axon and other assistants.

mod file;

use axon_contracts::context::{Section, SectionArgs};
use axon_contracts::sync::{self, Apply, Item};
use axon_contracts::skills::{
    self, Action, Change, Changed, Enable, File, Named, Revert, Skill, Summary, Write, Written,
};
use axon_kernel::capability::FnCapability;
use axon_kernel::envelope::now_ms;
use axon_kernel::{async_trait, Ctx, Egress, Error, FluentValue, Manifest, Plugin, Result, Value};
use rusqlite::{params, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SkillsConfig {
    /// Characters the skill list in the prompt may hold: the names and descriptions of
    /// the skills that are switched on.
    #[schemars(extend("x-level" = "internal", "x-evolvable" = false))]
    pub index_chars: usize,
    /// Characters of a description shown in the prompt; a longer one is cut there.
    #[schemars(extend("x-level" = "internal"))]
    pub description_chars: usize,
    /// Longest skill body, in characters.
    #[schemars(extend("x-level" = "advanced", "x-evolvable" = false))]
    pub body_chars: usize,
    /// Earlier states kept per skill, for undoing changes.
    #[schemars(extend("x-level" = "advanced"))]
    pub versions: u32,
}

impl Default for SkillsConfig {
    fn default() -> Self {
        SkillsConfig { index_chars: 3000, description_chars: 200, body_chars: 12_000, versions: 20 }
    }
}

#[derive(Default)]
pub struct Skills;

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

#[derive(Clone)]
struct Inner {
    ctx: Ctx,
    cfg: SkillsConfig,
}

/// A stored skill.
struct Row {
    skill: Skill,
    enabled: bool,
}

fn cut(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

fn text(v: impl Into<String>) -> FluentValue<'static> {
    FluentValue::from(v.into())
}

impl Inner {
    /// The message goes back to the model, in the user's language like its prompt.
    fn refuse(&self, capability: &str, key: &str, args: &[(&str, FluentValue)]) -> Error {
        Error::InvalidArgs { capability: capability.into(), message: self.ctx.i18n.t(key, args) }
    }

    fn row(&self, name: &str) -> Result<Option<Row>> {
        self.ctx.store.with(|db| {
            Ok(db
                .query_row("SELECT description, body, enabled FROM skills_skills WHERE name = ?1", [name], |r| {
                    Ok(Row {
                        skill: Skill { name: name.to_string(), description: r.get(0)?, body: r.get(1)? },
                        enabled: r.get(2)?,
                    })
                })
                .optional()?)
        })
    }

    fn existing(&self, capability: &str, name: &str) -> Result<Row> {
        self.row(name)?
            .ok_or_else(|| self.refuse(capability, "skills-no-skill", &[("name", text(name))]))
    }

    fn list(&self) -> Result<Vec<Summary>> {
        self.ctx.store.with(|db| {
            let mut stmt = db.prepare(
                "SELECT name, description, enabled, ts, by, uses, used_ts FROM skills_skills ORDER BY name",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(Summary {
                    name: r.get(0)?,
                    description: r.get(1)?,
                    enabled: r.get(2)?,
                    ts: r.get(3)?,
                    by: r.get(4)?,
                    uses: r.get(5)?,
                    used_ts: r.get(6)?,
                })
            })?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        })
    }

    /// What one skill takes of the index.
    fn weight(&self, name: &str, description: &str) -> usize {
        name.chars().count() + description.chars().count().min(self.cfg.description_chars)
    }

    /// Refuses when the index would not hold `name` with `description` beside the
    /// other skills that are switched on.
    fn room(&self, capability: &str, name: &str, description: &str) -> Result<()> {
        let used: usize = self
            .list()?
            .iter()
            .filter(|s| s.enabled && s.name != name)
            .map(|s| self.weight(&s.name, &s.description))
            .sum();
        if used + self.weight(name, description) > self.cfg.index_chars {
            return Err(self.refuse(
                capability,
                "skills-full",
                &[("limit", FluentValue::from(self.cfg.index_chars)), ("used", FluentValue::from(used))],
            ));
        }
        Ok(())
    }

    /// The parts of a skill, checked and tidied.
    fn checked(&self, capability: &str, skill: Skill) -> Result<Skill> {
        if !file::valid_name(&skill.name) {
            let args = [("name", text(&skill.name)), ("limit", FluentValue::from(file::NAME_CHARS))];
            return Err(self.refuse(capability, "skills-bad-name", &args));
        }
        let description = file::one_line(&skill.description);
        if description.is_empty() {
            return Err(self.refuse(capability, "skills-need-description", &[]));
        }
        if description.chars().count() > file::DESCRIPTION_CHARS {
            let args = [("limit", FluentValue::from(file::DESCRIPTION_CHARS))];
            return Err(self.refuse(capability, "skills-description-too-long", &args));
        }
        let body = skill.body.trim().to_string();
        let length = body.chars().count();
        if length == 0 {
            return Err(self.refuse(capability, "skills-need-body", &[]));
        }
        if length > self.cfg.body_chars {
            let args = [("limit", FluentValue::from(self.cfg.body_chars)), ("length", FluentValue::from(length))];
            return Err(self.refuse(capability, "skills-too-long", &args));
        }
        Ok(Skill { name: skill.name, description, body })
    }

    /// Makes the skill `name` be `next` (None: gone), keeping what it was.
    fn put(&self, capability: &str, name: &str, next: Option<Skill>, by: &str) -> Result<Written> {
        self.put_with(capability, name, next, by, true)
    }

    /// `room`: refuse a skill the index has no room for (another device's is taken
    /// switched off instead).
    fn put_with(&self, capability: &str, name: &str, next: Option<Skill>, by: &str, room: bool) -> Result<Written> {
        let before = self.row(name)?;
        let next = next.map(|s| self.checked(capability, s)).transpose()?;
        let change = match (&before, &next) {
            (None, None) => return Err(self.refuse(capability, "skills-no-skill", &[("name", text(name))])),
            (Some(b), Some(n)) if b.skill == *n => {
                return Ok(Written { name: name.to_string(), change: Change::Unchanged, version: None })
            }
            (None, Some(_)) => Change::Created,
            (Some(_), Some(_)) => Change::Updated,
            (Some(_), None) => Change::Removed,
        };
        if let Some(n) = next.as_ref().filter(|_| room) {
            if before.as_ref().is_none_or(|b| b.enabled) {
                self.room(capability, name, &n.description)?;
            }
        }
        let (now, keep) = (now_ms(), self.cfg.versions.max(1));
        let old = before.map(|b| b.skill);
        let version = self.ctx.store.with(|db| {
            db.execute(
                "INSERT INTO skills_versions (name, description, body, ts, by) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![name, old.as_ref().map(|s| &s.description), old.as_ref().map(|s| &s.body), now, by],
            )?;
            let version = db.last_insert_rowid();
            db.execute(
                "DELETE FROM skills_versions WHERE name = ?1 AND id NOT IN
                 (SELECT id FROM skills_versions WHERE name = ?1 ORDER BY id DESC LIMIT ?2)",
                params![name, keep],
            )?;
            match &next {
                Some(n) => db.execute(
                    "INSERT INTO skills_skills (name, description, body, ts, by) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (name) DO UPDATE SET description = ?2, body = ?3, ts = ?4, by = ?5",
                    params![name, n.description, n.body, now, by],
                )?,
                None => db.execute("DELETE FROM skills_skills WHERE name = ?1", [name])?,
            };
            Ok(version)
        })?;
        let event = Changed { name: name.to_string(), change, by: by.to_string(), version };
        self.ctx.emit(skills::TOPIC_CHANGED, serde_json::to_value(event)?)?;
        Ok(Written { name: name.to_string(), change, version: Some(version) })
    }

    fn write(&self, w: Write, by: &str) -> Result<Written> {
        let cap = skills::WRITE;
        let name = w.name.trim().to_string();
        match w.action {
            Action::Save => {
                let description = match (w.description, self.row(&name)?) {
                    (Some(d), _) => d,
                    (None, Some(row)) => row.skill.description,
                    (None, None) => String::new(),
                };
                let skill = Skill { name: name.clone(), description, body: w.body.unwrap_or_default() };
                self.put(cap, &name, Some(skill), by)
            }
            Action::Patch => {
                let mut skill = self.existing(cap, &name)?.skill;
                let old = w.old.unwrap_or_default();
                if !old.is_empty() || w.description.is_none() {
                    let args = [("name", text(&name)), ("old", text(&old))];
                    let hits = if old.is_empty() { 0 } else { skill.body.matches(old.as_str()).count() };
                    match hits {
                        1 => skill.body = skill.body.replacen(old.as_str(), &w.new.unwrap_or_default(), 1),
                        0 => return Err(self.refuse(cap, "skills-no-match", &args)),
                        _ => return Err(self.refuse(cap, "skills-many-match", &args)),
                    }
                }
                if let Some(d) = w.description {
                    skill.description = d;
                }
                self.put(cap, &name, Some(skill), by)
            }
            Action::Remove => self.put(cap, &name, None, by),
        }
    }

    /// The body, for a run that is about to follow it. A run does not see skills that
    /// are switched off, and each reading is counted.
    fn read(&self, name: &str, by: &str) -> Result<Skill> {
        let name = name.trim();
        let row = self.existing(skills::READ, name)?;
        if by.starts_with("agent:") {
            if !row.enabled {
                return Err(self.refuse(skills::READ, "skills-no-skill", &[("name", text(name))]));
            }
            self.ctx.store.with(|db| {
                db.execute(
                    "UPDATE skills_skills SET uses = uses + 1, used_ts = ?2 WHERE name = ?1",
                    params![name, now_ms()],
                )?;
                Ok(())
            })?;
        }
        Ok(row.skill)
    }

    fn sync_state(&self) -> Result<Vec<Item>> {
        let mut out = Vec::new();
        for s in self.list()? {
            let Some(row) = self.row(&s.name)? else { continue };
            let value = serde_json::json!({ "description": row.skill.description, "body": row.skill.body, "enabled": row.enabled });
            out.push(Item { key: s.name, value });
        }
        Ok(out)
    }

    /// What does not pass the checks stays out; what has no room in the index comes in
    /// switched off.
    fn sync_apply(&self, a: Apply) -> Result<()> {
        let cap = skills::SYNC_APPLY;
        for name in a.delete {
            if self.row(&name)?.is_some() {
                self.put(cap, &name, None, sync::BY)?;
            }
        }
        for item in a.put {
            let v = &item.value;
            let skill = Skill {
                name: item.key.clone(),
                description: v["description"].as_str().unwrap_or_default().to_string(),
                body: v["body"].as_str().unwrap_or_default().to_string(),
            };
            let Ok(skill) = self.checked(cap, skill) else { continue };
            let enabled = v["enabled"].as_bool().unwrap_or(true) && self.room(cap, &skill.name, &skill.description).is_ok();
            self.put_with(cap, &item.key, Some(skill), sync::BY, false)?;
            self.ctx.store.with(|db| {
                db.execute("UPDATE skills_skills SET enabled = ?2 WHERE name = ?1", params![item.key, enabled])?;
                Ok(())
            })?;
        }
        Ok(())
    }

    fn import(&self, text: &str, by: &str) -> Result<Written> {
        let skill = file::parse(text).ok_or_else(|| self.refuse(skills::IMPORT, "skills-bad-file", &[]))?;
        let name = skill.name.clone();
        self.put(skills::IMPORT, &name, Some(skill), by)
    }

    fn enable(&self, e: Enable) -> Result<Summary> {
        let row = self.existing(skills::ENABLE, &e.name)?;
        if e.enabled && !row.enabled {
            self.room(skills::ENABLE, &e.name, &row.skill.description)?;
        }
        self.ctx.store.with(|db| {
            db.execute("UPDATE skills_skills SET enabled = ?2 WHERE name = ?1", params![e.name, e.enabled])?;
            Ok(())
        })?;
        let found = self.list()?.into_iter().find(|s| s.name == e.name);
        found.ok_or_else(|| self.refuse(skills::ENABLE, "skills-no-skill", &[("name", text(&e.name))]))
    }

    fn revert(&self, version: i64, by: &str) -> Result<Written> {
        let kept = self.ctx.store.with(|db| {
            Ok(db
                .query_row("SELECT name, description, body FROM skills_versions WHERE id = ?1", [version], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))
                })
                .optional()?)
        })?;
        let Some((name, description, body)) = kept else {
            return Err(self.refuse(skills::REVERT, "skills-no-version", &[]));
        };
        let skill = description.zip(body).map(|(description, body)| Skill { name: name.clone(), description, body });
        if skill.is_none() && self.row(&name)?.is_none() {
            // It did not exist then and does not exist now.
            return Ok(Written { name, change: Change::Unchanged, version: None });
        }
        self.put(skills::REVERT, &name, skill, by)
    }

    /// One line per skill that is switched on; nothing when there are none.
    fn index(&self) -> Result<String> {
        let list = self.list()?;
        let mut out = String::new();
        for s in list.iter().filter(|s| s.enabled) {
            if out.is_empty() {
                out.push_str(&self.ctx.i18n.t("skills-index", &[]));
            }
            out.push_str(&format!("\n- {}: {}", s.name, cut(&s.description, self.cfg.description_chars)));
        }
        Ok(out)
    }
}

#[async_trait]
impl Plugin for Skills {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "skills".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [
                skills::INDEX,
                skills::READ,
                skills::WRITE,
                skills::LIST,
                skills::IMPORT,
                skills::EXPORT,
                skills::ENABLE,
                skills::REVERT,
                skills::SYNC_STATE,
                skills::SYNC_APPLY,
            ]
            .map(String::from)
            .to_vec(),
            emits: vec![skills::TOPIC_CHANGED.into()],
            egress: Egress::None,
            config_schema: serde_json::to_value(schemars::schema_for!(SkillsConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: SkillsConfig = ctx.config_as()?;
        ctx.i18n.load(
            "skills",
            &[
                ("en", include_str!("../../../locales/en/skills.ftl")), ("en", include_str!("../../../locales/en/prompts/skills.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/skills.ftl")), ("zh-CN", include_str!("../../../locales/zh-CN/prompts/skills.ftl")),
                ("ja", include_str!("../../../locales/ja/skills.ftl")), ("ja", include_str!("../../../locales/ja/prompts/skills.ftl")),
            ],
        )?;
        ctx.store.migrate(
            "skills",
            &[
                "CREATE TABLE skills_skills (
                    name TEXT PRIMARY KEY, description TEXT NOT NULL, body TEXT NOT NULL,
                    enabled INTEGER NOT NULL DEFAULT 1, ts INTEGER NOT NULL, by TEXT NOT NULL,
                    uses INTEGER NOT NULL DEFAULT 0, used_ts INTEGER NOT NULL DEFAULT 0
                );",
                // What a skill was before a change; description and body are NULL when it
                // did not exist.
                "CREATE TABLE skills_versions (
                    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL,
                    description TEXT, body TEXT, ts INTEGER NOT NULL, by TEXT NOT NULL
                );",
            ],
        )?;
        let inner = Inner { ctx: ctx.clone(), cfg };

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            skills::INDEX,
            "The skills that are switched on, as shown in the prompt.",
            move |_: SectionArgs, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(Section { text: i.index()? })?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            skills::READ,
            "Read a skill from your skill list before doing what it covers.",
            move |a: Named, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.read(&a.name, &cx.caller)?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            skills::WRITE,
            "Keep a procedure for next time: how to do a kind of task for this user that will come up again (steps, \
             format, tone, pitfalls). Save one after you worked out something that took several steps, or after the \
             user corrected how you did it. The description is all you will see until you read the skill, so it says \
             when to use it. The body is written to be followed without this conversation. To change an existing \
             skill prefer action patch (old → new) over saving it whole. Facts about the user go to memory, not here.",
            move |w: Write, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.write(w, &cx.caller)?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(skills::LIST, "Every skill, by name.", move |_: NoArgs, _cx| {
            let i = i.clone();
            async move { Ok(serde_json::to_value(i.list()?)?) }
        }))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            skills::IMPORT,
            "Add or replace a skill from the text of a SKILL.md file.",
            move |f: File, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.import(&f.text, &cx.caller)?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(skills::EXPORT, "A skill as the text of a SKILL.md file.", move |a: Named, _cx| {
            let i = i.clone();
            async move {
                let row = i.existing(skills::EXPORT, a.name.trim())?;
                Ok(serde_json::to_value(File { text: file::format(&row.skill) })?)
            }
        }))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            skills::ENABLE,
            "Switch a skill on or off; off keeps it stored and out of the prompt.",
            move |e: Enable, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.enable(e)?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            skills::REVERT,
            "Put a skill back to what it was before a change.",
            move |r: Revert, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.revert(r.version, &cx.caller)?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(skills::SYNC_STATE, "The skills, for the user's other devices.", move |_: Value, _cx| {
            let i = i.clone();
            async move { Ok(serde_json::to_value(i.sync_state()?)?) }
        }))?;
        let i = inner;
        ctx.provide(FnCapability::new(skills::SYNC_APPLY, "What another device changed.", move |a: Apply, _cx| {
            let i = i.clone();
            async move {
                i.sync_apply(a)?;
                Ok(serde_json::json!({}))
            }
        }))
    }
}
