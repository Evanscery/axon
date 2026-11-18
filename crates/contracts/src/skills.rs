//! Procedural memory: how to do a recurring kind of task for this user. A skill is a
//! name, one sentence saying when to use it, and a Markdown body with the procedure,
//! the same three parts as a `SKILL.md` of the agentskills format, so skills written
//! for other assistants can be imported and Axon's can be taken elsewhere.
//!
//! The prompt carries only the index (name and description); the model reads a body
//! when the task at hand matches. Every change keeps the state before it, so it can be
//! undone.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `context::SectionArgs` → `context::Section`: names and descriptions of the skills
/// that are switched on.
pub const INDEX: &str = "skills.index";
/// `Named` → `Skill`; model tool.
pub const READ: &str = "skills.read";
/// `Write` → `Written`; model tool.
pub const WRITE: &str = "skills.write";
/// `{}` → `Vec<Summary>`, by name.
pub const LIST: &str = "skills.list";
/// `File` → `Written`: add or replace a skill from the text of a `SKILL.md`.
pub const IMPORT: &str = "skills.import";
/// `Named` → `File`: the skill as a `SKILL.md`.
pub const EXPORT: &str = "skills.export";
/// `Enable` → `Summary`: a skill that is switched off stays stored but out of the prompt.
pub const ENABLE: &str = "skills.enable";
/// `Revert` → `Written`: put a skill back to what it was before a change.
pub const REVERT: &str = "skills.revert";
/// The skills for the user's other devices (`axon_contracts::sync`): key the name, value
/// `{description, body, enabled}`.
pub const SYNC_STATE: &str = "skills.sync_state";
/// Takes what another device changed; a skill that does not fit stays out.
pub const SYNC_APPLY: &str = "skills.sync_apply";

/// Payload `Changed`.
pub const TOPIC_CHANGED: &str = "skills.changed";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Named {
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// Markdown: the procedure.
    pub body: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Summary {
    pub name: String,
    pub description: String,
    pub enabled: bool,
    /// Last change, Unix ms.
    pub ts: i64,
    /// Who made the last change: `ui`, or the run (`agent:<kind>:<run>`).
    pub by: String,
    /// How often a run read it, and when last (Unix ms, 0: never).
    pub uses: u32,
    pub used_ts: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Create the skill, or replace it whole.
    #[default]
    Save,
    /// Replace one fragment of the body (`old` → `new`).
    Patch,
    Remove,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Write {
    /// Lowercase letters, digits and hyphens, e.g. `reply-to-landlord`.
    pub name: String,
    #[serde(default)]
    pub action: Action,
    /// One sentence saying when to use the skill. Needed for a new skill; for an
    /// existing one, leave it out to keep the description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// For `save`: the whole procedure, in Markdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// For `patch`: text that occurs exactly once in the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old: Option<String>,
    /// For `patch`: what replaces `old`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new: Option<String>,
}

/// The result of a change.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Written {
    pub name: String,
    /// What was done: `created`, `updated`, `removed`, or `unchanged`.
    pub change: Change,
    /// The state before this change, for `skills.revert`. Absent when nothing changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Created,
    Updated,
    Removed,
    #[default]
    Unchanged,
}

/// The text of a `SKILL.md`: front matter with `name` and `description`, then the body.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct File {
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Enable {
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Revert {
    /// A `version` from `Written` or `Changed`.
    pub version: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    pub name: String,
    pub change: Change,
    pub by: String,
    /// The state before the change, for `skills.revert`.
    pub version: i64,
}
