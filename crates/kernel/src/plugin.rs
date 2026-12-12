use crate::bus::{Bus, Subscription};
use crate::capability::{CallCx, Capabilities, Capability};
use crate::envelope::Event;
use crate::error::{Error, Result};
use crate::i18n::I18n;
use crate::privacy::PrivacyMode;
use crate::store::Store;
use crate::stream::{End, Streams};
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

/// How far a plugin sends the user's data. Ordered: each level includes the ones before.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Egress {
    /// Stays on the device.
    #[default]
    None,
    /// Talks only to the service where the data already lives (the user's own mail
    /// server, their SIP registrar).
    Service,
    /// Sends data to an inference endpoint the user runs.
    UserEndpoint,
    /// Sends data to a third party (cloud model, speech recognition, speech synthesis).
    ThirdParty,
}

impl Egress {
    /// For a service at `url`: one on this machine is the user's own, anything else a
    /// third party.
    pub fn of_url(url: &str) -> Egress {
        let host = url.split("://").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("");
        let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
        let name = if host.starts_with('[') {
            host.split(']').next().unwrap_or("").trim_start_matches('[')
        } else {
            host.split(':').next().unwrap_or("")
        };
        let local = name.eq_ignore_ascii_case("localhost")
            || name.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
        if local {
            Egress::UserEndpoint
        } else {
            Egress::ThirdParty
        }
    }

    /// Whether an address is on this computer or the local network: loopback, private and
    /// link-local addresses, shared (CGNAT, Tailscale) space, and local names.
    pub fn nearby(url: &str) -> bool {
        let rest = url.trim().split_once("://").map_or(url.trim(), |(_, r)| r);
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        let host = match host.strip_prefix('[') {
            Some(v6) => v6.split(']').next().unwrap_or_default(),
            None => host.rsplit_once(':').filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit())).map_or(host, |(h, _)| h),
        }
        .to_ascii_lowercase();
        if host.is_empty() {
            return false;
        }
        match host.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V4(ip)) => {
                let [a, b, ..] = ip.octets();
                ip.is_loopback() || ip.is_private() || ip.is_link_local() || (a == 100 && (64..128).contains(&b))
            }
            Ok(std::net::IpAddr::V6(ip)) => {
                let first = ip.segments()[0];
                ip.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
            }
            Err(_) => {
                host == "localhost"
                    || [".localhost", ".local", ".lan", ".home.arpa", ".internal", ".ts.net"].iter().any(|s| host.ends_with(s))
                    || !host.contains('.')
            }
        }
    }
}

/// How a plugin runs. Only `Native` exists in the first version; the others are named
/// now so a manifest never has to change shape later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Runtime {
    /// Rust, compiled into the kernel's process.
    #[default]
    Native,
    /// Brings in the tools of MCP servers (`mcp-client`), as capabilities of its own.
    Mcp,
    /// Its own process, speaking the bus envelope over stdio (Windows).
    Sidecar,
    /// Runs scripts in an embedded runtime (`script-host`), as capabilities of its own.
    Script,
    /// Outside agents that speak ACP (`external-agent`), as capabilities of its own.
    ExternalAgent,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Manifest {
    /// Plugin name; `name` of the config entries that run it.
    pub name: String,
    pub version: String,
    /// Capabilities it may register. Each must be in `contracts/registry.toml` under
    /// this plugin. A family `prefix.*` covers any name under the prefix, for names only
    /// known while running (the tools of an MCP server); the family is what the registry
    /// lists.
    #[serde(default)]
    pub provides: Vec<String>,
    /// Topics it may emit. Same rule.
    #[serde(default)]
    pub emits: Vec<String>,
    /// Capabilities it calls. Missing ones are reported, not fatal: the plugin decides
    /// how to degrade.
    #[serde(default)]
    pub requires: Vec<String>,
    /// Byte streams it may open. Same rule.
    #[serde(default)]
    pub streams: Vec<String>,
    /// The furthest this plugin can send data, whatever its config.
    #[serde(default)]
    pub egress: Egress,
    #[serde(default)]
    pub runtime: Runtime,
    /// JSON Schema of its config. The settings page is generated from it; fields carry
    /// `x-level: basic | advanced | internal`; `internal` fields are wiring and debugging
    /// switches, never drawn. What a field is called and means comes from the UI messages
    /// (`cfg-<plugin>-<path>`), never from this schema's descriptions, which are for developers.
    #[serde(default)]
    pub config_schema: Value,
}

/// Whether `provides` entry `declared` lets a plugin register `name`: the name itself,
/// or a family `prefix.*` with something after the prefix.
pub fn covers(declared: &str, name: &str) -> bool {
    match declared.strip_suffix('*') {
        Some(prefix) if prefix.ends_with('.') => name.len() > prefix.len() && name.starts_with(prefix),
        _ => declared == name,
    }
}

#[async_trait]
pub trait Plugin: Send + Sync {
    fn manifest(&self) -> Manifest;

    /// Egress with this config. A model provider pointed at localhost is not third-party.
    fn egress(&self, _config: &Value) -> Egress {
        self.manifest().egress
    }

    /// Register capabilities, subscribe, spawn tasks. Must return promptly: long work
    /// goes into tasks the plugin stops in [`Plugin::stop`].
    async fn start(&self, ctx: Ctx) -> Result<()>;

    async fn stop(&self) -> Result<()> {
        Ok(())
    }
}

