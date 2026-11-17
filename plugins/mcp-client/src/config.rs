use axon_kernel::Egress;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct McpConfig {
    /// MCP servers whose tools the assistant may use.
    #[schemars(extend("x-level" = "basic"))]
    pub servers: Vec<Server>,
    /// Seconds a tool may take before its call is given up.
    #[schemars(extend("x-level" = "advanced"))]
    pub call_seconds: u64,
    /// Characters of a tool's answer handed to the assistant; the rest is cut.
    #[schemars(extend("x-level" = "advanced"))]
    pub result_chars: usize,
    /// Longest wait, in seconds, between attempts to reach a server that cannot be reached.
    #[schemars(extend("x-level" = "advanced"))]
    pub retry_seconds: u64,
    /// How often, in seconds, a connected server is asked whether it is still there.
    #[schemars(extend("x-level" = "advanced"))]
    pub check_seconds: u64,
}

impl Default for McpConfig {
    fn default() -> Self {
        McpConfig { servers: Vec::new(), call_seconds: 60, result_chars: 20_000, retry_seconds: 300, check_seconds: 60 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Server {
    /// Short name, part of each tool's name: lowercase letters, digits, `-` and `_`.
    #[schemars(extend("x-level" = "basic"))]
    pub id: String,
    /// Address of a server that speaks MCP over HTTP (Streamable HTTP).
    #[schemars(extend("x-level" = "basic"))]
    pub url: String,
    /// Access token, sent as `Authorization: Bearer`, or to a program in `token_env`. Kept
    /// in the secret store, never in the config.
    #[schemars(extend("x-level" = "basic"))]
    pub token: axon_kernel::Secret,
    /// Instead of an address: a program on this computer that speaks MCP on its standard
    /// input and output (desktops only).
    #[schemars(extend("x-level" = "advanced"))]
    pub command: String,
    #[schemars(extend("x-level" = "advanced"))]
    pub args: Vec<String>,
    /// The environment variable a program finds the token in.
    #[schemars(extend("x-level" = "advanced"))]
    pub token_env: String,
    /// Only these of its tools, by the server's names. Empty: all of them.
    #[schemars(extend("x-level" = "advanced"))]
    pub tools: Vec<String>,
    /// Off: kept in the settings, not used.
    #[schemars(extend("x-level" = "basic"))]
    pub enabled: bool,
}

impl Default for Server {
    fn default() -> Self {
        Server {
            id: String::new(),
            url: String::new(),
            token: axon_kernel::Secret,
            command: String::new(),
            args: Vec::new(),
            token_env: String::new(),
            tools: Vec::new(),
            enabled: true,
        }
    }
}

/// What is wrong with a server's settings, as a message id of `mcp.ftl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    BadId,
    NoWay,
    BothWays,
    BadUrl,
}

impl Problem {
    pub fn message(self) -> &'static str {
        match self {
            Problem::BadId => "mcp-bad-id",
            Problem::NoWay => "mcp-no-way",
            Problem::BothWays => "mcp-both-ways",
            Problem::BadUrl => "mcp-bad-url",
        }
    }
}

/// The longest server id: tool names stay short enough for every model provider.
pub const ID_CHARS: usize = 20;

impl Server {
    /// The secret field holding this server's token.
    pub fn secret_field(&self) -> String {
        format!("servers.{}.token", self.id)
    }

    /// The secret field holding the tokens of a sign-in (OAuth), as rmcp keeps them.
    pub fn oauth_field(&self) -> String {
        format!("servers.{}.oauth", self.id)
    }

    pub fn is_program(&self) -> bool {
        !self.command.trim().is_empty()
    }

    pub fn check(&self) -> Result<(), Problem> {
        let id_ok = !self.id.is_empty()
            && self.id.len() <= ID_CHARS
            && self.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !id_ok {
            return Err(Problem::BadId);
        }
        match (self.url.trim().is_empty(), self.is_program()) {
            (true, false) => Err(Problem::NoWay),
            (false, true) => Err(Problem::BothWays),
            (false, false) if !(self.url.starts_with("https://") || self.url.starts_with("http://")) => {
                Err(Problem::BadUrl)
            }
            _ => Ok(()),
        }
    }

    /// The furthest this server can take what it is given.
    pub fn egress(&self) -> Egress {
        if self.is_program() {
            // A program can send anything anywhere.
            return Egress::ThirdParty;
        }
        let host = self.url.split("://").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("");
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
}

impl McpConfig {
    /// The servers in use.
    pub fn enabled(&self) -> impl Iterator<Item = &Server> {
        self.servers.iter().filter(|s| s.enabled)
    }

    pub fn egress(&self) -> Egress {
        self.enabled().map(Server::egress).max().unwrap_or(Egress::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(url: &str) -> Server {
        Server { id: "x".into(), url: url.into(), ..Default::default() }
    }

    #[test]
    fn only_a_server_on_this_machine_keeps_data_here() {
        assert_eq!(at("http://localhost:8000/mcp").egress(), Egress::UserEndpoint);
        assert_eq!(at("http://127.0.0.1:8000/mcp").egress(), Egress::UserEndpoint);
        assert_eq!(at("http://[::1]:8000/mcp").egress(), Egress::UserEndpoint);
        assert_eq!(at("https://user@localhost/mcp").egress(), Egress::UserEndpoint);
        assert_eq!(at("https://mcp.example.com/mcp").egress(), Egress::ThirdParty);
        assert_eq!(at("https://localhost.example.com/").egress(), Egress::ThirdParty);
        let program = Server { id: "x".into(), command: "uvx".into(), ..Default::default() };
        assert_eq!(program.egress(), Egress::ThirdParty);
        let mut cfg = McpConfig::default();
        assert_eq!(cfg.egress(), Egress::None);
        cfg.servers = vec![at("http://localhost/mcp"), Server { enabled: false, ..at("https://far.example/") }];
        assert_eq!(cfg.egress(), Egress::UserEndpoint);
    }

    #[test]
    fn a_server_needs_a_short_plain_name_and_one_way_to_reach_it() {
        assert_eq!(at("https://a.example/mcp").check(), Ok(()));
        assert_eq!(Server { id: "Git Hub".into(), ..at("https://a/") }.check(), Err(Problem::BadId));
        assert_eq!(Server { id: "a".repeat(21), ..at("https://a/") }.check(), Err(Problem::BadId));
        assert_eq!(at("").check(), Err(Problem::NoWay));
        assert_eq!(at("ftp://a/").check(), Err(Problem::BadUrl));
        assert_eq!(Server { command: "npx".into(), ..at("https://a/") }.check(), Err(Problem::BothWays));
    }
}
