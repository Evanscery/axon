//! Mail. A connector emits every new message as an `Item` on `mail.received` and offers
//! the model tools to search, read and draft. Sending is a separate step the user
//! confirms: `mail.send` is not offered to the model unless the user allows it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Payload `Item` (`kind = "mail"`, `source` = account id, `meta` = `Meta`).
pub const TOPIC_RECEIVED: &str = "mail.received";
/// Payload `AccountState`: an account connected, lost its connection or failed to log in.
pub const TOPIC_STATE: &str = "mail.state";

/// `{}` → `Vec<AccountState>`.
pub const ACCOUNTS: &str = "mail.accounts";
/// `Search` → `Vec<Summary>`; model tool.
pub const SEARCH: &str = "mail.search";
/// `Get` → `Mail`; model tool.
pub const READ: &str = "mail.read";
/// `DraftArgs` → `Draft`; model tool. Nothing is sent.
pub const DRAFT: &str = "mail.draft";
/// `{}` → `Vec<Draft>`: drafts waiting for the user.
pub const DRAFTS: &str = "mail.drafts";
/// `SendArgs` → `Sent`. Called by the user's confirmation.
pub const SEND: &str = "mail.send";
/// `SendArgs` → `{ discarded }`.
pub const DISCARD: &str = "mail.discard";
/// `SignIn{account}` → `auth::SignInPage{url}`: starts signing in to an account that signs
/// in in the browser (OAuth). It connects once the user agreed there.
pub const SIGN_IN: &str = "mail.sign_in";
/// `{}` → `SignIns`: which providers this build can sign in to in the browser with a
/// client of its own. Where it cannot, the account needs the user's own client id.
pub const SIGN_INS: &str = "mail.sign_ins";

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SignIns {
    pub microsoft: bool,
    pub google: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SignIn {
    pub account: String,
}

/// `Item::meta` of a mail.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Meta {
    pub folder: String,
    #[serde(default)]
    pub message_id: String,
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    /// File names of attachments.
    #[serde(default)]
    pub attachments: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AccountState {
    pub account: String,
    pub address: String,
    /// `connecting`, `online`, `offline`, `auth_failed`, `sign_in` (the user has to sign
    /// in in the browser, or sign in again).
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Search {
    /// Account id. Leave out to search every account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Words to look for in subject and body.
    #[serde(default)]
    pub text: String,
    /// Sender name or address fragment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Only mail from the last this many days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    #[serde(default)]
    pub unread_only: bool,
    /// At most this many results, newest first. Default 10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Summary {
    pub account: String,
    pub id: String,
    pub ts: i64,
    pub from: String,
    pub subject: String,
    pub unread: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Get {
    pub account: String,
    /// The mail's id, as given by a search or by the item you were woken for.
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mail {
    pub account: String,
    pub id: String,
    pub ts: i64,
    pub from: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    /// Plain text, quoted replies and signature removed.
    pub text: String,
    pub attachments: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DraftArgs {
    /// Id of a draft to rewrite instead of writing a new one. It keeps its id, account and
    /// threading; `to`, `cc` and `subject` replace the draft's when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    /// Account to send from. Leave out for the default account, or the account of the
    /// mail being replied to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Id of the mail this replies to. Recipients, subject and threading are taken from
    /// it; give `to` and `subject` only to override them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub subject: String,
    /// The message text, written as the user would write it.
    pub body: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Draft {
    pub id: String,
    pub account: String,
    pub ts: i64,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    /// Who wrote it (`agent:<kind>:<run>`).
    pub by: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SendArgs {
    /// Id of the draft.
    pub draft: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sent {
    pub message_id: String,
}
