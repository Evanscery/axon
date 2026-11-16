//! Self-evolution. The assistant changes how it works for its user in three places:
//! what it knows (memory), how it does things (skills) and when it wakes up (learned
//! settings). Every such change is a proposal with a reason and the evidence for it,
//! kept in a log, and can be undone one by one.
//!
//! Proposals come from two sources. Settings are tuned from statistics over the user's
//! reactions, without any model. What needs judgement is collected and gone through in
//! one reflection run, at most once per period, inside a token budget.

use crate::config::Change;
use crate::memory::Remember;
use crate::skills::Write;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `Propose` → `Proposal`; model tool, offered to reflection runs only.
pub const PROPOSE: &str = "reflect.propose";
/// `LogQuery` → `Vec<Proposal>`, newest first.
pub const LOG: &str = "reflect.log";
/// `Decide` → `Proposal`: the user's answer to a proposal that waits for review.
pub const DECIDE: &str = "reflect.decide";
/// `Undo` → `Proposal`: take an applied proposal back.
pub const UNDO: &str = "reflect.undo";
/// `Run` → `Cycle`: go through what was collected now.
pub const RUN: &str = "reflect.run";
/// `{}` → `Status`.
pub const STATUS: &str = "reflect.status";

/// Payload `Proposal`: a proposal was made or its state changed.
pub const TOPIC_CHANGED: &str = "reflect.changed";

/// What the reflection run asks for. Exactly one of `memory` and `skill`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Propose {
    /// Why this should change, in one or two sentences the user will read.
    pub reason: String,
    /// What it is based on: quote the material, one piece per entry.
    #[serde(default)]
    pub evidence: Vec<String>,
    /// A change to what is known about the user or to the working notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Remember>,
    /// A procedure to keep, patch or remove.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<Write>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Memory(Remember),
    Skill(Write),
    /// Learned settings; tuned from statistics.
    Config(Vec<Change>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Waits for the user's answer (review first).
    #[default]
    Pending,
    Applied,
    /// The user said no.
    Rejected,
    /// Applied, then taken back.
    Undone,
    /// Could not be applied; `error` says why.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Proposal {
    pub id: i64,
    pub ts: i64,
    /// `statistics`, or the reflection run (`agent:reflect:<run>`).
    pub by: String,
    pub what: What,
    /// One line saying what changes, in the user's language.
    pub summary: String,
    pub reason: String,
    #[serde(default)]
    pub evidence: Vec<String>,
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LogQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Decide {
    pub id: i64,
    pub approve: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Undo {
    pub id: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    /// Run the model even when little has been collected.
    #[serde(default)]
    pub force: bool,
}

/// What one pass did.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cycle {
    pub ts: i64,
    /// Reactions and corrections that were gone through.
    pub signals: u32,
    /// Proposals made, by statistics and by the model.
    pub proposals: u32,
    /// The reflection run, when the model was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    pub tokens: u64,
    /// Why the model was not asked, when it was not: `nothing`, `budget`, `no-model`;
    /// `failed` when it was asked and could not be reached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// The last pass, if there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Cycle>,
    /// Proposals waiting for the user.
    pub pending: u32,
    /// Whether proposals wait for the user before they apply.
    pub review: bool,
}
