//! Carrying the user's data to their other devices (plugin `sync`), without a server:
//! every device writes end-to-end encrypted logs to storage the user already has (a
//! folder a sync client keeps in step, or a WebDAV server) and reads the others'.
//!
//! A plugin takes part by providing two capabilities under its own namespace:
//!
//! * `<ns>.sync_state` `{}` → `Vec<Item>`: everything it would carry, as keyed values.
//!   Small collections only (what the user curates: memory, skills).
//! * `<ns>.sync_apply` `Apply` → `{}`: takes what another device changed.
//!
//! The sync plugin finds them by name, works out what changed since it last looked, and
//! settles each key to the latest write across devices. A participant needs no clock or
//! change tracking of its own; it should accept what it is given (limits are for the
//! model, not for the user's other device), and what it refuses stays where it is.
//!
//! Things that act on their own (scheduled tasks, mail accounts) are not carried: every
//! device would act on them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `{}` → `Status`.
pub const STATUS: &str = "sync.status";
/// `Connect` → `Connected`: joins this device to the storage's vault, making one when
/// there is none.
pub const CONNECT: &str = "sync.connect";
/// `{}` → `{}`: forgets the vault on this device; the storage keeps it.
pub const DISCONNECT: &str = "sync.disconnect";
/// `{}` → `Round`: sync now.
pub const NOW: &str = "sync.now";
/// Payload `Status`, after each round and on any change of state.
pub const TOPIC_ROUND: &str = "sync.round";
/// The `by` of the change events participants emit for what `sync_apply` took: the sync
/// plugin does not start a round for those.
pub const BY: &str = "sync";

/// What a participant's state capability is called: `<ns>.sync_state`.
pub const STATE_SUFFIX: &str = ".sync_state";
/// What a participant's apply capability is called: `<ns>.sync_apply`.
pub const APPLY_SUFFIX: &str = ".sync_apply";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Item {
    pub key: String,
    pub value: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Apply {
    /// New or changed: make the key hold this value.
    #[serde(default)]
    pub put: Vec<Item>,
    /// Keys removed on another device.
    #[serde(default)]
    pub delete: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Connect {
    /// The vault's password: makes the vault with it, or opens the existing one.
    pub password: String,
    /// The recovery code given when the vault was made, for a forgotten password: the
    /// vault then takes `password` as its new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Connected {
    /// Whether this made a new vault.
    pub created: bool,
    /// Only for a new vault: the code that opens it without the password. Shown once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Round {
    /// Changes of this device written for the others.
    pub pushed: usize,
    /// Changes from other devices taken here.
    pub pulled: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// Storage is set up in the settings.
    pub configured: bool,
    /// This device has joined the vault there.
    pub connected: bool,
    /// Milliseconds since the Unix epoch of the last round that went through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What kind of trouble `error` is, for the user's next step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    /// What takes part: the participants' namespaces.
    #[serde(default)]
    pub collections: Vec<String>,
    /// The other devices that wrote to the vault.
    #[serde(default)]
    pub devices: Vec<Device>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// The vault this device joined is no longer in the storage (emptied or moved).
    VaultGone,
    /// The storage now holds a different vault.
    OtherVault,
    /// The folder has a vault's device files but no vault: not one to start a vault in.
    NotEmpty,
    WrongPassword,
    WrongRecovery,
    ShortPassword,
    /// The folder or the WebDAV server could not be read or written.
    Storage,
    /// A file of the vault does not open: changed or damaged.
    Damaged,
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Device {
    pub name: String,
    /// Milliseconds since the Unix epoch of its last write.
    pub seen: i64,
}
