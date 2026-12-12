//! Scheduled tasks. When a task is due, the main model runs with the task's prompt
//! (a `schedule` run: it has its tools and reports with a notification), or, for a
//! task the user set up that way, one capability is called directly.
//!
//! A user's "every weekday at 8, summarise my inbox" and the model's own "look at this
//! again on Friday" are the same thing and live in the same list.
//!
//! The scheduler only knows the clock. Being awake at the right moment is the shell's
//! job (Android: an exact alarm for the next due time; Windows: the tray process). When
//! the device was off or asleep, a task fires once when the scheduler next looks, marked
//! late, and the run is told so.

mod time;

use axon_contracts::agent::{self, caller_kind, RunEnd, RunKind, RunRequest, RunResult};
use axon_contracts::schedule::{self, Check, Checked, Failed, Fired, Next, Task, When};
use axon_kernel::capability::FnCapability;
use axon_kernel::envelope::{new_id, now_ms};
use axon_kernel::{async_trait, json, Ctx, Egress, Error, FluentValue, Manifest, Plugin, Result, Value};
use rusqlite::{params, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use time::Zone;
use tokio::sync::{watch, Notify};
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SchedulerConfig {
    /// Time zone of task times, as an IANA name such as `Asia/Tokyo`. Empty: the
    /// device's zone.
    #[schemars(extend("x-level" = "basic"))]
    pub timezone: String,
    /// Shortest interval of a repeating task, in minutes. Every firing is a model run.
    #[schemars(extend("x-level" = "advanced", "x-evolvable" = false))]
    pub min_interval_minutes: u32,
    /// Most tasks kept at a time.
    #[schemars(extend("x-level" = "advanced", "x-evolvable" = false))]
    pub max_tasks: u32,
    /// A task that fires this many minutes after it was due counts as late.
    #[schemars(extend("x-level" = "internal"))]
    pub late_after_minutes: u32,
    /// Longest the scheduler sleeps before it looks at the clock again, in seconds.
    /// Covers device sleep and clock changes.
    #[schemars(extend("x-level" = "internal"))]
    pub poll_seconds: f64,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        SchedulerConfig {
            timezone: String::new(),
            min_interval_minutes: 15,
            max_tasks: 100,
            late_after_minutes: 5,
            poll_seconds: 30.0,
        }
    }
}

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

pub struct Scheduler {
    clock: Clock,
    tasks: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl Default for Scheduler {
    fn default() -> Self {
        Scheduler::with_clock(now_ms)
    }
}

impl Scheduler {
    /// With another clock (milliseconds since the Unix epoch) than the system's.
    pub fn with_clock(clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        Scheduler { clock: Arc::new(clock), tasks: Default::default() }
    }
}

const MINUTE: i64 = 60_000;

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

#[derive(Deserialize, JsonSchema)]
struct RemoveArgs {
    id: String,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::InvalidArgs { capability: schedule::ADD.into(), message: message.into() }
}

/// Counts a fired task as finished when it is dropped.
struct Done(watch::Sender<usize>);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n = n.saturating_sub(1));
    }
}

struct Inner {
    ctx: Ctx,
    cfg: SchedulerConfig,
    zone: Zone,
    clock: Clock,
    changed: Notify,
    running: Arc<Mutex<Vec<JoinHandle<()>>>>,
    /// Fired tasks still running.
    active: watch::Sender<usize>,
    /// The soonest due time last told; none before the first look.
    told: Mutex<Option<Option<i64>>>,
}

