//! What the assistant knows about its user and has learned from working for them. Two
//! short lists, always in the prompt: the profile (who the user is, what they prefer)
//! and notes (what worked, what to avoid). Both are bounded, so the model has to keep
//! them tidy rather than append forever.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `context::SectionArgs` → `context::Section`: both lists, as shown in the prompt.
pub const SNAPSHOT: &str = "memory.snapshot";
/// `Remember` → `State`; model tool.
pub const REMEMBER: &str = "memory.remember";
/// `{}` → `State`.
pub const STATE: &str = "memory.state";
/// Both lists for the user's other devices (`axon_contracts::sync`): key `<target>:<text>`,
/// value `{target, text}`.
pub const SYNC_STATE: &str = "memory.sync_state";
/// Takes what another device changed. Limits do not apply: the model tidies up later.
pub const SYNC_APPLY: &str = "memory.sync_apply";

/// Payload `Changed`.
pub const TOPIC_CHANGED: &str = "memory.changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    /// Facts about the user: identity, preferences, people, standing instructions.
    #[default]
    Profile,
    /// Lessons from doing things for the user: what worked, what was corrected.
    Notes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Edit {
    #[default]
    Add,
    /// Replace the entry containing `old` with `text`.
    Replace,
    /// Remove the entry containing `old`.
    Remove,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Remember {
    #[serde(default)]
    pub target: Target,
    #[serde(default)]
    pub action: Edit,
    /// The entry: one short, self-contained sentence. Unused for `remove`.
    #[serde(default)]
    pub text: String,
    /// For `replace` and `remove`: a fragment that identifies the existing entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct State {
    pub profile: Vec<Entry>,
    pub notes: Vec<Entry>,
    /// Characters each list may hold.
    pub profile_limit: usize,
    pub notes_limit: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    pub id: i64,
    pub text: String,
    pub ts: i64,
    /// Who wrote it: `user`, or the run (`agent:<kind>:<run>`).
    pub by: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    pub target: Target,
    pub action: Edit,
    pub text: String,
    pub by: String,
}
