//! Runs of the main model. Chat, a wake-up, a batch, a scheduled task and a reflection
//! are all the same thing: a run with an input, a tool list and a budget.

use crate::item::Item;
use crate::Usage;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `RunRequest` → `RunResult`.
pub const RUN: &str = "agent.run";
/// `SessionQuery` → `Vec<SessionInfo>`.
pub const SESSIONS: &str = "agent.sessions";
/// `{ session }` → `Vec<models::Message>`.
pub const TRANSCRIPT: &str = "agent.transcript";
/// `context::SectionArgs` → `context::Section`: one line per recent background run, so
/// the chat knows what the assistant did while the user was away.
pub const DIGEST: &str = "agent.digest";
/// `Recall` → `Vec<Snippet>`; model tool: search every past session.
pub const RECALL: &str = "agent.recall";
/// `Stop` → `{ stopped: bool }`: the user stops a run. It ends at once with what it has,
/// `end: stopped`; `false` when no such run is going.
pub const STOP: &str = "agent.stop";
/// `{ session }` → `{ forgotten: bool }`: the user deletes a conversation, its messages
/// and what recall finds of it. Not a model tool.
pub const FORGET: &str = "agent.forget";

/// Payload `RunStarted`.
pub const TOPIC_STARTED: &str = "agent.run.started";
/// Payload `RunDelta` (corr = run id): text of the reply as it is produced.
pub const TOPIC_DELTA: &str = "agent.run.delta";
/// Payload `RunStep` (corr = run id): a tool the model called, and how it went.
pub const TOPIC_STEP: &str = "agent.run.step";
/// Payload `RunResult`.
pub const TOPIC_FINISHED: &str = "agent.run.finished";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RunKind {
    /// The user is talking to the assistant. A persistent session.
    #[default]
    Chat,
    /// One item crossed the immediate threshold.
    Wake,
    /// The batch of items collected since the last batch run.
    Batch,
    /// A scheduled task fired.
    Schedule,
    /// Reflection over recent feedback and finished work.
    Reflect,
}

impl RunKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RunKind::Chat => "chat",
            RunKind::Wake => "wake",
            RunKind::Batch => "batch",
            RunKind::Schedule => "schedule",
            RunKind::Reflect => "reflect",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunRequest {
    #[serde(default)]
    pub kind: RunKind,
    /// Session to continue. Chat runs pass it; every other kind leaves it out and gets a
    /// short session of its own, so background work never fills the chat's context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// What the user said, or what the task is.
    #[serde(default)]
    pub input: String,
    /// What arrived (wake, batch).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
    /// Why the model is being woken: what the judge was asked about each item, what it
    /// answered and how sure it was. Given to the model as is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verdicts: Vec<Verdict>,
    /// Attention level in force (`quiet`, `standard`, `focused`, `heightened`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    /// Token budget for the whole run; the run stops when it is used up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<u64>,
    /// Stream the reply as `agent.run.delta` events.
    #[serde(default)]
    pub stream: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Verdict {
    /// Id of the item it is about.
    pub item: String,
    /// The question's name: `wake`, or `watch:<id>`.
    pub question: String,
    /// The question's text (for a watch, the condition as it was registered).
    pub instructions: String,
    pub choice: String,
    /// Probability the judge gave its choice.
    pub confidence: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunEnd {
    #[default]
    Done,
    /// The token budget ran out.
    Budget,
    /// Too many tool rounds.
    MaxSteps,
    Error,
    /// The user stopped it.
    Stopped,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stop {
    pub run: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunResult {
    pub run: String,
    pub session: String,
    pub kind: RunKind,
    /// The model's final text.
    pub text: String,
    /// Every tool it called, in order.
    pub steps: Vec<RunStep>,
    pub usage: Usage,
    pub end: RunEnd,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl RunResult {
    /// Whether the run called this capability successfully.
    pub fn called(&self, capability: &str) -> bool {
        self.steps.iter().any(|s| s.ok && s.name == capability)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunStep {
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
    pub ok: bool,
    /// The result, or the error, cut to a short preview.
    #[serde(default)]
    pub preview: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunStarted {
    pub run: String,
    pub session: String,
    pub kind: RunKind,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunDelta {
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<RunKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionInfo {
    pub session: String,
    pub kind: RunKind,
    pub title: String,
    pub updated: i64,
}

/// The caller id a capability sees when the model calls it during a run:
/// `agent:<kind>:<run id>`. Plugins that must only act on the model's word (notify) check it.
pub fn caller_id(kind: RunKind, run: &str) -> String {
    format!("agent:{}:{run}", kind.as_str())
}

/// The run kind behind a caller id, if the caller is a model run.
pub fn caller_kind(caller: &str) -> Option<RunKind> {
    let mut parts = caller.split(':');
    if parts.next() != Some("agent") {
        return None;
    }
    match parts.next()? {
        "chat" => Some(RunKind::Chat),
        "wake" => Some(RunKind::Wake),
        "batch" => Some(RunKind::Batch),
        "schedule" => Some(RunKind::Schedule),
        "reflect" => Some(RunKind::Reflect),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Recall {
    /// Words to look for in past conversations and past background runs.
    pub query: String,
    /// At most this many passages. Default 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Snippet {
    pub session: String,
    pub kind: RunKind,
    pub ts: i64,
    /// `user`, `assistant` or `tool`.
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptQuery {
    pub session: String,
}
