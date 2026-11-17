use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// One model service the wizard offers. See `presets.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preset {
    /// Name of the provider in the `models` entry's `providers`.
    pub id: String,
    /// Shown as is: a product name. Empty for the user's own server, which the UI names.
    pub label: String,
    /// Where the user gets a key.
    pub keys: String,
    pub main: String,
    pub light: String,
    /// `jev`, `model` or `local`.
    pub judge: String,
    #[serde(default)]
    pub jev_base_url: String,
    #[serde(default)]
    pub jev_model: String,
}

#[derive(Deserialize)]
struct File {
    provider: Vec<Preset>,
}

pub static PRESETS: LazyLock<Vec<Preset>> = LazyLock::new(|| {
    toml::from_str::<File>(include_str!("../presets.toml")).expect("presets.toml is part of the build").provider
});
