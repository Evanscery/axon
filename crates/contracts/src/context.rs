//! Context building: what the main model is shown for one run, inside the token budget
//! of the model role that will answer.

use crate::agent::{RunKind, Verdict};
use crate::item::Item;
use crate::models::Message;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `BuildRequest` → `Built`.
pub const BUILD: &str = "context.build";
/// `Spill` → `Spilled`: keep a long text out of the context, leaving a handle.
pub const SPILL: &str = "context.spill";
/// `ReadArgs` → `Chunk`; model tool: read more of a text that was cut.
pub const READ: &str = "context.read";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BuildRequest {
    /// Model role that will answer; its window sets the budget.
    pub role: String,
    #[serde(default)]
    pub kind: RunKind,
    /// The session so far, oldest first, without what `summary` already covers.
    #[serde(default)]
    pub history: Vec<Message>,
    /// Summary of the turns before `history`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub input: String,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub verdicts: Vec<Verdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    /// Tokens to leave free for the tool list and the reply.
    #[serde(default)]
    pub reserve: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Built {
    /// Everything to send: system, earlier turns, and this run's turn last.
    pub messages: Vec<Message>,
    /// This run's turn as the model sees it (the caller keeps it in the session).
    pub turn: String,
    /// Set when old turns were folded into a summary: the caller stores it and stops
    /// sending the first `dropped` messages of `history`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compacted: Option<Compacted>,
    /// Estimated size of `messages`.
    pub tokens: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Compacted {
    pub summary: String,
    pub dropped: usize,
}

/// Arguments every prompt section provider takes. A provider is any capability the
/// context plugin's config lists under `sections` (`memory.snapshot`, `skills.index`,
/// `agent.digest`, …): that list is where a new plugin adds itself to the prompt.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SectionArgs {
    #[serde(default)]
    pub kind: RunKind,
    /// The run's input, for providers that retrieve by relevance.
    #[serde(default)]
    pub query: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Section {
    /// Empty: nothing to add.
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Spill {
    pub text: String,
    /// Characters to keep in the context.
    pub keep: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Spilled {
    /// The kept beginning, followed by a note naming the handle.
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReadArgs {
    /// Handle named in the note where a text was cut.
    pub handle: String,
    /// Character offset to read from.
    #[serde(default)]
    pub offset: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Chunk {
    pub text: String,
    /// Offset of the next chunk, when there is more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<usize>,
}
