//! Axon kernel.
//!
//! The kernel owns nothing user-visible. Every feature is a plugin that talks to the
//! others in exactly two ways:
//!
//! * events on the [`bus`] — `{v, id, ts, topic, source, corr, payload}`;
//! * capability calls through [`capability::Capabilities`] — the same shape as an MCP
//!   `tools/call`, so an internal tool, an MCP tool and an agent tool are one thing.
//!
//! The one thing that is not JSON is a [`stream`] of bytes between two plugins (the audio
//! of a call), opened and taken by name like everything else.
//!
//! Plugins never depend on each other's code. What may exist is listed in
//! `contracts/registry.toml`; the kernel refuses to start a plugin that provides
//! something the registry does not know.

pub mod bus;
pub mod capability;
pub mod config;
pub mod envelope;
pub mod error;
pub mod i18n;
pub mod kernel;
pub mod loopback;
pub mod plugin;
pub mod privacy;
pub mod registry;
pub mod secrets;
pub mod store;
pub mod stream;

pub use bus::{Bus, Subscription};
pub use capability::{CallCx, CapSpec, Capabilities, Capability};
pub use config::{compose, Entry, Layer, Resolved};
pub use envelope::Event;
pub use error::{Error, Result};
pub use i18n::I18n;
pub use kernel::{Kernel, KernelBuilder, LoadReport, LoadStatus};
pub use plugin::{Ctx, Egress, Manifest, Plugin, Runtime};
pub use privacy::PrivacyMode;
pub use registry::Registry;
pub use secrets::{FileSecrets, MemorySecrets, Secret, SecretStore};
pub use store::Store;
pub use stream::End;

pub use async_trait::async_trait;
pub use fluent_bundle::FluentValue;
pub use serde_json::{json, Value};
