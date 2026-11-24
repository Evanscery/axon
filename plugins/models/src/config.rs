use axon_kernel::{Egress, Secret};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Same vocabulary as hotaru-call's config: `[providers.<name>]` says where models are
/// reached, `[models.<role>]` says which model serves a role and what it falls back to.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ModelsConfig {
    #[schemars(extend("x-level" = "basic"))]
    pub providers: BTreeMap<String, Provider>,
    /// Roles: `chat`, `wake`, `reflect`, `compact`, `judge`, `call`. A role that is not
    /// listed is served by `chat`.
    #[schemars(extend("x-level" = "basic"))]
    pub models: BTreeMap<String, RoleModel>,
    /// Times a call is tried again after a failure that may pass (rate limit, timeout).
    #[schemars(extend("x-level" = "advanced"))]
    pub retries: u32,
    #[schemars(extend("x-level" = "advanced"))]
    pub timeout_seconds: u64,
    /// USD per million tokens, by `<provider>/<model>`, for the cost shown in the ledger.
    #[schemars(extend("x-level" = "advanced"))]
    pub prices: BTreeMap<String, Price>,
}

impl Default for ModelsConfig {
    fn default() -> Self {
        ModelsConfig {
            providers: BTreeMap::new(),
            models: BTreeMap::new(),
            retries: 2,
            timeout_seconds: 120,
            prices: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// OpenAI-compatible chat completions: OpenAI, DeepSeek, OpenRouter, Ollama,
    /// llama-server, LM Studio, vLLM.
    #[default]
    Openai,
    Anthropic,
    Gemini,
    /// A model that runs inside the app (the `models-local` plugin). `model` is its
    /// name there. Needs no address and no key, and nothing leaves the device.
    Local,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Location {
    /// Someone else's service.
    #[default]
    ThirdParty,
    /// A server the user runs.
    SelfHosted,
    /// This device.
    Device,
}

impl Location {
    pub fn egress(self) -> Egress {
        match self {
            Location::ThirdParty => Egress::ThirdParty,
            Location::SelfHosted => Egress::UserEndpoint,
            Location::Device => Egress::None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Provider {
    pub protocol: Protocol,
    /// For `openai`: the address ending in `/v1`. Empty for the official Anthropic and
    /// Gemini services.
    pub base_url: String,
    #[serde(skip_serializing)]
    pub api_key: Secret,
    /// Decides whether this provider may be used in the self-hosted and on-device
    /// privacy modes. `self-hosted` holds only for an address on this computer or the
    /// local network, unless `mine` says the server on the internet is the user's own.
    pub location: Location,
    /// The user runs this server themselves, though its address is on the internet.
    #[schemars(extend("x-level" = "advanced"))]
    pub mine: bool,
    /// Extra HTTP headers.
    #[schemars(extend("x-level" = "advanced"))]
    pub headers: BTreeMap<String, String>,
}

impl Provider {
    /// How far a request to this provider travels.
    pub fn egress(&self) -> Egress {
        match (self.protocol, self.location) {
            (Protocol::Local, _) => Egress::None,
            // Calling a server "my own" does not make an outside service one.
            (_, Location::SelfHosted) if !self.mine && !Egress::nearby(&self.base_url) => Egress::ThirdParty,
            _ => self.location.egress(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_on_the_internet_is_not_nearby() {
        let nearby = Egress::nearby;
        for near in [
            "http://127.0.0.1:11434/v1", "http://localhost:8080/v1", "http://192.168.1.5:8080/v1", "http://10.0.0.2/v1",
            "http://172.20.1.1/v1", "http://100.101.2.3:11434/v1", "http://[::1]:8080/v1", "http://[fd12::1]/v1",
            "http://nas.local:11434/v1", "http://box.tail1234.ts.net/v1", "http://gpu:8000/v1", "http://u:p@10.1.1.1:80/v1",
        ] {
            assert!(nearby(near), "{near}");
        }
        for far in [
            "https://api.openai.com/v1", "https://ds.invalid/v1", "http://8.8.8.8/v1", "https://[2001:db8::1]/v1",
            "https://my-vps.example.com:8443/v1", "http://172.32.0.1/v1", "",
        ] {
            assert!(!nearby(far), "{far}");
        }
        let mut p = Provider { protocol: Protocol::Openai, base_url: "https://api.openai.com/v1".into(), location: Location::SelfHosted, ..Default::default() };
        assert_eq!(p.egress(), Egress::ThirdParty);
        p.mine = true;
        assert_eq!(p.egress(), Egress::UserEndpoint);
        p.base_url = "http://127.0.0.1:11434/v1".into();
        p.mine = false;
        assert_eq!(p.egress(), Egress::UserEndpoint);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RoleModel {
    pub provider: String,
    pub model: String,
    /// Context window in tokens. The context builder fills at most this much.
    #[schemars(extend("x-level" = "advanced"))]
    pub window: u32,
    /// Whether the model can be relied on to call tools.
    #[schemars(extend("x-level" = "advanced"))]
    pub tools: bool,
    #[schemars(extend("x-level" = "advanced"))]
    pub temperature: Option<f32>,
    /// Tried in order when the model above fails.
    #[schemars(extend("x-level" = "advanced"))]
    pub fallback: Vec<Target>,
}

impl Default for RoleModel {
    fn default() -> Self {
        RoleModel {
            provider: String::new(),
            model: String::new(),
            window: 32_000,
            tools: true,
            temperature: None,
            fallback: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Target {
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    /// Input served from the provider's cache. Default: the input price.
    pub cached: Option<f64>,
}

pub const DEFAULT_ROLE: &str = "chat";

impl ModelsConfig {
    pub fn role(&self, role: &str) -> Option<(&str, &RoleModel)> {
        self.models
            .get_key_value(role)
            .or_else(|| self.models.get_key_value(DEFAULT_ROLE))
            .map(|(k, v)| (k.as_str(), v))
    }

    /// The furthest any role's data can travel with this config. Providers no role
    /// uses do not count: they are never called.
    pub fn egress(&self) -> Egress {
        self.models
            .values()
            .flat_map(|m| {
                std::iter::once(m.provider.as_str()).chain(m.fallback.iter().map(|t| t.provider.as_str()))
            })
            .filter_map(|name| self.providers.get(name))
            .map(Provider::egress)
            .max()
            .unwrap_or(Egress::None)
    }

    pub fn usd(&self, provider: &str, model: &str, usage: axon_contracts::Usage) -> Option<f64> {
        let p = self.prices.get(&format!("{provider}/{model}"))?;
        let cached = usage.cached.min(usage.input);
        Some(
            ((usage.input - cached) as f64 * p.input
                + cached as f64 * p.cached.unwrap_or(p.input)
                + usage.output as f64 * p.output)
                / 1e6,
        )
    }
}
