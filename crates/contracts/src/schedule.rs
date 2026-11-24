//! Scheduled tasks: at a time, call a capability. A user's recurring task and the
//! model's own "look at this again on Friday" are the same thing.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `Task` (id optional) → `Task`. Offered to the model as a tool.
pub const ADD: &str = "schedule.add";
/// `{ id }` → `{ removed: bool }`. Offered to the model as a tool.
pub const REMOVE: &str = "schedule.remove";
/// `{}` → `Vec<Task>`. Offered to the model as a tool.
pub const LIST: &str = "schedule.list";

/// `Check` → `Checked`: look at the clock now and fire what is due. For the shell, when
/// the device wakes for a task (Android: the exact alarm). Not a tool for the model.
pub const CHECK: &str = "schedule.check";

/// Payload `Fired`.
pub const TOPIC_FIRED: &str = "schedule.fired";
/// Payload `Task`: how a fired task went was kept on it (it failed, or works again).
pub const TOPIC_CHANGED: &str = "schedule.changed";
/// Payload `Next`: the soonest due time changed. The shell wakes the device then.
pub const TOPIC_NEXT: &str = "schedule.next";

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Next {
    /// Milliseconds since the Unix epoch; none when no task is waiting.
    #[serde(default)]
    pub at: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Check {
    /// Answer only once what was fired has finished, or after this many seconds.
    /// 0: at once.
    #[serde(default)]
    pub wait_seconds: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Checked {
    /// Tasks fired by this check.
    pub fired: usize,
    /// Whether every task that was running has finished.
    pub idle: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum When {
    /// Once, at this date and time in the user's time zone: `2026-11-18T09:00`.
    At(String),
    /// Once, this many minutes from now.
    In(u32),
    /// Repeating, as a cron expression in the user's time zone: `0 8 * * 1-5`.
    Cron(String),
    /// Repeating, every this many minutes.
    Every(u32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Task {
    /// Leave out when adding; give it to replace an existing task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Short name shown in the task list.
    pub title: String,
    pub when: When,
    /// What to do when it fires. For the assistant to do something, write the
    /// instruction here; it runs as a scheduled run of the main model.
    #[serde(default)]
    pub prompt: String,
    /// Instead of a prompt: a capability to call directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<Call>,
    #[serde(default)]
    pub paused: bool,
    /// `user` or the run that added it.
    #[serde(default)]
    pub by: String,
    /// Next time it fires, filled in by the scheduler.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<i64>,
    /// Last time it fired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<i64>,
    /// Filled in by the scheduler: the last run failed. A one-shot task that failed is
    /// kept, paused, so the user sees it and can run it again. Adding it again clears this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<Failed>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Failed {
    pub ts: i64,
    /// What went wrong, as the failing part said it.
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Call {
    pub capability: String,
    #[serde(default)]
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Fired {
    pub id: String,
    pub title: String,
    /// When it was due.
    pub due: i64,
    /// Whether it ran late because the device was off or asleep at the due time.
    #[serde(default)]
    pub late: bool,
}
