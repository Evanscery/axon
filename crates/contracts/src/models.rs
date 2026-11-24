//! Model gateway. Callers name a role (`chat`, `wake`, `reflect`, `compact`, `call`), not
//! a model: which provider and model serve a role, and what it falls back to, is config.

use crate::Usage;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `ChatRequest` → `ChatResponse`.
pub const CHAT: &str = "models.chat";
/// `{}` → `Vec<RoleInfo>`.
pub const ROLES: &str = "models.roles";
/// `SpendQuery` → `SpendReport`.
pub const SPEND: &str = "models.spend";

/// `{}` → `Health`: the providers whose last call failed, and why. A call that works
/// clears its provider.
pub const HEALTH: &str = "models.health";
/// `Check` → `Checked`: asks one model for a word, to tell whether its address, key and
/// name work. Costs a few tokens. Called when the user sets a model up.
pub const CHECK: &str = "models.check";

/// Payload `Delta`: a piece of the reply to a streaming request.
pub const TOPIC_DELTA: &str = "models.delta";
/// Payload `Spent`: one finished call, for the ledger and budgets.
pub const TOPIC_SPENT: &str = "models.spent";
/// Payload `Health`: a provider failed, or worked again after failing.
pub const TOPIC_HEALTH: &str = "models.health_changed";

/// Why a model could not be used, in terms the user can act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    /// The key was refused (401, 403).
    Key,
    /// The account has no credit or quota left (402, or a quota code).
    Quota,
    /// Too many requests just now (429): it passes.
    Busy,
    /// The service does not know this model, or the address is wrong (404).
    Model,
    /// The service could not be reached: no network, wrong address, time out.
    Unreachable,
    /// The privacy mode does not allow this provider.
    Privacy,
    /// The service failed in another way.
    #[default]
    Other,
}

/// A provider's last failure.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Failing {
    pub provider: String,
    pub model: String,
    pub trouble: Trouble,
    /// The service's own words, for the details.
    pub detail: String,
    pub ts: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Health {
    pub failing: Vec<Failing>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Check {
    /// The role whose model to check; `chat` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Checked {
    pub ok: bool,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<Trouble>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Message {
    pub role: Role,
    #[serde(default)]
    pub content: String,
    /// On an assistant message: the tools it wants called.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// On a tool message: which call this answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Message::text(Role::System, content)
    }
    pub fn user(content: impl Into<String>) -> Self {
        Message::text(Role::User, content)
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Message::text(Role::Assistant, content)
    }
    pub fn tool(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Message {
            role: Role::Tool,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: Some(call_id.into()),
        }
    }
    fn text(role: Role, content: impl Into<String>) -> Self {
        Message {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

/// A tool offered to the model. Same fields as a capability's spec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChatRequest {
    /// Model role, e.g. `chat`.
    pub role: String,
    pub messages: Vec<Message>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Emit `models.delta` events while the reply is produced. The final reply is still
    /// the call's result.
    #[serde(default)]
    pub stream: bool,
    /// What the call is for (`chat`, `wake`, `batch`, `schedule`, `reflect`, `compact`,
    /// `call`), for the ledger and for budgets.
    #[serde(default)]
    pub purpose: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    #[default]
    End,
    ToolCalls,
    MaxTokens,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChatResponse {
    pub message: Message,
    #[serde(default)]
    pub stop: Stop,
    #[serde(default)]
    pub usage: Usage,
    /// Provider entry and model that actually answered (the fallback, if it came to that).
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RoleInfo {
    pub role: String,
    pub provider: String,
    pub model: String,
    /// Context window in tokens. The context builder budgets against it.
    pub window: u32,
    /// Whether tool calling can be relied on.
    pub tools: bool,
    /// Runs on this device.
    pub local: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Delta {
    /// Text to append.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Spent {
    pub role: String,
    pub purpose: String,
    pub provider: String,
    pub model: String,
    pub usage: Usage,
    /// Estimated cost in USD, when the provider entry has prices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    pub ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpendQuery {
    /// Start of the period, milliseconds since the Unix epoch. Default: start of today
    /// (local time).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    /// Only calls made for this purpose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpendReport {
    pub calls: u64,
    pub usage: Usage,
    pub usd: f64,
    /// The same, model by model, the most used first.
    #[serde(default)]
    pub by: Vec<SpendLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpendLine {
    pub provider: String,
    pub model: String,
    pub calls: u64,
    pub usage: Usage,
    /// 0 when the model has no price.
    pub usd: f64,
    /// Whether a price was known for it: without one, `usd` says nothing.
    pub priced: bool,
}
