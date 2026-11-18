//! Outside agents (plugin `external-agent`): coding agents and the like that run as
//! programs on a desktop and speak ACP, the Agent Client Protocol (Claude Code through its
//! ACP adapter, Gemini CLI, Codex, goose, dsh …). Each one in the settings becomes a tool
//! `external.<agent>` the assistant hands a task to; the agent works in its folder with its
//! own model and tools, and its answer comes back as the tool's result. What it may do in
//! the folder without asking is the settings' choice (`allow`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The family of tool capabilities, as manifests and the registry name it.
pub const FAMILY: &str = "external.*";
/// What every tool capability starts with.
pub const PREFIX: &str = "external.";
/// `{}` → `Agents`.
pub const LIST: &str = "externals.list";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Turned off in the settings.
    Off,
    /// Not running; started when a task comes.
    #[default]
    Idle,
    /// Running, with sessions open.
    Ready,
    /// Working on a task.
    Busy,
    /// Did not start or broke off (see `error`); tried again with the next task.
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Agent {
    /// The agent's short name from the settings.
    pub agent: String,
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The name and version the program gave, once started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Agents {
    /// Whether outside agents can run on this device (desktops).
    pub programs: bool,
    pub agents: Vec<Agent>,
}

/// The input of `external.<agent>`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Task {
    /// What to do, in full: the agent knows nothing of this conversation.
    pub task: String,
    /// To go on with an earlier task: the `session` its answer gave. Empty: a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// The result of `external.<agent>`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Answer {
    /// What the agent said, its last words kept when it is long.
    pub text: String,
    /// To pass back with a follow-up task.
    pub session: String,
    /// Why it stopped: `end_turn`, `max_tokens`, `refusal`, `cancelled`, or `time` when
    /// the time allowed ran out.
    pub stop: String,
    /// What it did, one line per step: the step's title and how it ended.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    /// Steps it asked to take that the settings did not allow.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<String>,
}