/// What a running plugin instance can reach. This is the whole surface: no plugin gets a
/// reference to another plugin.
#[derive(Clone)]
pub struct Ctx {
    /// Instance id (the config entry's id).
    pub id: String,
    pub config: Value,
    pub privacy: PrivacyMode,
    pub store: Store,
    pub i18n: Arc<I18n>,
    pub(crate) secrets: Arc<dyn crate::secrets::SecretStore>,
    pub(crate) manifest: Arc<Manifest>,
    pub(crate) bus: Bus,
    pub(crate) caps: Arc<Capabilities>,
    pub(crate) streams: Arc<Streams>,
}

impl Ctx {
    /// The secret stored for one of this instance's config fields (schema `x-secret`).
    pub fn secret(&self, field: &str) -> Result<Option<String>> {
        self.secrets
            .get(&crate::secrets::secret_key(&self.id, field))
            .map(|v| v.filter(|s| !s.is_empty()))
    }

    /// Keeps a secret the plugin obtained itself (a token from a sign-in) under one of its
    /// own fields; an empty value removes it. Only this instance's fields are reachable.
    pub fn set_secret(&self, field: &str, value: &str) -> Result<()> {
        let key = crate::secrets::secret_key(&self.id, field);
        if value.is_empty() {
            self.secrets.delete(&key)
        } else {
            self.secrets.set(&key, value)
        }
    }

    /// This instance's config as a typed struct.
    pub fn config_as<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_value(self.config.clone())
            .map_err(|e| Error::Config(format!("{}: {e}", self.id)))
    }

    pub fn provide(&self, cap: Arc<dyn Capability>) -> Result<()> {
        let name = cap.spec().name;
        if !self.manifest.provides.iter().any(|p| covers(p, &name)) {
            return Err(Error::Contract(format!(
                "{} registers {name}, which its manifest does not list under provides",
                self.manifest.name
            )));
        }
        self.caps.register(&self.id, cap)
    }

    /// Takes back one capability this instance provides; others stay. For capabilities
    /// that come and go while it runs. Gone already is not an error.
    pub fn withdraw(&self, capability: &str) {
        self.caps.unregister(&self.id, capability);
    }

    pub fn emit(&self, topic: &str, payload: Value) -> Result<Arc<Event>> {
        self.emit_event(Event::new(topic, self.id.clone(), payload))
    }

    pub fn emit_following(&self, topic: &str, corr: &str, payload: Value) -> Result<Arc<Event>> {
        self.emit_event(Event::new(topic, self.id.clone(), payload).following(corr))
    }

    fn emit_event(&self, event: Event) -> Result<Arc<Event>> {
        if !self.manifest.emits.contains(&event.topic) {
            return Err(Error::Contract(format!(
                "{} emits {}, which its manifest does not list under emits",
                self.manifest.name, event.topic
            )));
        }
        Ok(self.bus.publish(event))
    }

    pub fn subscribe(&self, pattern: &str) -> Subscription {
        self.bus.subscribe(pattern)
    }

    pub fn has(&self, capability: &str) -> bool {
        self.caps.has(capability)
    }

    pub async fn invoke(&self, capability: &str, args: Value) -> Result<Value> {
        self.caps
            .invoke(capability, args, &CallCx::from(self.id.clone()))
            .await
    }

    pub async fn invoke_following(
        &self,
        capability: &str,
        corr: &str,
        args: Value,
    ) -> Result<Value> {
        let cx = CallCx {
            caller: self.id.clone(),
            corr: Some(corr.to_string()),
        };
        self.caps.invoke(capability, args, &cx).await
    }

    /// Calls on behalf of something this plugin runs: the callee sees the caller
    /// `<this instance's id>:<sub>` (the agent's model runs are `agent:<kind>:<run>`).
    pub async fn invoke_as(
        &self,
        capability: &str,
        args: Value,
        sub: &str,
        corr: Option<&str>,
    ) -> Result<Value> {
        let cx = CallCx {
            caller: format!("{}:{sub}", self.id),
            corr: corr.map(str::to_string),
        };
        self.caps.invoke(capability, args, &cx).await
    }

    /// Opens the byte stream `<name>:<id>` and returns this plugin's end of it; `name`
    /// must be in the manifest's `streams`. Another plugin takes the far end with
    /// [`Ctx::take_stream`], usually after an event that carries the id.
    pub fn open_stream(&self, name: &str, id: &str, capacity: usize) -> Result<End> {
        if !self.manifest.streams.iter().any(|s| s == name) {
            return Err(Error::Contract(format!(
                "{} opens the stream {name}, which its manifest does not list under streams",
                self.manifest.name
            )));
        }
        self.streams.open(name, id, capacity)
    }

    /// The far end of a stream another plugin opened. `None` when there is no such stream
    /// or its far end was taken already: a stream has two ends.
    pub fn take_stream(&self, name: &str, id: &str) -> Option<End> {
        self.streams.take(name, id)
    }

    /// `(owner, spec)` of every capability currently provided, for the agent's tool list.
    pub fn capabilities(&self) -> Vec<(String, crate::capability::CapSpec)> {
        self.caps.list()
    }
}

#[cfg(test)]
mod family_tests {
    use super::covers;

    #[test]
    fn a_family_covers_the_names_under_it_only() {
        assert!(covers("mcp.*", "mcp.github.search"));
        assert!(covers("mcp.*", "mcp.x"));
        assert!(!covers("mcp.*", "mcp."));
        assert!(!covers("mcp.*", "mcpx.y"));
        assert!(!covers("mcp*", "mcpx"));
        assert!(covers("mail.read", "mail.read"));
        assert!(!covers("mail.read", "mail.reads"));
    }
}