impl Inner {
    fn stored(&self, id: &str) -> Result<Option<Task>> {
        self.ctx.store.with(|db| {
            let row: Option<(String, Option<i64>, Option<i64>)> = db
                .query_row("SELECT task, next, last FROM schedule_tasks WHERE id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?;
            row.map(|(text, next, last)| Ok(Task { next, last, ..serde_json::from_str(&text)? })).transpose()
        })
    }

    /// Soonest first; tasks that will not fire again (paused) last.
    fn list(&self) -> Result<Vec<Task>> {
        self.ctx.store.with(|db| {
            let mut stmt = db.prepare(
                "SELECT task, next, last FROM schedule_tasks ORDER BY paused, next IS NULL, next, id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (text, next, last) = row?;
                out.push(Task { next, last, ..serde_json::from_str(&text)? });
            }
            Ok(out)
        })
    }

    fn save(&self, t: &Task) -> Result<()> {
        let stored = Task { next: None, last: None, ..t.clone() };
        let text = serde_json::to_string(&stored)?;
        self.ctx.store.with(|db| {
            db.execute(
                "INSERT INTO schedule_tasks (id, task, next, last, paused) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET task = excluded.task, next = excluded.next, paused = excluded.paused",
                params![t.id, text, t.next, t.last, t.paused as i64],
            )?;
            Ok(())
        })
    }

    /// Keeps how a run went on its task. A one-shot task is gone by then: when it failed
    /// it comes back paused, for the user to see and run again.
    fn outcome(&self, task: Task, failed: Option<Failed>) -> Result<()> {
        let id = task.id.clone().unwrap_or_default();
        let kept = match self.stored(&id)? {
            Some(now) => Task { failed, ..now },
            None if failed.is_some() => Task { next: None, paused: true, failed, ..task },
            None => return Ok(()),
        };
        self.save(&kept)?;
        self.changed.notify_one();
        self.ctx.emit(schedule::TOPIC_CHANGED, serde_json::to_value(&kept)?)?;
        Ok(())
    }

    fn remove(&self, id: &str) -> Result<bool> {
        self.ctx.store.with(|db| Ok(db.execute("DELETE FROM schedule_tasks WHERE id = ?1", [id])? > 0))
    }

    /// When a repeating task fires next after `now`. A one-shot task has no next time.
    fn next_after(&self, when: &When, now: i64) -> Option<i64> {
        match when {
            When::At(_) | When::In(_) => None,
            When::Every(m) => Some(now + *m as i64 * MINUTE),
            When::Cron(expr) => time::cron(expr).ok().and_then(|c| self.zone.next_cron(&c, now)),
        }
    }

    fn add(&self, mut t: Task, caller: &str) -> Result<Task> {
        let now = (self.clock)();
        let by_model = caller_kind(caller).is_some();
        t.title = t.title.trim().to_string();
        if t.title.is_empty() {
            return Err(invalid("a title is required"));
        }
        match &t.call {
            // A direct call runs with nobody looking at it, and under the scheduler's
            // name rather than a run's: only the user sets those up.
            Some(_) if by_model => {
                return Err(Error::Refused(
                    "schedule.add: a task you add runs as a prompt. Describe in `prompt` what to do when it fires."
                        .into(),
                ))
            }
            Some(c) if c.capability.trim().is_empty() => return Err(invalid("call.capability is empty")),
            None if t.prompt.trim().is_empty() => {
                return Err(invalid("`prompt` is required: what should be done when the task fires?"))
            }
            _ => {}
        }

        let floor = self.cfg.min_interval_minutes.max(1);
        let too_often = || invalid(format!("a repeating task may fire at most every {floor} minutes"));
        let (when, next) = match &t.when {
            When::In(m) => {
                let next = now + *m as i64 * MINUTE;
                (When::At(self.zone.show(next)), next)
            }
            When::At(text) => {
                let next = self.zone.parse_at(text).ok_or_else(|| {
                    invalid(format!("{text:?} is not a time; write it like 2026-11-18T09:00, in the user's time zone"))
                })?;
                if next < now - MINUTE {
                    return Err(invalid(format!("{text} has passed; it is now {}", self.zone.show(now))));
                }
                (When::At(self.zone.show(next)), next)
            }
            When::Every(m) => {
                if *m < floor {
                    return Err(too_often());
                }
                (When::Every(*m), now + *m as i64 * MINUTE)
            }
            When::Cron(expr) => {
                let expr = expr.split_whitespace().collect::<Vec<_>>().join(" ");
                let cron = time::cron(&expr).map_err(|e| {
                    invalid(format!(
                        "{expr:?} is not a cron expression ({e}); five fields: minute hour day month weekday, e.g. `0 8 * * 1-5`"
                    ))
                })?;
                let never = || invalid(format!("{expr:?} never fires"));
                let first = self.zone.next_cron(&cron, now).ok_or_else(never)?;
                let second = self.zone.next_cron(&cron, first).ok_or_else(never)?;
                if second - first < floor as i64 * MINUTE {
                    return Err(too_often());
                }
                (When::Cron(expr), first)
            }
        };
        t.when = when;
        t.next = Some(next);
        t.failed = None;
        t.by = if by_model { caller.to_string() } else { "user".into() };

        let existing = match &t.id {
            Some(id) => self.stored(id)?,
            None => None,
        };
        t.last = existing.as_ref().and_then(|e| e.last);
        if existing.is_none() {
            let count: u32 = self.ctx.store.with(|db| Ok(db.query_row("SELECT count(*) FROM schedule_tasks", [], |r| r.get(0))?))?;
            if count >= self.cfg.max_tasks {
                return Err(Error::Refused(format!(
                    "schedule.add: there are already {count} tasks; remove one first (schedule.list shows them)"
                )));
            }
        }
        if t.id.as_deref().map_or(true, |id| id.trim().is_empty()) {
            t.id = Some(new_id());
        }
        self.save(&t)?;
        self.changed.notify_one();
        Ok(t)
    }

    /// Fires everything that is due and returns how long to sleep.
    fn tick(self: &Arc<Self>) -> Result<Duration> {
        self.look().map(|(wait, _)| wait)
    }

    /// `tick`, and how many tasks it fired.
    fn look(self: &Arc<Self>) -> Result<(Duration, usize)> {
        let now = (self.clock)();
        let due: Vec<String> = self.ctx.store.with(|db| {
            let mut stmt = db.prepare("SELECT id FROM schedule_tasks WHERE paused = 0 AND next <= ?1 ORDER BY next, id")?;
            let rows = stmt.query_map([now], |r| r.get(0))?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        })?;
        let mut fired = 0;
        for id in due {
            if let Some(task) = self.stored(&id)? {
                self.fire(task, now)?;
                fired += 1;
            }
        }
        let soonest: Option<i64> = self.ctx.store.with(|db| {
            Ok(db.query_row("SELECT min(next) FROM schedule_tasks WHERE paused = 0", [], |r| r.get(0))?)
        })?;
        let changed = self.told.lock().unwrap().replace(soonest) != Some(soonest);
        if changed {
            self.ctx.emit(schedule::TOPIC_NEXT, serde_json::to_value(Next { at: soonest })?)?;
        }
        let poll = (self.cfg.poll_seconds.max(0.01) * 1000.0) as i64;
        let wait = soonest.map_or(poll, |t| t - (self.clock)()).clamp(5, poll);
        Ok((Duration::from_millis(wait as u64), fired))
    }

    /// Looks now; with a wait, answers once nothing fired is running any more.
    async fn check(self: &Arc<Self>, args: Check) -> Result<Checked> {
        let (_, fired) = self.look()?;
        let mut active = self.active.subscribe();
        let idle = tokio::time::timeout(Duration::from_secs(args.wait_seconds), active.wait_for(|n| *n == 0)).await;
        Ok(Checked { fired, idle: matches!(idle, Ok(Ok(_))) })
    }

    fn fire(self: &Arc<Self>, task: Task, now: i64) -> Result<()> {
        let id = task.id.clone().unwrap_or_default();
        let due = task.next.unwrap_or(now);
        // The list is settled before anything runs: whatever the run does, and even if
        // the process dies in the middle, the task does not fire a second time. A task
        // missed several times while the device was off fires once.
        match self.next_after(&task.when, now) {
            Some(next) => self.ctx.store.with(|db| {
                db.execute("UPDATE schedule_tasks SET next = ?2, last = ?3 WHERE id = ?1", params![id, next, now])?;
                Ok(())
            })?,
            None => {
                self.remove(&id)?;
            }
        }
        let fired = Fired {
            id: id.clone(),
            title: task.title.clone(),
            due,
            late: now - due > self.cfg.late_after_minutes as i64 * MINUTE,
        };
        self.ctx.emit(schedule::TOPIC_FIRED, serde_json::to_value(&fired)?)?;

        let this = self.clone();
        self.active.send_modify(|n| *n += 1);
        let handle = tokio::spawn(async move {
            // Counted down also when the task is aborted.
            let _done = Done(this.active.clone());
            let outcome = match &task.call {
                Some(call) => this
                    .ctx
                    .invoke_as(&call.capability, call.arguments.clone(), &format!("task:{id}"), None)
                    .await
                    .map(|_| ()),
                None => this.run(&task, &fired, now).await,
            };
            let failed = outcome.err().map(|e| {
                tracing::warn!(task = %id, title = %task.title, error = %e, "scheduler: the task failed");
                Failed { ts: (this.clock)(), reason: e.to_string() }
            });
            if failed.is_some() || task.failed.is_some() {
                if let Err(e) = this.outcome(task, failed) {
                    tracing::warn!(task = %id, "scheduler: keeping how the task went: {e}");
                }
            }
        });
        let mut running = self.running.lock().unwrap();
        running.retain(|h| !h.is_finished());
        running.push(handle);
        Ok(())
    }

    async fn run(&self, task: &Task, fired: &Fired, now: i64) -> Result<()> {
        let mut input = self.ctx.i18n.t(
            "task-due",
            &[("title", FluentValue::from(task.title.clone())), ("due", FluentValue::from(self.zone.show(fired.due)))],
        );
        if fired.late {
            input.push('\n');
            input.push_str(&self.ctx.i18n.t("task-late", &[("now", FluentValue::from(self.zone.show(now)))]));
        }
        input.push_str("\n\n");
        input.push_str(task.prompt.trim());
        let request = RunRequest { kind: RunKind::Schedule, input, ..Default::default() };
        let out: RunResult = serde_json::from_value(self.ctx.invoke(agent::RUN, serde_json::to_value(request)?).await?)?;
        match out.end {
            // The run said why; a run cut short still did part of it.
            RunEnd::Error => Err(Error::plugin(out.error.unwrap_or_else(|| "the run failed".into()))),
            _ => Ok(()),
        }
    }
}

#[async_trait]
impl Plugin for Scheduler {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "scheduler".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [schedule::ADD, schedule::REMOVE, schedule::LIST, schedule::CHECK].map(String::from).to_vec(),
            emits: vec![schedule::TOPIC_FIRED.into(), schedule::TOPIC_NEXT.into(), schedule::TOPIC_CHANGED.into()],
            egress: Egress::None,
            config_schema: serde_json::to_value(schemars::schema_for!(SchedulerConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: SchedulerConfig = ctx.config_as()?;
        let zone = Zone::parse(&cfg.timezone)
            .ok_or_else(|| Error::Config(format!("scheduler: unknown time zone {:?}", cfg.timezone)))?;
        ctx.i18n.load(
            "scheduler",
            &[
                ("en", include_str!("../../../locales/en/prompts/scheduler.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/prompts/scheduler.ftl")),
                ("ja", include_str!("../../../locales/ja/prompts/scheduler.ftl")),
            ],
        )?;
        ctx.store.migrate(
            "scheduler",
            &["CREATE TABLE schedule_tasks (
                id TEXT PRIMARY KEY, task TEXT NOT NULL, next INTEGER, last INTEGER,
                paused INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX schedule_tasks_next ON schedule_tasks (paused, next);"],
        )?;
        let inner = Arc::new(Inner {
            ctx: ctx.clone(),
            cfg,
            zone,
            clock: self.clock.clone(),
            changed: Notify::new(),
            running: self.tasks.clone(),
            active: watch::channel(0).0,
            told: Mutex::new(None),
        });

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            schedule::ADD,
            "Add a task that fires later: once (`at`: a date and time like 2026-11-18T09:00 in the user's time zone, \
             or `in`: minutes from now) or repeatedly (`cron`: minute hour day month weekday, e.g. `0 8 * * 1-5`, or \
             `every`: minutes). When it fires you run again with `prompt` as the task, without this conversation: \
             write in it everything you will need to know then. Use it for what the user asks to have done later or \
             regularly, and for your own follow-ups. Give the id of an existing task to change it.",
            move |t: Task, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.add(t, &cx.caller)?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(schedule::REMOVE, "Remove a scheduled task.", move |a: RemoveArgs, _cx| {
            let i = i.clone();
            async move {
                let removed = i.remove(&a.id)?;
                i.changed.notify_one();
                Ok(json!({ "removed": removed }))
            }
        }))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            schedule::LIST,
            "The scheduled tasks, soonest first. Times are milliseconds since the Unix epoch.",
            move |_: NoArgs, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.list()?)?) }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            schedule::CHECK,
            "Look at the clock now and fire what is due (the device woke for a task).",
            move |args: Check, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.check(args).await?)?) }
            },
        ))?;

        let i = inner;
        let ticker = tokio::spawn(async move {
            loop {
                let wait = i.tick().unwrap_or_else(|e| {
                    tracing::warn!(error = %e, "scheduler: could not look at the tasks");
                    Duration::from_secs(5)
                });
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = i.changed.notified() => {}
                }
            }
        });
        self.tasks.lock().unwrap().push(ticker);
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        for t in self.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        Ok(())
    }
}
