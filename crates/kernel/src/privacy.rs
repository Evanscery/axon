use crate::plugin::Egress;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where the user's data may go. The kernel enforces it when loading plugins: a plugin
/// whose data leaves further than the mode allows is not started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PrivacyMode {
    /// Third-party model providers are allowed.
    #[default]
    Cloud,
    /// Only endpoints the user runs (own inference server), and the device itself.
    SelfHosted,
    /// Nothing leaves the device.
    OnDevice,
}

impl PrivacyMode {
    pub fn allows(self, egress: Egress) -> bool {
        match self {
            PrivacyMode::Cloud => true,
            PrivacyMode::SelfHosted => egress <= Egress::UserEndpoint,
            PrivacyMode::OnDevice => egress <= Egress::Service,
        }
    }
}
