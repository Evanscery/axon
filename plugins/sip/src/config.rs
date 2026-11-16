use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SipConfig {
    /// Your phone service's server, e.g. `sip.example.net` or `sip.example.net:5060`.
    /// Empty: no phone line.
    #[schemars(extend("x-level" = "basic"))]
    pub server: String,
    /// The account's user name or number at that service.
    #[schemars(extend("x-level" = "basic"))]
    pub user: String,
    /// The account's password. Kept in the secret store, never in the config.
    #[schemars(extend("x-level" = "basic"))]
    pub password: axon_kernel::Secret,
    /// The language spoken on this line (`ja`, `zh-CN`, `en`…) when a call names none.
    /// Empty: the app's language.
    #[schemars(extend("x-level" = "basic"))]
    pub language: String,
    /// Let the assistant answer calls to this number: it says it is your assistant and
    /// takes a message. Off: calls ring out and are listed as missed.
    #[schemars(extend("x-level" = "basic"))]
    pub answer: bool,
    /// Ask before every call the assistant wants to make. Off: it calls right away.
    #[schemars(extend("x-level" = "basic"))]
    pub confirm: bool,
    /// Numbers that are never called, written as dialled. Emergency numbers by default:
    /// an assistant must not be the one talking to them.
    #[schemars(extend("x-level" = "advanced"))]
    pub blocked: Vec<String>,
    /// Hang up a call after this many minutes, whatever is being said.
    #[schemars(extend("x-level" = "advanced"))]
    pub max_minutes: u32,
    /// Give up on a call nobody picks up after this many seconds.
    #[schemars(extend("x-level" = "advanced"))]
    pub ring_seconds: u32,
    /// Let an incoming call ring this many seconds before the assistant answers.
    #[schemars(extend("x-level" = "advanced"))]
    pub answer_after_seconds: u32,
    /// Login name, when the service gives one that differs from the user name.
    #[schemars(extend("x-level" = "advanced"))]
    pub auth_user: String,
    /// Name shown to the people you call, where the network passes it on.
    #[schemars(extend("x-level" = "advanced"))]
    pub name: String,
    /// Send everything through this address (`host:port`) instead of the server's own.
    #[schemars(extend("x-level" = "advanced"))]
    pub proxy: String,
    /// Local port for signalling. 0: any free port.
    #[schemars(extend("x-level" = "advanced"))]
    pub port: u16,
    /// Local ports for audio, first and last. 0: any free port.
    #[schemars(extend("x-level" = "advanced"))]
    pub audio_port_first: u16,
    #[schemars(extend("x-level" = "advanced"))]
    pub audio_port_last: u16,
    /// Renew the registration this often, in seconds.
    #[schemars(extend("x-level" = "advanced"))]
    pub register_seconds: u32,
    /// After a call ends, wait this long for the last words of its transcript before
    /// handing it over, in milliseconds.
    #[schemars(extend("x-level" = "advanced"))]
    pub settle_ms: u64,
}

impl Default for SipConfig {
    fn default() -> Self {
        SipConfig {
            server: String::new(),
            user: String::new(),
            password: axon_kernel::Secret,
            language: String::new(),
            answer: true,
            confirm: true,
            blocked: ["110", "119", "118", "112", "911", "999", "120", "122", "000"]
                .map(String::from)
                .to_vec(),
            max_minutes: 15,
            ring_seconds: 45,
            answer_after_seconds: 2,
            auth_user: String::new(),
            name: String::new(),
            proxy: String::new(),
            port: 0,
            audio_port_first: 0,
            audio_port_last: 0,
            register_seconds: 300,
            settle_ms: 1500,
        }
    }
}

impl SipConfig {
    pub fn on(&self) -> bool {
        !self.server.trim().is_empty() && !self.user.trim().is_empty()
    }

    /// Host of the account's addresses: the server without its port.
    pub fn domain(&self) -> &str {
        let server = self.server.trim();
        match server.rsplit_once(':') {
            Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) && !host.contains(':') => host,
            _ => server,
        }
    }

    pub fn address(&self) -> String {
        format!("sip:{}@{}", self.user.trim(), self.domain())
    }
}

/// A number as dialled: digits, `+`, `*` and `#` only. Spaces, hyphens, dots and
/// brackets are how people write numbers, not part of them.
pub fn dialled(number: &str) -> String {
    number
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '.' | '(' | ')' | '\u{3000}' | '‐' | '－'))
        .map(|c| match c {
            // Full-width digits, as typed with a Japanese or Chinese keyboard.
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            '＋' => '+',
            other => other,
        })
        .collect()
}

/// A SIP address (`sip:someone@host`, `someone@host`) rather than a phone number.
pub fn is_address(number: &str) -> bool {
    number.contains('@')
}

/// Whether `number` can be dialled at all: a SIP address, or a phone number.
pub fn valid(number: &str) -> bool {
    if is_address(number) {
        let rest = number.strip_prefix("sip:").unwrap_or(number);
        return matches!(rest.split_once('@'), Some((user, host)) if !user.is_empty() && !host.is_empty())
            && !number.contains(char::is_whitespace);
    }
    let digits = number.strip_prefix('+').unwrap_or(number);
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit() || c == '*' || c == '#')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_compared_as_dialled() {
        assert_eq!(dialled("(03) 1234-5678"), "0312345678");
        assert_eq!(dialled("＋８１ 90‐1234‐5678"), "+819012345678");
        assert_eq!(dialled("1 1 0"), "110");
        assert!(valid("+819012345678") && valid("0312345678") && valid("sip:shop@example.net"));
        assert!(!valid("") && !valid("call mum") && !valid("@host") && !valid("+"));
    }

    #[test]
    fn the_account_address_leaves_the_port_out() {
        let cfg = SipConfig {
            server: "sip.example.net:5060".into(),
            user: "0501234567".into(),
            ..Default::default()
        };
        assert_eq!(cfg.address(), "sip:0501234567@sip.example.net");
        assert!(cfg.on() && !SipConfig::default().on());
    }
}
