//! Proactive wake-up.
//!
//! ```text
//! item → rules (free) → judge on the wake conditions → thresholds of the attention level
//!      → wake the main model now / keep for the next batch run / store only
//! ```
//!
//! The judge only decides whether the main model is woken and reports how sure it is;
//! that confidence travels with the run. What the user finally sees is written by the
//! model during the run (`notify.send`). This plugin has no way to notify anyone.
//!
//! The model keeps its own wake conditions: `wake.watch` registers one in plain language
//! and it becomes one more question the judge answers for every item.

mod config;
mod db;

pub use config::{Rules, WakeConfig};

use axon_contracts::agent::{self, RunKind, RunRequest, RunResult, Verdict};
use axon_contracts::judge::{self, JudgeRequest, JudgeResponse, Question};
use axon_contracts::wake::{
    self, reason, Action, Decision, LevelState, LogQuery, SetLevel, Thresholds, Watch, WatchArgs,
};
use axon_contracts::{models, notify, Item};
use axon_kernel::capability::FnCapability;
use axon_kernel::envelope::now_ms;
use axon_kernel::{async_trait, json, Ctx, Egress, Error, Manifest, Plugin, Result, Value};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Default)]
pub struct Wake {
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

#[derive(Deserialize, JsonSchema)]
struct IdArg {
    /// The watch's id.
    id: String,
}

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

#[async_trait]
impl Plugin for Wake {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "wake".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [
                wake::WATCH,
                wake::UNWATCH,
                wake::WATCHES,
                wake::LEVEL,
                wake::SET_LEVEL,
                wake::LOG,
                wake::FLUSH,
                wake::CONSIDER,
            ]
            .map(String::from)
            .to_vec(),
            emits: vec![wake::TOPIC_DECIDED.into()],
            requires: vec![judge::DECIDE.into(), agent::RUN.into(), models::SPEND.into()],
            egress: Egress::None,
            config_schema: serde_json::to_value(schemars::schema_for!(WakeConfig))
                .unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: WakeConfig = ctx.config_as()?;
        db::migrate(&ctx.store)?;
        let inner = Arc::new(Inner {
            ctx: ctx.clone(),
            cfg,
            serial: tokio::sync::Mutex::new(()),
        });

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            wake::CONSIDER,
            "Consider an item that arrived: decide whether the main model is woken for it.",
            move |item: Item, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.consider(item).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            wake::WATCH,
            "Ask to be woken when something matching a condition arrives. Use it when the \
             user asks you to keep an eye out for something, or when you expect a follow-up \
             that should be handled as soon as it comes.",
            move |args: WatchArgs, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.watch(args, &cx.caller)?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            wake::UNWATCH,
            "Remove a watch that is no longer needed.",
            move |args: IdArg, _cx| {
                let i = i.clone();
                async move { Ok(json!({ "removed": db::remove_watch(&i.ctx.store, &args.id)? })) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            wake::WATCHES,
            "List the conditions currently being watched for.",
            move |_: NoArgs, _cx| {
                let i = i.clone();
                async move {
                    Ok(serde_json::to_value(db::watches(&i.ctx.store, now_ms())?)?)
                }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            wake::LEVEL,
            "The attention level in force, its thresholds and today's spend.",
            move |_: NoArgs, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.level_state().await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            wake::SET_LEVEL,
            "Change how readily you are woken for incoming items: quiet, standard, focused or \
             heightened. Raise it when the user expects something important; lower it when \
             they ask not to be disturbed.",
            move |args: SetLevel, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.set_level(args).await?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            wake::LOG,
            "What was decided for the items that arrived, and why.",
            move |q: LogQuery, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(db::log(&i.ctx.store, &q)?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            wake::FLUSH,
            "Run the pending batch now instead of waiting for the next batch time.",
            move |_: NoArgs, _cx| {
                let i = i.clone();
                async move { i.flush().await }
            },
        ))?;

        let mut tasks = Vec::new();
        for pattern in inner.cfg.sources.clone() {
            let i = inner.clone();
            let mut sub = ctx.subscribe(&pattern);
            tasks.push(tokio::spawn(async move {
                while let Some(ev) = sub.recv().await {
                    match serde_json::from_value::<Item>(ev.payload.clone()) {
                        Ok(item) => {
                            if let Err(e) = i.consider(item).await {
                                tracing::warn!(topic = %ev.topic, error = %e, "wake: could not consider item");
                            }
                        }
                        Err(e) => {
                            tracing::warn!(topic = %ev.topic, error = %e, "wake: payload is not an item")
                        }
                    }
                }
            }));
        }
        let i = inner.clone();
        tasks.push(tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(60));
            every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            every.tick().await;
            loop {
                every.tick().await;
                if let Err(e) = i.tick().await {
                    tracing::warn!(error = %e, "wake: batch tick failed");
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

struct Inner {
    ctx: Ctx,
    cfg: WakeConfig,
    /// One item is decided at a time, so the same item arriving twice is seen once.
    serial: tokio::sync::Mutex<()>,
}

impl Inner {
    fn level_now(&self) -> Result<(String, Option<i64>, Thresholds)> {
        let now = now_ms();
        let (level, until) = match db::level_override(&self.ctx.store)? {
            Some((_, Some(until))) if until <= now => {
                db::clear_level_override(&self.ctx.store)?;
                (self.cfg.level.clone(), None)
            }
            Some((level, until)) => (level, until),
            None => (self.cfg.level.clone(), None),
        };
        let th = self.cfg.thresholds(&level);
        Ok((level, until, th))
    }

    /// Tokens every model call used in the last day (the models plugin's ledger: chat,
    /// tasks, reflection, wake); only wake's own runs when that ledger is not there.
    async fn spent(&self, now: i64) -> Result<u64> {
        if self.ctx.has(models::SPEND) {
            match self.ctx.invoke(models::SPEND, serde_json::json!({ "since": now - DAY_MS })).await {
                Ok(v) => match serde_json::from_value::<models::SpendReport>(v) {
                    Ok(report) => return Ok(report.usage.total()),
                    Err(e) => tracing::warn!(error = %e, "wake: models.spend"),
                },
                Err(e) => tracing::warn!(error = %e, "wake: models.spend"),
            }
        }
        db::spent_since(&self.ctx.store, now - DAY_MS)
    }

    async fn level_state(&self) -> Result<LevelState> {
        let (level, until, thresholds) = self.level_now()?;
        Ok(LevelState {
            level,
            until,
            thresholds,
            spent_today: self.spent(now_ms()).await?,
            pending: db::pending_count(&self.ctx.store)?,
        })
    }

    async fn set_level(&self, args: SetLevel) -> Result<LevelState> {
        if !self.cfg.knows_level(&args.level) {
            return Err(Error::InvalidArgs {
                capability: wake::SET_LEVEL.into(),
                message: format!(
                    "unknown level {}; the levels are {}",
                    args.level,
                    self.cfg.level_names().join(", ")
                ),
            });
        }
        db::set_level_override(&self.ctx.store, &args.level, args.until)?;
        self.level_state().await
    }

    fn watch(&self, args: WatchArgs, caller: &str) -> Result<Watch> {
        let condition = args.condition.trim();
        if condition.is_empty() {
            return Err(Error::InvalidArgs {
                capability: wake::WATCH.into(),
                message: "the condition is empty".into(),
            });
        }
        let now = now_ms();
        if db::watches(&self.ctx.store, now)?.len() >= self.cfg.max_watches {
            return Err(Error::Refused(format!(
                "there are already {} watches; remove one first (wake.watches lists them)",
                self.cfg.max_watches
            )));
        }
        let by = match agent::caller_kind(caller) {
            Some(_) => caller.to_string(),
            None => "user".to_string(),
        };
        let watch = Watch {
            id: format!("w{:x}", now),
            condition: condition.to_string(),
            created: now,
            expires: args
                .expires
                .filter(|t| *t > now)
                .unwrap_or(now + self.cfg.watch_days as i64 * DAY_MS),
            note: args.note,
            by,
            hits: 0,
        };
        db::add_watch(&self.ctx.store, &watch)?;
        Ok(watch)
    }

    /// Decides what happens to one item. Never notifies; at most it starts a run.
    async fn consider(self: &Arc<Self>, item: Item) -> Result<Decision> {
        let _serial = self.serial.lock().await;
        let key = db::key(&item);
        if let Some(seen) = db::decision(&self.ctx.store, &key)? {
            return Ok(seen);
        }
        let now = now_ms();
        let (level, _, th) = self.level_now()?;
        let watches = db::watches(&self.ctx.store, now)?;
        let from = item.from.as_deref().unwrap_or("").to_lowercase();

        let mut answers = BTreeMap::new();
        let (mut action, mut why) = if matches_any(&self.cfg.rules.blocked, &from) {
            (Action::Store, reason::RULE_BLOCKED)
        } else if matches_any(&self.cfg.rules.vip, &from) {
            (Action::Immediate, reason::RULE_VIP)
        } else if item.hints.bulk && !self.cfg.rules.judge_bulk && watches.is_empty() {
            (Action::Store, reason::RULE_BULK)
        } else {
            match self.ask_judge(&item, &watches).await {
                Ok(resp) => {
                    answers = resp.answers;
                    self.apply_thresholds(&answers, &watches, &from, &th)
                }
                // The judge being down must not lose the item: the model sees it in the
                // next batch run.
                Err(e) => {
                    tracing::warn!(error = %e, "wake: judge failed");
                    (Action::Batch, reason::JUDGE_FAILED)
                }
            }
        };
        if action == Action::Immediate
            && self.spent(now).await? >= th.daily_tokens
        {
            action = Action::Batch;
            why = reason::BUDGET;
        }

        let decision = Decision {
            item,
            ts: now,
            level,
            action,
            reason: why.to_string(),
            answers,
            run: None,
            outcome: None,
            tokens: 0,
        };
        db::save(&self.ctx.store, &key, &decision, action == Action::Batch)?;
        for w in &watches {
            if decision
                .answers
                .get(&watch_question(&w.id))
                .is_some_and(|a| a.p(wake::MATCH) >= th.watch)
            {
                db::hit_watch(&self.ctx.store, &w.id)?;
            }
        }
        self.ctx
            .emit(wake::TOPIC_DECIDED, serde_json::to_value(&decision)?)?;

        if action == Action::Immediate {
            let this = self.clone();
            let d = decision.clone();
            tokio::spawn(async move {
                if let Err(e) = this.run(RunKind::Wake, vec![(key, d)]).await {
                    tracing::warn!(error = %e, "wake: run failed");
                }
            });
        }
        Ok(decision)
    }

    async fn ask_judge(&self, item: &Item, watches: &[Watch]) -> Result<JudgeResponse> {
        let mut questions = BTreeMap::new();
        questions.insert(
            wake::Q_WAKE.to_string(),
            Question::new(
                self.cfg.question.clone(),
                &[wake::NOW, wake::LATER, wake::IGNORE],
            ),
        );
        for w in watches {
            questions.insert(
                watch_question(&w.id),
                Question::new(
                    format!(
                        "The user asked to be told when this happens: {}. Does this item match?",
                        w.condition
                    ),
                    &[wake::MATCH, wake::NO_MATCH],
                ),
            );
        }
        let req = JudgeRequest {
            state: self.judge_state(item),
            questions,
        };
        let out = self
            .ctx
            .invoke(judge::DECIDE, serde_json::to_value(req)?)
            .await?;
        Ok(serde_json::from_value(out)?)
    }

    /// The item as the judge reads it. Short on purpose: the judge is asked often.
    fn judge_state(&self, item: &Item) -> String {
        let mut hints = Vec::new();
        if item.hints.bulk {
            hints.push("sent to a mailing list");
        }
        if item.hints.automated {
            hints.push("sent by a machine");
        }
        if item.hints.known_sender {
            hints.push("the user has written to this sender");
        }
        if item.hints.in_thread {
            hints.push("continues a thread the user took part in");
        }
        let mut s = format!("Kind: {}\n", item.kind);
        if let Some(from) = &item.from {
            s.push_str(&format!("From: {from}\n"));
        }
        s.push_str(&format!("Title: {}\n", item.title));
        if !hints.is_empty() {
            s.push_str(&format!("Facts: {}\n", hints.join("; ")));
        }
        if !self.cfg.focus.trim().is_empty() {
            s.push_str(&format!("The user currently cares about: {}\n", self.cfg.focus.trim()));
        }
        s.push_str("---\n");
        s.extend(item.text.chars().take(self.cfg.state_chars));
        s
    }

    fn apply_thresholds(
        &self,
        answers: &BTreeMap<String, judge::Answer>,
        watches: &[Watch],
        from: &str,
        th: &Thresholds,
    ) -> (Action, &'static str) {
        let watched = watches.iter().any(|w| {
            answers
                .get(&watch_question(&w.id))
                .is_some_and(|a| a.p(wake::MATCH) >= th.watch)
        });
        if watched {
            return (Action::Immediate, reason::WATCH);
        }
        let Some(a) = answers.get(wake::Q_WAKE) else {
            return (Action::Batch, reason::JUDGE_FAILED);
        };
        let p_now = (a.p(wake::NOW) + self.cfg.prior(from)).clamp(0.0, 1.0);
        let p_later = a.p(wake::LATER);
        if p_now >= th.immediate {
            (Action::Immediate, reason::NOW)
        } else if (p_now + p_later).min(1.0) >= th.batch {
            (Action::Batch, reason::LATER)
        } else {
            (Action::Store, reason::BELOW)
        }
    }

    /// Wakes the main model for these items and records how it ended.
    async fn run(&self, kind: RunKind, entries: Vec<(String, Decision)>) -> Result<Option<String>> {
        if entries.is_empty() {
            return Ok(None);
        }
        let (level, _, _) = self.level_now()?;
        let watches: BTreeMap<String, String> = db::all_watch_conditions(&self.ctx.store)?;
        let mut verdicts = Vec::new();
        for (_, d) in &entries {
            for (name, a) in &d.answers {
                let instructions = match name.strip_prefix("watch:") {
                    Some(id) => match watches.get(id) {
                        Some(c) => c.clone(),
                        None => continue,
                    },
                    None => self.cfg.question.clone(),
                };
                verdicts.push(Verdict {
                    item: d.item.id.clone(),
                    question: name.clone(),
                    instructions,
                    choice: a.choice.clone(),
                    confidence: a.confidence(),
                });
            }
        }
        let req = RunRequest {
            kind,
            items: entries.iter().map(|(_, d)| d.item.clone()).collect(),
            verdicts,
            level: Some(level),
            budget: Some(self.cfg.run_tokens),
            ..Default::default()
        };
        let keys: Vec<&str> = entries.iter().map(|(k, _)| k.as_str()).collect();
        let now = now_ms();
        let (run, outcome, tokens) = match self
            .ctx
            .invoke(agent::RUN, serde_json::to_value(req)?)
            .await
            .and_then(|v| Ok(serde_json::from_value::<RunResult>(v)?))
        {
            Ok(res) if res.error.is_none() => {
                let outcome = if res.called(notify::SEND) {
                    "notified"
                } else {
                    "quiet"
                };
                (Some(res.run), outcome, res.usage.total())
            }
            Ok(res) => (Some(res.run), "failed", res.usage.total()),
            Err(e) => {
                tracing::warn!(error = %e, "wake: the run could not start");
                (None, "failed", 0)
            }
        };
        db::record_run(
            &self.ctx.store,
            run.as_deref(),
            now,
            kind.as_str(),
            &keys,
            outcome,
            tokens,
            self.cfg.max_attempts,
        )?;
        for key in keys {
            if let Some(d) = db::decision(&self.ctx.store, key)? {
                self.ctx
                    .emit(wake::TOPIC_DECIDED, serde_json::to_value(&d)?)?;
            }
        }
        Ok(run)
    }

    async fn flush(&self) -> Result<Value> {
        let _serial = self.serial.lock().await;
        let entries = db::pending(&self.ctx.store, self.cfg.batch_items)?;
        let n = entries.len();
        db::set_last_batch(&self.ctx.store, now_ms())?;
        let run = self.run(RunKind::Batch, entries).await?;
        Ok(json!({ "items": n, "run": run }))
    }

    async fn tick(&self) -> Result<()> {
        let (_, _, th) = self.level_now()?;
        let now = now_ms();
        let due = match db::last_batch(&self.ctx.store)? {
            Some(last) => now - last >= th.batch_minutes as i64 * 60_000,
            None => {
                // First run ever: start the clock, don't fire at once.
                db::set_last_batch(&self.ctx.store, now)?;
                false
            }
        };
        if due && db::pending_count(&self.ctx.store)? > 0 {
            self.flush().await?;
        }
        Ok(())
    }
}

fn watch_question(id: &str) -> String {
    format!("watch:{id}")
}

/// A pattern matches when it is part of the sender, ignoring case (`@example.com`,
/// `boss@example.com`, a display name).
fn matches_any(patterns: &[String], from_lower: &str) -> bool {
    !from_lower.is_empty()
        && patterns
            .iter()
            .map(|p| p.trim().to_lowercase())
            .any(|p| !p.is_empty() && from_lower.contains(&p))
}
