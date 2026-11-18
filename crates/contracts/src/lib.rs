//! The fixed standard Axon's plugins talk in.
//!
//! One module per domain. Each lists its capabilities (name, argument type, result type)
//! and topics (name, payload type) as constants next to the types, and nothing else:
//! no logic lives here. A plugin depends on this crate and on the kernel, never on
//! another plugin.
//!
//! Doc comments on argument fields end up in the JSON Schema a model sees when the
//! capability is offered to it as a tool, so they are written for that reader.

pub mod agent;
pub mod audio;
pub mod auth;
pub mod call;
pub mod config;
pub mod external;
pub mod context;
pub mod item;
pub mod judge;
pub mod local;
pub mod mail;
pub mod mcp;
pub mod memory;
pub mod models;
pub mod notify;
pub mod push;
pub mod script;
pub mod reflect;
pub mod schedule;
pub mod skills;
pub mod sync;
pub mod wake;

pub use item::Item;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Tokens one model call or one run used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    /// Part of `input` served from the provider's prompt cache.
    #[serde(default)]
    pub cached: u64,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.input + self.output
    }
    pub fn add(&mut self, other: Usage) {
        self.input += other.input;
        self.output += other.output;
        self.cached += other.cached;
    }
}
