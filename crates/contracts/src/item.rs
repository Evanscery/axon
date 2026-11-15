use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Something that arrived and might deserve the assistant's attention: a mail, a call
/// that ended, a calendar change. Connectors emit it as the payload of their
/// `<domain>.received` topic; the wake plugin decides whether the main model looks at it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Item {
    /// `mail`, `call`, …
    pub kind: String,
    /// Stable within its source, so the same item is never considered twice.
    pub id: String,
    /// Plugin instance it came from (the account).
    pub source: String,
    /// When it arrived, milliseconds since the Unix epoch.
    pub ts: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default)]
    pub title: String,
    /// The content already slimmed by the connector: no HTML, quoted replies or signature.
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub hints: Hints,
    /// Connector-specific fields (message id, thread id, folder…), opaque to everyone else.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub meta: Value,
}

/// Free facts a connector knows without any model.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hints {
    /// Sent to a list: has an unsubscribe header or bulk precedence.
    #[serde(default)]
    pub bulk: bool,
    /// Sent by a machine (no-reply address, auto-submitted header).
    #[serde(default)]
    pub automated: bool,
    /// The user has written to this sender before.
    #[serde(default)]
    pub known_sender: bool,
    /// Continues a thread the user took part in.
    #[serde(default)]
    pub in_thread: bool,
}

/// A pointer back to an original, shown as an expandable reference under what the
/// assistant wrote. The original itself is never pushed to the user.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemRef {
    /// Kind of the original, e.g. `mail`.
    pub kind: String,
    /// Plugin instance that holds it.
    pub source: String,
    /// Its id there.
    pub id: String,
    /// Short label to show, e.g. the subject.
    #[serde(default)]
    pub label: String,
}

impl Item {
    pub fn as_ref(&self) -> ItemRef {
        ItemRef {
            kind: self.kind.clone(),
            source: self.source.clone(),
            id: self.id.clone(),
            label: self.title.clone(),
        }
    }
}
