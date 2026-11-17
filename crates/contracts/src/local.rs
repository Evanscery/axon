//! Models that run inside the app (plugin `models-local`): files on this device, nothing
//! sent anywhere. The gateway stays the one door for everyone else: a provider with the
//! protocol `local` makes `models.chat` ask `local.chat`, so roles, fallback and the
//! ledger work the same for a model in the app as for one behind an address.

use crate::models::{Message, Stop, ToolSpec};
use crate::Usage;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// `Chat` → `Reply`. Called by the gateway. With `stream`, the text is also sent as
/// `local.delta` events under the call's correlation id while it is written.
pub const CHAT: &str = "local.chat";
/// `Choose` → `Chosen`. The probability of each option as the model itself weighs them,
/// read from its next-token distribution: what a judge without a hosted service uses.
pub const CHOOSE: &str = "local.choose";
/// `{}` → `Vec<Model>`: the models on offer and the files already here.
pub const MODELS: &str = "local.models";
/// `Ref` → `Model`. Starts downloading a model's file; progress arrives as `local.model`.
pub const FETCH: &str = "local.fetch";
/// `Ref` → `Model`. Stops a download; what arrived so far is kept and continued later.
pub const CANCEL: &str = "local.cancel";
/// `Ref` → `{}`. Deletes a model's file.
pub const REMOVE: &str = "local.remove";

/// Payload `Delta`.
pub const TOPIC_DELTA: &str = "local.delta";
/// Payload `Model`: a download moved on, finished or failed, or a file was removed.
pub const TOPIC_MODEL: &str = "local.model";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Chat {
    /// A model's id from `local.models`.
    pub model: String,
    pub messages: Vec<Message>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(default)]
    pub stream: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Reply {
    pub message: Message,
    #[serde(default)]
    pub stop: Stop,
    #[serde(default)]
    pub usage: Usage,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Delta {
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Choose {
    pub model: String,
    /// The question, ending where the answer would begin.
    pub messages: Vec<Message>,
    /// The answers to weigh. Each must start differently: an option is recognised by
    /// its first token, so short labels (`A`, `B`, `yes`, `no`) work best.
    pub options: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Chosen {
    /// Probability of each option; sums to 1.
    pub probabilities: BTreeMap<String, f64>,
    #[serde(default)]
    pub usage: Usage,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Ref {
    /// The model's id.
    pub model: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    /// On offer, not downloaded.
    #[default]
    Absent,
    Fetching,
    /// The whole file is here and matches its checksum.
    Ready,
    /// The download stopped; `error` says why. Fetching again continues it.
    Failed,
}

/// A model that can run on this device, and how much of its file is here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Model {
    pub id: String,
    /// The name people know it by, e.g. `Qwen3.5 2B`.
    pub name: String,
    pub state: FileState,
    /// Size of the whole file in bytes; 0 when unknown.
    #[serde(default)]
    pub size: u64,
    /// Bytes of it on this device.
    #[serde(default)]
    pub have: u64,
    /// Memory it needs while running, in megabytes; 0 when unknown.
    #[serde(default)]
    pub memory_mb: u32,
    /// Context window in tokens the model is run with.
    #[serde(default)]
    pub window: u32,
    /// Whether tool calling can be relied on.
    #[serde(default)]
    pub tools: bool,
    /// Whether the app can run models on this device at all (it was built with the
    /// engine). False: the list is still shown, with the reason in `error`.
    #[serde(default)]
    pub runnable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
