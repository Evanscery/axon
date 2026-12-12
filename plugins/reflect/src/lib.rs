//! Self-evolution. The assistant changes how it works for its user in three places:
//! what it knows (memory), how it does things (skills) and when it wakes up (learned
//! settings). Nothing changes silently: every change is a proposal with a reason and the
//! evidence for it, kept in a log, and each can be taken back on its own.
//!
//! A pass has two halves. The first is arithmetic: how the wake-ups of the last weeks
//! turned out decides whether the wake threshold and the weight of single senders move,
//! a little at a time and never far. The second needs judgement, so it is saved up: the
//! user's objections and the work that took many steps are collected, and when there is
//! enough of it one reflection run goes through all of it inside a token budget. Its
//! only way to change anything is `reflect.propose`.
//!
//! With `review` on, proposals wait for the user's yes instead of applying.

pub mod db;
pub mod tune;

use axon_contracts::agent::{self, caller_id, caller_kind, RunEnd, RunKind, RunRequest, RunResult, TranscriptQuery};
use axon_contracts::config::{self as settings, Change, Evolve, Get, Outcome, Verdict};
use axon_contracts::memory::{self, Edit, Remember, Target};
use axon_contracts::models::{Message, Role};
use axon_contracts::notify::{self, Feedback, Notification, Signal};
use axon_contracts::reflect::{self, Cycle, Decide, LogQuery, Proposal, Propose, Run, State, Status, Undo, What};
use axon_contracts::skills::{self, Written};
use axon_contracts::wake::{self, Action, Decision, LevelState};
use axon_kernel::capability::FnCapability;
use axon_kernel::config::LAYER_USER;
use axon_kernel::envelope::now_ms;
use axon_kernel::{async_trait, json, Ctx, Egress, Error, FluentValue, Manifest, Plugin, Result, Value};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;

/// The entry whose settings are tuned.
const WAKE: &str = "wake";
/// Who made a proposal that came from arithmetic.
pub const STATISTICS: &str = "statistics";
const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ReflectConfig {
    /// Ask first: a proposal waits for the user's yes before anything changes.
    #[schemars(extend("x-level" = "basic"))]
    pub review: bool,
    /// Tune when to wake from how the wake-ups turned out.
    #[schemars(extend("x-level" = "basic"))]
    pub tune: bool,
    /// Hours between passes. 0: only when asked.
    #[schemars(extend("x-level" = "advanced"))]
    pub every_hours: u32,
    /// Days of wake-ups the arithmetic looks back over.
    #[schemars(extend("x-level" = "advanced"))]
    pub window_days: u32,
    /// Objections and pieces of multi-step work needed before the model is asked.
    #[schemars(extend("x-level" = "internal"))]
    pub min_signals: u32,
    /// Token budget of one reflection run. 0: the model is never asked.
    #[schemars(extend("x-level" = "advanced"))]
    pub run_tokens: u64,
    /// Characters of collected material handed to the reflection run.
    #[schemars(extend("x-level" = "internal"))]
    pub material_chars: usize,
    /// Changes one reflection run may make.
    #[schemars(extend("x-level" = "advanced"))]
    pub max_proposals: u32,
    /// Judged wake-ups needed before the wake threshold moves.
    #[schemars(extend("x-level" = "advanced"))]
    pub min_samples: u32,
    /// Furthest the wake threshold may drift from where tuning began.
    #[schemars(extend("x-level" = "advanced"))]
    pub max_shift: f64,
    /// Tool calls a run needs to count as work worth learning a procedure from.
    #[schemars(extend("x-level" = "internal"))]
    pub task_steps: usize,
}

impl Default for ReflectConfig {
    fn default() -> Self {
        ReflectConfig {
            review: false,
            tune: true,
            every_hours: 24,
            window_days: 14,
            min_signals: 3,
            run_tokens: 30_000,
            material_chars: 8000,
            max_proposals: 6,
            min_samples: 8,
            max_shift: 0.15,
            task_steps: 4,
        }
    }
}

#[derive(Default)]
pub struct Reflect {
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

/// What takes an applied proposal back.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Back {
    Memory(Remember),
    /// The skill version to return to.
    Skill(i64),
    Config(Vec<Change>),
}

/// One wake-up the threshold let through, and how it turned out.
struct Sample<'a> {
    decision: &'a Decision,
    pos: f64,
    neg: f64,
    /// Message id of how it turned out.
    how: &'static str,
}

