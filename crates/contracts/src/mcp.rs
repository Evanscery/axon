//! Tools of MCP servers (plugin `mcp-client`). Each tool a server offers becomes a
//! capability `mcp.<server>.<tool>` while the server is reachable, so the assistant calls
//! it like any other tool (the agent offers `mcp.*` by default). The plugin's own names
//! are under `mcpc.`, which the agent does not offer.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The family of tool capabilities, as manifests and the registry name it.
pub const FAMILY: &str = "mcp.*";
/// What every tool capability starts with.
pub const PREFIX: &str = "mcp.";
/// `{}` → `Servers`.
pub const SERVERS: &str = "mcpc.servers";
/// Payload `Server`: a server connected, failed, or its tools changed.
pub const TOPIC_SERVER: &str = "mcpc.server";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Turned off in the settings.
    Off,
    #[default]
    Connecting,
    Ready,
    /// Not reachable or refused; tried again later (see `error`).
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Server {
    /// The server's short name from the settings.
    pub server: String,
    pub state: State,
    /// Its tools in use, as the server names them.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Why it failed, in the user's language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Servers {
    /// Whether a server can be a program on this device (desktops), not only an address.
    pub programs: bool,
    pub servers: Vec<Server>,
}
