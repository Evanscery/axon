//! Settings, as far as a plugin may see and tune them. Settings are layers: what ships,
//! what the setup chose, what the assistant learned, and what the user set, the user
//! having the last word. A plugin can read an entry and can change the learned layer,
//! within bounds the plugin does not get to choose:
//!
//! - only fields the owning plugin's config schema marks `x-evolvable`;
//! - never a field the user set themselves.
//!
//! So privacy mode, budgets, what may leave the device and anything else not marked
//! cannot be learned, whatever asks for it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// `Get` → `Entry`.
pub const GET: &str = "config.get";
/// `Evolve` → `Vec<Outcome>`, one per change, in order. The changes that are applied
/// take effect shortly afterwards, once no run is in progress.
pub const EVOLVE: &str = "config.evolve";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Get {
    /// The entry's id (`wake`, `mail`, …).
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    pub id: String,
    /// The plugin that runs this entry.
    pub name: String,
    /// What the layers say, merged. Fields no layer sets are absent: the plugin's own
    /// defaults apply to them.
    pub config: Value,
    /// Which layer each leaf of `config` came from, by dotted path.
    pub origin: BTreeMap<String, String>,
    /// What the learned layer alone holds for this entry.
    pub learned: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Evolve {
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Change {
    pub id: String,
    /// Keys from the entry's config root down to the value.
    pub path: Vec<String>,
    /// The learned value; absent to forget what was learned there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Outcome {
    pub result: Verdict,
    /// What the learned layer held at the path before; absent when nothing was learned
    /// there. Passing it back as a change undoes this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Applied,
    /// The field is not one that may be learned.
    #[default]
    Bounds,
    /// The user set this field themselves; nothing was changed.
    Shadowed,
}
