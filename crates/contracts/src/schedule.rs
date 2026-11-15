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

/// Payload `Fired`.
pub const TOPIC_FIRED: &str = "schedule.fired";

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
