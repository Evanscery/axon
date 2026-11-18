//! Plugins written as scripts (plugin `script-host`): JavaScript the user adds in the
//! settings, run in an embedded QuickJS with a memory and a time limit. A script offers
//! tools, each a capability `script.<script>.<tool>` the assistant calls like any other
//! (the agent offers `script.*` by default), and handles events. It reaches the rest of
//! the app only through the capabilities its settings allow.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The family of tool capabilities, as manifests and the registry name it.
pub const FAMILY: &str = "script.*";
/// What every tool capability starts with.
pub const PREFIX: &str = "script.";
/// `{}` → `Vec<Script>`.
pub const LIST: &str = "scripts.list";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Turned off in the settings.
    Off,
    #[default]
    Ready,
    /// Did not load (see `error`).
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Script {
    /// The script's short name from the settings.
    pub script: String,
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Capability names of its tools.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Topic patterns it handles.
    #[serde(default)]
    pub events: Vec<String>,
}
