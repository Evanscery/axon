//! What the user is shown. A notification is always something the main model wrote
//! during a run; `notify.send` refuses any other caller.

use crate::item::ItemRef;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `Send` → `Sent`. Offered to the model as a tool; only a model run may call it.
pub const SEND: &str = "notify.send";
/// `ListQuery` → `Vec<Notification>`.
pub const LIST: &str = "notify.list";
/// `Feedback` → `{}`. Called by the UI.
pub const FEEDBACK: &str = "notify.feedback";

/// Payload `Notification`.
pub const TOPIC_SENT: &str = "notify.sent";
/// Payload `Feedback`: how the user reacted. The reflect plugin learns from it.
pub const TOPIC_FEEDBACK: &str = "feedback.given";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Urgency {
    /// Needs the user now: sound, heads-up.
    Urgent,
    /// Worth seeing today.
    #[default]
    Normal,
    /// A summary; silent.
    Digest,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Send {
    #[serde(default)]
    pub urgency: Urgency,
    /// One line: the conclusion, in the user's language.
    pub title: String,
    /// Your analysis: what happened, why it matters to the user, and what you suggest.
    /// Do not paste the original; refer to it with `refs`.
    pub body: String,
    /// The originals this is about. Shown as expandable references.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<ItemRef>,
    /// Things the user can do with one tap.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Offer>,
}

/// A follow-up the user can take: sending a mail draft you wrote (`mail.send`,
/// `{"draft": id}`) or placing a call you recorded (`call.dial`, `{"call": id}`). Nothing
/// else is offered. The user sees the draft or the call in full and confirms it first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Offer {
    /// A few words on what it does; the app shows its own button text.
    #[serde(default)]
    pub label: String,
    /// `mail.send` or `call.dial`.
    pub capability: String,
    /// `{"draft": id}` or `{"call": id}`.
    #[serde(default)]
    pub arguments: Value,
}

/// The capabilities an offer may name, each with the one argument it takes: the id of
/// what the user reviews before confirming.
pub const OFFERS: [(&str, &str); 2] = [(crate::mail::SEND, "draft"), (crate::call::DIAL, "call")];

impl Offer {
    /// The id it acts on, when it is an offer the app can show: one of `OFFERS` with its
    /// argument and nothing else.
    pub fn target(&self) -> Option<&str> {
        let (_, key) = OFFERS.iter().find(|(cap, _)| *cap == self.capability)?;
        let args = self.arguments.as_object()?;
        if args.len() != 1 {
            return None;
        }
        args.get(*key)?.as_str().filter(|id| !id.trim().is_empty())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sent {
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Notification {
    pub id: String,
    pub ts: i64,
    /// The run that wrote it.
    pub run: String,
    #[serde(flatten)]
    pub content: Send,
    /// The user's latest reaction, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<Signal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Signal {
    Opened,
    Dismissed,
    /// "This was useful."
    Up,
    /// "This was not worth my attention."
    Down,
    /// "Don't disturb me for this kind of thing again."
    Muted,
    /// Tapped one of the offered actions.
    Acted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Feedback {
    /// The notification's id.
    pub id: String,
    pub signal: Signal,
    /// What the user typed, if anything.
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ListQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}