fn how(decision: &Decision, signal: Option<Signal>) -> &'static str {
    if decision.outcome.as_deref() == Some("quiet") {
        return "reflect-out-quiet";
    }
    match signal {
        Some(Signal::Up) => "reflect-out-up",
        Some(Signal::Acted) => "reflect-out-acted",
        Some(Signal::Opened) => "reflect-out-opened",
        Some(Signal::Down) => "reflect-out-down",
        Some(Signal::Muted) => "reflect-out-muted",
        Some(Signal::Dismissed) | None => "reflect-out-dismissed",
    }
}

fn clip(text: &str, chars: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= chars {
        return line;
    }
    let mut cut: String = line.chars().take(chars.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// What an error says, without the name of the capability that raised it.
fn said(e: &Error) -> String {
    match e {
        Error::InvalidArgs { message, .. } => message.clone(),
        Error::Refused(m) => m.clone(),
        e => e.to_string(),
    }
}

/// The edit that turns `new` back into `old`, given that one edit made the difference.
fn inverse(target: Target, old: &[memory::Entry], new: &[memory::Entry]) -> Option<Remember> {
    if let Some(added) = new.iter().find(|e| !old.iter().any(|o| o.id == e.id)) {
        return Some(Remember { target, action: Edit::Remove, text: String::new(), old: Some(added.text.clone()) });
    }
    if let Some(gone) = old.iter().find(|o| !new.iter().any(|e| e.id == o.id)) {
        return Some(Remember { target, action: Edit::Add, text: gone.text.clone(), old: None });
    }
    old.iter().find_map(|o| {
        let e = new.iter().find(|e| e.id == o.id)?;
        (e.text != o.text).then(|| Remember {
            target,
            action: Edit::Replace,
            text: o.text.clone(),
            old: Some(e.text.clone()),
        })
    })
}

/// Material for the reflection run, cut off at a number of characters.
struct Material {
    out: String,
    room: usize,
}

impl Material {
    fn section(&mut self, header: String, lines: Vec<String>) {
        let mut open = false;
        for line in lines {
            let n = line.chars().count() + 1;
            if n > self.room {
                break;
            }
            if !open {
                self.out.push_str("\n\n");
                self.out.push_str(&header);
                open = true;
            }
            self.out.push('\n');
            self.out.push_str(&line);
            self.room -= n;
        }
    }
}

#[derive(Clone)]
struct Inner {
    ctx: Ctx,
    cfg: ReflectConfig,
    /// Held for the length of a pass: one at a time.
    busy: Arc<tokio::sync::Mutex<()>>,
}

impl Inner {
    fn t(&self, key: &str, args: &[(&str, FluentValue)]) -> String {
        self.ctx.i18n.t(key, args)
    }

    fn refuse(&self, capability: &str, key: &str, args: &[(&str, FluentValue)]) -> Error {
        Error::InvalidArgs { capability: capability.into(), message: self.t(key, args) }
    }

    async fn call<A: Serialize, R: DeserializeOwned>(&self, capability: &str, args: &A) -> Result<R> {
        Ok(serde_json::from_value(self.ctx.invoke(capability, serde_json::to_value(args)?).await?)?)
    }

    fn since(&self, now: i64) -> i64 {
        now - self.cfg.window_days as i64 * DAY_MS
    }

    fn changed(&self, p: &Proposal) {
        match serde_json::to_value(p) {
            Ok(v) => {
                if let Err(e) = self.ctx.emit(reflect::TOPIC_CHANGED, v) {
                    tracing::warn!(error = %e, "reflect: could not announce a proposal");
                }
            }
            Err(e) => tracing::warn!(error = %e, "reflect: could not announce a proposal"),
        }
    }

    /// What a proposal is about (so the same thing is not proposed against the user's
    /// answer) and the line that says what changes.
    fn describe(&self, what: &What) -> (String, String) {
        let text = |s: &str| [("text", FluentValue::from(clip(s, 200)))];
        match what {
            What::Memory(r) => {
                let target = match r.target {
                    Target::Profile => "profile",
                    Target::Notes => "notes",
                };
                let old = r.old.as_deref().unwrap_or_default();
                match r.action {
                    Edit::Add => (format!("memory:{target}:{}", clip(&r.text, 300)), self.t("reflect-sum-memory-add", &text(&r.text))),
                    Edit::Replace => {
                        (format!("memory:{target}:{}", clip(&r.text, 300)), self.t("reflect-sum-memory-replace", &text(&r.text)))
                    }
                    Edit::Remove => (format!("memory:{target}:-{}", clip(old, 300)), self.t("reflect-sum-memory-remove", &text(old))),
                }
            }
            What::Skill(w) => {
                let key = match w.action {
                    skills::Action::Save => "reflect-sum-skill-save",
                    skills::Action::Patch => "reflect-sum-skill-patch",
                    skills::Action::Remove => "reflect-sum-skill-remove",
                };
                (format!("skill:{}", w.name.trim()), self.t(key, &[("name", FluentValue::from(w.name.trim().to_string()))]))
            }
            What::Config(changes) => {
                let key = changes.first().map(setting).unwrap_or_default();
                (key.clone(), key)
            }
        }
    }

    /// Makes the change and says how to take it back. None: it changed nothing.
    async fn apply(&self, what: &What) -> Result<Option<Back>> {
        match what {
            What::Memory(r) => {
                let before: memory::State = self.call(memory::STATE, &json!({})).await?;
                let after: memory::State = self.call(memory::REMEMBER, r).await?;
                let (old, new) = match r.target {
                    Target::Profile => (&before.profile, &after.profile),
                    Target::Notes => (&before.notes, &after.notes),
                };
                Ok(inverse(r.target, old, new).map(Back::Memory))
            }
            What::Skill(w) => {
                let done: Written = self.call(skills::WRITE, w).await?;
                Ok(match (done.change, done.version) {
                    (skills::Change::Unchanged, _) | (_, None) => None,
                    (_, Some(version)) => Some(Back::Skill(version)),
                })
            }
            What::Config(changes) => {
                let outcomes: Vec<Outcome> = self.call(settings::EVOLVE, &Evolve { changes: changes.clone() }).await?;
                let mut back = Vec::new();
                let (mut refused, mut moved) = (None, false);
                for (c, o) in changes.iter().zip(&outcomes) {
                    match o.result {
                        Verdict::Applied => {
                            moved |= o.before != c.value;
                            back.push(Change { id: c.id.clone(), path: c.path.clone(), value: o.before.clone() });
                        }
                        Verdict::Shadowed => refused = Some("reflect-shadowed"),
                        Verdict::Bounds => refused = Some("reflect-bounds"),
                    }
                }
                if let Some(key) = refused {
                    // All of a proposal or none of it.
                    if !back.is_empty() {
                        let _: Result<Vec<Outcome>> = self.call(settings::EVOLVE, &Evolve { changes: back }).await;
                    }
                    return Err(Error::Refused(self.t(key, &[])));
                }
                Ok(moved.then_some(Back::Config(back)))
            }
        }
    }

    async fn take_back(&self, back: Back) -> Result<()> {
        match back {
            Back::Memory(r) => {
                let _: memory::State = self.call(memory::REMEMBER, &r).await?;
            }
            Back::Skill(version) => {
                let _: Written = self.call(skills::REVERT, &skills::Revert { version }).await?;
            }
            // A setting the user has set themselves since stays theirs.
            Back::Config(changes) => {
                let _: Vec<Outcome> = self.call(settings::EVOLVE, &Evolve { changes }).await?;
            }
        }
        Ok(())
    }

    /// A threshold that just moved is judged by the wake-ups after it, not before.
    fn applied(&self, what: &What, now: i64) -> Result<()> {
        if let What::Config(changes) = what {
            for c in changes {
                db::set_mark(&self.ctx.store, &format!("tuned:{}", setting(c)), &now.to_string())?;
            }
        }
        Ok(())
    }

    /// Records a proposal and, unless the user reviews first, applies it.
    /// None: it would change nothing, so there is nothing to record.
    async fn settle(
        &self,
        by: &str,
        key: &str,
        what: What,
        summary: String,
        reason: String,
        evidence: Vec<String>,
    ) -> Result<Option<Proposal>> {
        let now = now_ms();
        let undo;
        let mut new = db::New {
            ts: now,
            by,
            key,
            what: &what,
            summary: &summary,
            reason: &reason,
            evidence: &evidence,
            state: State::Pending,
            undo: None,
        };
        if !self.cfg.review {
            let Some(back) = self.apply(&what).await? else {
                return Ok(None);
            };
            undo = serde_json::to_value(back)?;
            new.state = State::Applied;
            new.undo = Some(&undo);
            self.applied(&what, now)?;
        }
        let p = db::insert(&self.ctx.store, new)?;
        self.changed(&p);
        Ok(Some(p))
    }

    async fn propose(&self, p: Propose, caller: &str) -> Result<Proposal> {
        let refuse = |key: &str, args: &[(&str, FluentValue)]| self.refuse(reflect::PROPOSE, key, args);
        if caller_kind(caller) != Some(RunKind::Reflect) {
            return Err(refuse("reflect-only-reflection", &[]));
        }
        let reason = clip(&p.reason, 600);
        if reason.is_empty() {
            return Err(refuse("reflect-need-reason", &[]));
        }
        let what = match (p.memory, p.skill) {
            (Some(m), None) => What::Memory(m),
            (None, Some(s)) => What::Skill(s),
            _ => return Err(refuse("reflect-one-thing", &[])),
        };
        if db::made_by(&self.ctx.store, caller)? >= self.cfg.max_proposals {
            return Err(refuse("reflect-enough", &[("limit", FluentValue::from(self.cfg.max_proposals))]));
        }
        let (key, summary) = self.describe(&what);
        if db::settled(&self.ctx.store, &key, self.since(now_ms()))? {
            return Err(refuse("reflect-settled", &[]));
        }
        let evidence = p.evidence.iter().map(|e| clip(e, 400)).filter(|e| !e.is_empty()).take(8).collect();
        // What memory or skills refuse (full, too long, no such entry) goes back to the
        // model as it is, so it can do better.
        match self.settle(caller, &key, what, summary, reason, evidence).await? {
            Some(p) => Ok(p),
            None => Err(refuse("reflect-nothing-changes", &[])),
        }
    }

    fn proposal(&self, capability: &str, id: i64) -> Result<Proposal> {
        db::get(&self.ctx.store, id)?
            .ok_or_else(|| self.refuse(capability, "reflect-no-proposal", &[("id", FluentValue::from(id))]))
    }

    async fn decide(&self, d: Decide) -> Result<Proposal> {
        let p = self.proposal(reflect::DECIDE, d.id)?;
        if p.state != State::Pending {
            return Err(self.refuse(reflect::DECIDE, "reflect-not-pending", &[]));
        }
        let store = &self.ctx.store;
        if !d.approve {
            db::set_state(store, p.id, State::Rejected, None, None)?;
        } else {
            match self.apply(&p.what).await {
                Ok(Some(back)) => {
                    db::set_state(store, p.id, State::Applied, None, Some(&serde_json::to_value(back)?))?;
                    self.applied(&p.what, now_ms())?;
                }
                Ok(None) => {
                    db::set_state(store, p.id, State::Failed, Some(&self.t("reflect-nothing-changes", &[])), None)?
                }
                Err(e) => db::set_state(store, p.id, State::Failed, Some(&said(&e)), None)?,
            }
        }
        let p = self.proposal(reflect::DECIDE, d.id)?;
        self.changed(&p);
        Ok(p)
    }

    async fn undo(&self, id: i64) -> Result<Proposal> {
        let p = self.proposal(reflect::UNDO, id)?;
        let back = match (p.state, db::undo(&self.ctx.store, id)?) {
            (State::Applied, Some(v)) => serde_json::from_value::<Back>(v)?,
            _ => return Err(self.refuse(reflect::UNDO, "reflect-not-applied", &[])),
        };
        self.take_back(back).await?;
        db::set_state(&self.ctx.store, id, State::Undone, None, None)?;
        let p = self.proposal(reflect::UNDO, id)?;
        self.changed(&p);
        Ok(p)
    }

    fn status(&self) -> Result<Status> {
        Ok(Status {
            last: db::last_cycle(&self.ctx.store)?,
            pending: db::count(&self.ctx.store, State::Pending)?,
            review: self.cfg.review,
        })
    }

    /// The line of evidence a wake-up makes.
    fn line(&self, s: &Sample<'_>) -> String {
        let title = clip(&s.decision.item.title, 80);
        self.t("reflect-ev", &[("title", FluentValue::from(title)), ("outcome", FluentValue::from(self.t(s.how, &[])))])
    }

    /// The arithmetic half: moves the wake threshold of the level in use and the weight
    /// of single senders. Returns how many proposals it made.
    async fn tune(&self, now: i64, samples: &[Sample<'_>]) -> Result<u32> {
        let level: LevelState = self.call(wake::LEVEL, &json!({})).await?;
        let entry: settings::Entry = self.call(settings::GET, &Get { id: WAKE.into() }).await?;
        let since = self.since(now);
        let store = &self.ctx.store;
        // What the user set themselves is not touched, and not asked about either.
        let theirs = |path: &[String]| entry.origin.get(&path.join(".")).map(String::as_str) == Some(LAYER_USER);
        let mut made = 0;

        let path = vec!["levels".to_string(), level.level.clone(), "immediate".to_string()];
        let key = format!("{WAKE}.{}", path.join("."));
        if !theirs(&path) && !db::settled(store, &key, since)? {
            let tuned = db::mark(store, &format!("tuned:{key}"))?.and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            let judged: Vec<&Sample> =
                samples.iter().filter(|s| s.decision.level == level.level && s.decision.ts > tuned).collect();
            let good: Vec<&&Sample> = judged.iter().filter(|s| s.pos > 0.0).collect();
            let bad: Vec<&&Sample> = judged.iter().filter(|s| s.neg > 0.0).collect();
            let current = level.thresholds.immediate;
            let baseline = match db::mark(store, &format!("baseline:{key}"))?.and_then(|v| v.parse::<f64>().ok()) {
                Some(b) => b,
                None => {
                    db::set_mark(store, &format!("baseline:{key}"), &current.to_string())?;
                    current
                }
            };
            let bounds = tune::Bounds { min_samples: self.cfg.min_samples, max_shift: self.cfg.max_shift };
            if let Some(next) = tune::threshold(current, baseline, good.len() as u32, bad.len() as u32, &bounds) {
                let up = next > current;
                // The level by the name the settings page shows; one the user made up
                // themselves goes by its id.
                let known = ["quiet", "standard", "focused", "heightened"].contains(&level.level.as_str());
                let name = if known { self.t(&format!("reflect-level-{}", level.level), &[]) } else { level.level.clone() };
                let moved = [
                    ("level", FluentValue::from(name)),
                    ("from", FluentValue::from(format!("{current:.2}"))),
                    ("to", FluentValue::from(format!("{next:.2}"))),
                ];
                let counts = [
                    ("n", FluentValue::from(judged.len())),
                    ("good", FluentValue::from(good.len())),
                    ("bad", FluentValue::from(bad.len())),
                ];
                let (summary, reason, shown) = if up {
                    (self.t("reflect-sum-threshold-up", &moved), self.t("reflect-why-threshold-up", &counts), &bad)
                } else {
                    (self.t("reflect-sum-threshold-down", &moved), self.t("reflect-why-threshold-down", &counts), &good)
                };
                let evidence = shown.iter().take(5).map(|s| self.line(s)).collect();
                let what = What::Config(vec![Change { id: WAKE.into(), path, value: Some(json!(next)) }]);
                match self.settle(STATISTICS, &key, what, summary, reason, evidence).await {
                    Ok(Some(_)) => made += 1,
                    Ok(None) => {}
                    Err(e) => tracing::info!(error = %e, "reflect: the wake threshold stays as it is"),
                }
            }
        }

        let mut senders: BTreeMap<String, Vec<&Sample>> = BTreeMap::new();
        for s in samples {
            if let Some(address) = s.decision.item.from.as_deref().and_then(tune::sender) {
                senders.entry(address).or_default().push(s);
            }
        }
        for (address, theirs_samples) in senders {
            let (pos, neg) = theirs_samples.iter().fold((0.0, 0.0), |(p, n), s| (p + s.pos, n + s.neg));
            let Some(target) = tune::prior(pos, neg) else { continue };
            let path = vec!["priors".to_string(), address.clone()];
            let key = format!("{WAKE}.{}", path.join("."));
            let current = entry.config.get("priors").and_then(|p| p.get(&address)).and_then(Value::as_f64).unwrap_or(0.0);
            if (target - current).abs() < 0.05 || theirs(&path) || db::settled(store, &key, since)? {
                continue;
            }
            let value = (target.abs() >= 0.005).then(|| json!(target));
            let sender = [("sender", FluentValue::from(address.clone()))];
            let summary = match (&value, target > current) {
                (None, _) => self.t("reflect-sum-prior-reset", &sender),
                (_, true) => self.t("reflect-sum-prior-up", &sender),
                (_, false) => self.t("reflect-sum-prior-down", &sender),
            };
            let reason = self.t(
                "reflect-why-prior",
                &[
                    ("good", FluentValue::from(theirs_samples.iter().filter(|s| s.pos > 0.0).count())),
                    ("bad", FluentValue::from(theirs_samples.iter().filter(|s| s.neg > 0.0).count())),
                ],
            );
            let evidence = theirs_samples.iter().take(5).map(|s| self.line(s)).collect();
            let what = What::Config(vec![Change { id: WAKE.into(), path, value }]);
            match self.settle(STATISTICS, &key, what, summary, reason, evidence).await {
                Ok(Some(_)) => made += 1,
                Ok(None) => {}
                Err(e) => tracing::info!(error = %e, sender = %address, "reflect: this sender's weight stays as it is"),
            }
        }
        Ok(made)
    }

    /// What the reflection run reads: the newest first in every section, and the
    /// sections in the order of what they are worth.
    async fn material(
        &self,
        signals: &[(i64, String, Value)],
        decisions: &[Decision],
        notes: &HashMap<String, Notification>,
        last: i64,
    ) -> String {
        let mut m = Material { out: self.t("reflect-m-intro", &[]), room: self.cfg.material_chars };
        let by_id: HashMap<&str, &Notification> = notes.values().map(|n| (n.id.as_str(), n)).collect();
        let of = |kind: &'static str| signals.iter().rev().filter(move |(_, k, _)| k == kind).map(|(_, _, data)| data);

        let feedback = of("feedback")
            .filter_map(|data| serde_json::from_value::<Feedback>(data.clone()).ok())
            .map(|f| {
                let title = by_id.get(f.id.as_str()).map(|n| clip(&n.content.title, 120)).unwrap_or_default();
                let outcome = self.t(
                    match f.signal {
                        Signal::Up => "reflect-out-up",
                        Signal::Acted => "reflect-out-acted",
                        Signal::Opened => "reflect-out-opened",
                        Signal::Down => "reflect-out-down",
                        Signal::Muted => "reflect-out-muted",
                        Signal::Dismissed => "reflect-out-dismissed",
                    },
                    &[],
                );
                let mut line = format!(
                    "- {}",
                    self.t("reflect-ev", &[("title", FluentValue::from(title)), ("outcome", FluentValue::from(outcome))])
                );
                let note = clip(&f.note, 300);
                if !note.is_empty() {
                    line.push_str(&format!(" — \"{note}\""));
                }
                line
            })
            .collect();
        m.section(self.t("reflect-m-feedback", &[]), feedback);

        let called = self.t("reflect-m-called", &[]);
        let tasks = of("task")
            .map(|d| {
                let steps: Vec<&str> = d["steps"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                format!(
                    "- {} ({}): {called} {}. {}",
                    d["kind"].as_str().unwrap_or_default(),
                    d["session"].as_str().unwrap_or_default(),
                    steps.join(", "),
                    clip(d["text"].as_str().unwrap_or_default(), 200)
                )
            })
            .collect();
        m.section(self.t("reflect-m-tasks", &[]), tasks);

        let quiet = decisions
            .iter()
            .filter(|d| d.ts >= last && d.outcome.as_deref() == Some("quiet"))
            .take(10)
            .map(|d| format!("- {} ({})", clip(&d.item.title, 100), clip(d.item.from.as_deref().unwrap_or_default(), 60)))
            .collect();
        m.section(self.t("reflect-m-quiet", &[]), quiet);

        if self.ctx.has(agent::TRANSCRIPT) {
            let mut sessions: Vec<&str> = Vec::new();
            for d in of("chat") {
                if let Some(s) = d["session"].as_str() {
                    if !sessions.contains(&s) {
                        sessions.push(s);
                    }
                }
            }
            let (user, you) = (self.t("reflect-m-user", &[]), self.t("reflect-m-you", &[]));
            let mut lines = Vec::new();
            for session in sessions.into_iter().take(3) {
                let all: Vec<Message> = match self.call(agent::TRANSCRIPT, &TranscriptQuery { session: session.into() }).await {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                let spoken: Vec<&Message> = all
                    .iter()
                    .filter(|x| matches!(x.role, Role::User | Role::Assistant) && !x.content.trim().is_empty())
                    .collect();
                for x in &spoken[spoken.len().saturating_sub(8)..] {
                    let who = if x.role == Role::User { &user } else { &you };
                    lines.push(format!("{who}: {}", clip(&x.content, 300)));
                }
            }
            m.section(self.t("reflect-m-chat", &[]), lines);
        }
        m.out
    }

    /// One pass: the arithmetic, then, if enough was collected, the reflection run.
    async fn cycle(&self, force: bool) -> Result<Cycle> {
        let Ok(_busy) = self.busy.try_lock() else {
            return Err(Error::Refused(self.t("reflect-busy", &[])));
        };
        let now = now_ms();
        let since = self.since(now);
        let store = &self.ctx.store;
        let (mut decisions, mut notes): (Vec<Decision>, HashMap<String, Notification>) = Default::default();
        if self.ctx.has(wake::LOG) && self.ctx.has(notify::LIST) {
            decisions = self.call(wake::LOG, &wake::LogQuery { since: Some(since), action: None, limit: Some(1000) }).await?;
            let list: Vec<Notification> =
                self.call(notify::LIST, &notify::ListQuery { since: Some(since), limit: Some(500) }).await?;
            notes = list.into_iter().map(|n| (n.run.clone(), n)).collect();
        }
        let mut cycle = Cycle { ts: now, ..Default::default() };

        if self.cfg.tune && [settings::GET, settings::EVOLVE, wake::LEVEL, wake::LOG].iter().all(|c| self.ctx.has(c)) {
            // Only what the threshold itself let through says something about it: a
            // rule or a watch woke the model for other reasons.
            let samples: Vec<Sample> = decisions
                .iter()
                .filter(|d| d.action == Action::Immediate && d.reason == wake::reason::NOW)
                .filter_map(|d| {
                    let signal = d.run.as_ref().and_then(|r| notes.get(r)).and_then(|n| n.signal);
                    let (pos, neg) = tune::outcome(d, signal)?;
                    Some(Sample { decision: d, pos, neg, how: how(d, signal) })
                })
                .collect();
            match self.tune(now, &samples).await {
                Ok(n) => cycle.proposals += n,
                Err(e) => tracing::warn!(error = %e, "reflect: tuning failed"),
            }
        }

        let signals = db::signals(store)?;
        cycle.signals = signals.len() as u32;
        let counted = signals.iter().filter(|(_, kind, _)| kind != "chat").count() as u32;
        let last = db::last_cycle(store)?.map(|c| c.ts).unwrap_or(since);
        cycle.skipped = if signals.is_empty() || (!force && counted < self.cfg.min_signals) {
            Some("nothing")
        } else if self.cfg.run_tokens == 0 {
            Some("budget")
        } else if !self.ctx.has(agent::RUN) {
            Some("no-model")
        } else {
            None
        }
        .map(String::from);

        let mut gone_through = 0;
        if cycle.skipped.is_none() {
            let req = RunRequest {
                kind: RunKind::Reflect,
                input: self.material(&signals, &decisions, &notes, last).await,
                budget: Some(self.cfg.run_tokens),
                ..Default::default()
            };
            match self.call::<_, RunResult>(agent::RUN, &req).await {
                Ok(res) => {
                    cycle.proposals += db::made_by(store, &caller_id(RunKind::Reflect, &res.run))?;
                    cycle.tokens = res.usage.total();
                    cycle.run = Some(res.run);
                    if res.end == RunEnd::Error {
                        // The model could not be reached: keep what was collected.
                        cycle.skipped = Some("failed".into());
                    } else {
                        gone_through = signals.last().map(|s| s.0).unwrap_or(0);
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "reflect: the reflection run failed");
                    cycle.skipped = Some("failed".into());
                }
            }
        }
        db::drop_signals(store, gone_through, since)?;
        db::add_cycle(store, &cycle)?;
        Ok(cycle)
    }

    /// Keeps what a later reflection run should see.
    fn collect(&self, topic: &str, payload: &Value) -> Result<()> {
        let store = &self.ctx.store;
        if topic == notify::TOPIC_FEEDBACK {
            let f: Feedback = serde_json::from_value(payload.clone())?;
            // Approval is counted by the arithmetic; an objection or anything the user
            // wrote is worth reading.
            if matches!(f.signal, Signal::Down | Signal::Muted) || !f.note.trim().is_empty() {
                db::add_signal(store, now_ms(), "feedback", payload)?;
            }
            return Ok(());
        }
        let res: RunResult = serde_json::from_value(payload.clone())?;
        if res.kind == RunKind::Reflect {
            return Ok(());
        }
        if res.kind == RunKind::Chat {
            db::add_signal(store, now_ms(), "chat", &json!({ "session": res.session }))?;
        }
        let steps: Vec<&str> = res.steps.iter().filter(|s| s.ok).map(|s| s.name.as_str()).collect();
        if res.end == RunEnd::Done && steps.len() >= self.cfg.task_steps.max(1) {
            let task = json!({ "kind": res.kind.as_str(), "session": res.session, "steps": steps, "text": clip(&res.text, 300) });
            db::add_signal(store, now_ms(), "task", &task)?;
        }
        Ok(())
    }

    /// Whether the time for the next pass has come.
    fn due(&self, now: i64) -> Result<bool> {
        if self.cfg.every_hours == 0 {
            return Ok(false);
        }
        let store = &self.ctx.store;
        let from = match db::last_cycle(store)? {
            Some(c) => c.ts,
            // The first pass comes one period after the first start, not at once.
            None => match db::mark(store, "first")?.and_then(|v| v.parse::<i64>().ok()) {
                Some(ts) => ts,
                None => {
                    db::set_mark(store, "first", &now.to_string())?;
                    now
                }
            },
        };
        Ok(now - from >= self.cfg.every_hours as i64 * HOUR_MS)
    }
}

/// A setting, as one name: `wake.levels.standard.immediate`.
fn setting(c: &Change) -> String {
    format!("{}.{}", c.id, c.path.join("."))
}

#[async_trait]
impl Plugin for Reflect {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "reflect".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [reflect::PROPOSE, reflect::LOG, reflect::DECIDE, reflect::UNDO, reflect::RUN, reflect::STATUS]
                .map(String::from)
                .to_vec(),
            emits: vec![reflect::TOPIC_CHANGED.into()],
            requires: [
                agent::RUN,
                agent::TRANSCRIPT,
                settings::GET,
                settings::EVOLVE,
                wake::LOG,
                wake::LEVEL,
                notify::LIST,
                memory::STATE,
                memory::REMEMBER,
                skills::WRITE,
                skills::REVERT,
            ]
            .map(String::from)
            .to_vec(),
            egress: Egress::None,
            config_schema: serde_json::to_value(schemars::schema_for!(ReflectConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: ReflectConfig = ctx.config_as()?;
        ctx.i18n.load(
            "reflect",
            &[
                ("en", include_str!("../../../locales/en/reflect.ftl")), ("en", include_str!("../../../locales/en/prompts/reflect.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/reflect.ftl")), ("zh-CN", include_str!("../../../locales/zh-CN/prompts/reflect.ftl")),
                ("ja", include_str!("../../../locales/ja/reflect.ftl")), ("ja", include_str!("../../../locales/ja/prompts/reflect.ftl")),
            ],
        )?;
        db::migrate(&ctx.store)?;
        let inner = Inner { ctx: ctx.clone(), cfg, busy: Default::default() };

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            reflect::PROPOSE,
            "Change how you work for this user, from what this reflection shows. Give exactly one of: memory (a lasting \
             fact or preference, or a lesson, as for memory_remember) or skill (a procedure to keep, patch or remove, as \
             for skills_write). reason: why, in a sentence or two the user will read. evidence: the pieces of the material \
             this rests on, quoted. The user sees every proposal and can take each one back.",
            move |p: Propose, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.propose(p, &cx.caller).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(reflect::LOG, "What was proposed, newest first.", move |q: LogQuery, _cx| {
            let i = i.clone();
            async move { Ok(serde_json::to_value(db::log(&i.ctx.store, q.state, q.limit.unwrap_or(50).min(200))?)?) }
        }))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            reflect::DECIDE,
            "The user's answer to a proposal that waits for it.",
            move |d: Decide, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.decide(d).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(reflect::UNDO, "Take an applied proposal back.", move |u: Undo, _cx| {
            let i = i.clone();
            async move { Ok(serde_json::to_value(i.undo(u.id).await?)?) }
        }))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            reflect::RUN,
            "Go through what was collected now instead of at the next pass.",
            move |r: Run, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.cycle(r.force).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            reflect::STATUS,
            "The last pass and how many proposals wait for the user.",
            move |_: NoArgs, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.status()?)?) }
            },
        ))?;

        let mut tasks = Vec::new();
        for topic in [notify::TOPIC_FEEDBACK, agent::TOPIC_FINISHED] {
            let i = inner.clone();
            let mut sub = ctx.subscribe(topic);
            tasks.push(tokio::spawn(async move {
                while let Some(ev) = sub.recv().await {
                    if let Err(e) = i.collect(&ev.topic, &ev.payload) {
                        tracing::warn!(topic = %ev.topic, error = %e, "reflect: could not keep a signal");
                    }
                }
            }));
        }
        let i = inner;
        tasks.push(tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(600));
            every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                every.tick().await;
                match i.due(now_ms()) {
                    Ok(true) => {
                        if let Err(e) = i.cycle(false).await {
                            tracing::warn!(error = %e, "reflect: the pass failed");
                        }
                    }
                    Ok(false) => {}
                    Err(e) => tracing::warn!(error = %e, "reflect: could not tell whether a pass is due"),
                }
            }
        }));
        *self.tasks.lock().unwrap() = tasks;
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        for t in self.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        Ok(())
    }
}
