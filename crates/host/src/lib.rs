//! The assembled assistant. A shell (the Tauri app, the dev server, a test) opens a
//! [`Host`] on a data directory and talks to it through [`Host::call`] and
//! [`Host::subscribe`]; it needs nothing else. The same calls go over Tauri IPC on a
//! device and over HTTP in the browser, so the UI is written once.
//!
//! Calls (`method`, `params` → result), all JSON:
//!
//! - `state` → [`State`]: language, privacy mode, every plugin with its status, config,
//!   config schema and which of its secrets are set.
//! - `invoke` `{capability, arguments}` → whatever the capability returns. The caller is
//!   `ui`: the user acting through the interface.
//! - `apply` `{changes, secrets}` → `State`. Changes the user's settings and restarts the
//!   plugins. `changes`: `{id, path, value}` sets, `{id, path}` goes back to the default,
//!   `{id, disabled}` turns a plugin off or on. `secrets`: `{id, field, value}`; an empty
//!   value deletes.
//! - `setup` `{provider, api_key, base_url?, main?, light?}` → `State`. The wizard's one
//!   step: picks the models for every role from the preset of that provider.
//! - `presets` → the providers the wizard offers.

mod presets;

pub use presets::{Preset, PRESETS};

use axon_kernel::config::{LAYER_DEFAULT, LAYER_EVOLVED, LAYER_PRESET, LAYER_USER};
use axon_kernel::secrets::secret_key;
use axon_kernel::{
    json, Error, FileSecrets, Kernel, Layer, LoadReport, PrivacyMode, Result, SecretStore, Subscription, Value,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;

const DEFAULTS: &str = include_str!("../defaults.toml");

/// Who the kernel sees when the user acts through the interface.
pub const UI: &str = "ui";

pub struct Options {
    /// Where settings, the database and (unless `secrets` is given) the keys are kept.
    pub dir: PathBuf,
    /// The platform's key store. Without one, a file in `dir` readable only by the user.
    pub secrets: Option<Arc<dyn SecretStore>>,
    /// The system's language, used until the user chooses one.
    pub locale: Option<String>,
}

impl Options {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Options { dir: dir.into(), secrets: None, locale: None }
    }
}

struct Layers {
    preset: Layer,
    evolved: Layer,
    user: Layer,
}

pub struct Host {
    kernel: Kernel,
    dir: PathBuf,
    system_locale: Option<String>,
    layers: Mutex<Layers>,
}

#[derive(Debug, Clone, Serialize)]
pub struct State {
    pub locale: String,
    pub locales: Vec<String>,
    pub privacy: PrivacyMode,
    /// Whether a model service has been chosen: false sends the UI to the wizard.
    pub ready: bool,
    pub plugins: Vec<PluginState>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginState {
    #[serde(flatten)]
    pub report: LoadReport,
    pub config: Value,
    /// Which layer each config leaf came from (`default`, `preset`, `evolved`, `user`).
    pub origin: BTreeMap<String, String>,
    pub schema: Value,
    /// Fields of this entry that have a value in the secret store. Never the values.
    pub secrets: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Change {
    id: String,
    #[serde(default)]
    path: Vec<String>,
    #[serde(default)]
    value: Option<Value>,
    /// `Some(Some(_))` sets it, `Some(None)` (an explicit null) hands it back to the
    /// lower layers.
    #[serde(default, deserialize_with = "explicit")]
    disabled: Option<Option<bool>>,
}

fn explicit<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Option<bool>>, D::Error> {
    Option::<bool>::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize)]
struct SecretChange {
    id: String,
    field: String,
    #[serde(default)]
    value: String,
}

#[derive(Debug, Default, Deserialize)]
struct Apply {
    #[serde(default)]
    changes: Vec<Change>,
    #[serde(default)]
    secrets: Vec<SecretChange>,
}

#[derive(Debug, Deserialize)]
struct Invoke {
    capability: String,
    #[serde(default)]
    arguments: Value,
}

#[derive(Debug, Deserialize)]
struct Setup {
    provider: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    main: Option<String>,
    #[serde(default)]
    light: Option<String>,
}

fn bad(method: &str, e: impl std::fmt::Display) -> Error {
    Error::InvalidArgs { capability: method.into(), message: e.to_string() }
}

fn read_layer(dir: &Path, name: &str) -> Result<Layer> {
    match std::fs::read_to_string(dir.join(format!("{name}.toml"))) {
        Ok(text) => Layer::from_toml(name, &text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Layer::new(name)),
        Err(e) => Err(e.into()),
    }
}

/// Written beside the old file and moved over it, so a crash leaves one of the two.
fn write_layer(dir: &Path, layer: &Layer) -> Result<()> {
    let path = dir.join(format!("{}.toml", layer.name));
    let tmp = dir.join(format!("{}.toml.new", layer.name));
    std::fs::write(&tmp, layer.to_toml()?)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Every plugin that exists. Which of them run is the layers' business.
fn kernel(store: axon_kernel::Store, secrets: Arc<dyn SecretStore>) -> Result<Kernel> {
    Kernel::builder()
        .store(store)
        .secrets(secrets)
        .plugin(axon_models::Models::default)
        .plugin(axon_judge::Judge::default)
        .plugin(axon_context::Context::default)
        .plugin(axon_memory::Memory::default)
        .plugin(axon_notify::Notify::default)
        .plugin(axon_agent::Agent::default)
        .plugin(axon_scheduler::Scheduler::default)
        .plugin(axon_wake::Wake::default)
        .plugin(axon_mail_imap::MailImap::default)
        .build()
}

impl Host {
    pub async fn open(options: Options) -> Result<Host> {
        std::fs::create_dir_all(&options.dir)?;
        let secrets: Arc<dyn SecretStore> = match options.secrets {
            Some(s) => s,
            None => Arc::new(FileSecrets::new(options.dir.join("secrets.json"))),
        };
        let store = axon_kernel::Store::open(options.dir.join("axon.db"))?;
        let host = Host {
            kernel: kernel(store, secrets)?,
            layers: Mutex::new(Layers {
                preset: read_layer(&options.dir, LAYER_PRESET)?,
                evolved: read_layer(&options.dir, LAYER_EVOLVED)?,
                user: read_layer(&options.dir, LAYER_USER)?,
            }),
            dir: options.dir,
            system_locale: options.locale,
        };
        let layers = host.layers.lock().await;
        host.kernel.start(&host.stack(&layers)?).await?;
        drop(layers);
        Ok(host)
    }

    /// The layers in the order they apply.
    fn stack(&self, layers: &Layers) -> Result<Vec<Layer>> {
        let mut default = Layer::from_toml(LAYER_DEFAULT, DEFAULTS)?;
        if let Some(locale) = &self.system_locale {
            default.set("kernel", &["locale"], Value::String(locale.clone()));
        }
        Ok(vec![default, layers.preset.clone(), layers.evolved.clone(), layers.user.clone()])
    }

    pub fn kernel(&self) -> &Kernel {
        &self.kernel
    }

    /// Events from every plugin: `*`, `agent.run.*`, or one topic.
    pub fn subscribe(&self, pattern: &str) -> Subscription {
        self.kernel.subscribe(pattern)
    }

    pub async fn close(&self) {
        self.kernel.stop().await;
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let params = if params.is_null() { json!({}) } else { params };
        match method {
            "state" => Ok(serde_json::to_value(self.state())?),
            "presets" => Ok(serde_json::to_value(&*PRESETS)?),
            "invoke" => {
                let p: Invoke = serde_json::from_value(params).map_err(|e| bad(method, e))?;
                self.kernel.invoke(&p.capability, p.arguments, UI).await
            }
            "apply" => {
                let p: Apply = serde_json::from_value(params).map_err(|e| bad(method, e))?;
                self.apply(p).await
            }
            "setup" => {
                let p: Setup = serde_json::from_value(params).map_err(|e| bad(method, e))?;
                self.setup(p).await
            }
            other => Err(bad(other, "no such method")),
        }
    }

    pub fn state(&self) -> State {
        let config = self.kernel.config();
        let manifests = self.kernel.manifests();
        let reports = self.kernel.reports();
        let keys = self.kernel.secrets().keys().unwrap_or_default();
        let resolved = self.kernel.resolved();
        let ready = resolved
            .iter()
            .find(|r| r.id == "models")
            .and_then(|r| r.config.pointer("/models/chat/provider"))
            .is_some();
        let plugins = resolved
            .into_iter()
            .filter(|r| r.id != "kernel")
            .map(|r| {
                let prefix = format!("{}/", r.id);
                PluginState {
                    report: reports.iter().find(|p| p.id == r.id).cloned().unwrap_or_else(|| LoadReport {
                        id: r.id.clone(),
                        name: r.name.clone(),
                        status: axon_kernel::LoadStatus::Disabled,
                        missing: Vec::new(),
                        egress: None,
                    }),
                    schema: manifests.iter().find(|m| m.name == r.name).map(|m| m.config_schema.clone()).unwrap_or(Value::Null),
                    secrets: keys.iter().filter_map(|k| k.strip_prefix(&prefix)).map(String::from).collect(),
                    config: r.config,
                    origin: r.origin,
                }
            })
            .collect();
        State {
            locale: self.kernel.i18n().locale(),
            locales: self.kernel.i18n().locales(),
            privacy: config.privacy,
            ready,
            plugins,
        }
    }

    async fn restart(&self, layers: &Layers) -> Result<Value> {
        self.kernel.restart(&self.stack(layers)?).await?;
        Ok(serde_json::to_value(self.state())?)
    }

    async fn apply(&self, p: Apply) -> Result<Value> {
        let mut layers = self.layers.lock().await;
        // On a copy first: a set of changes that does not compose changes nothing.
        let mut user = layers.user.clone();
        for c in &p.changes {
            let path: Vec<&str> = c.path.iter().map(String::as_str).collect();
            if let Some(disabled) = c.disabled {
                user.set_disabled(&c.id, disabled);
            }
            match (&c.value, path.is_empty()) {
                (Some(v), false) => user.set(&c.id, &path, v.clone()),
                (None, false) => {
                    user.unset(&c.id, &path);
                }
                (Some(_), true) => return Err(bad("apply", format!("{}: a value needs a path", c.id))),
                (None, true) => {}
            }
        }
        let candidate = Layers { preset: layers.preset.clone(), evolved: layers.evolved.clone(), user };
        axon_kernel::compose(&self.stack(&candidate)?)?;
        if !p.changes.is_empty() {
            write_layer(&self.dir, &candidate.user)?;
        }
        for s in &p.secrets {
            let key = secret_key(&s.id, &s.field);
            if s.value.is_empty() {
                self.kernel.secrets().delete(&key)?;
            } else {
                self.kernel.secrets().set(&key, &s.value)?;
            }
        }
        *layers = candidate;
        self.restart(&layers).await
    }

    async fn setup(&self, p: Setup) -> Result<Value> {
        let preset = PRESETS
            .iter()
            .find(|x| x.id == p.provider)
            .ok_or_else(|| bad("setup", format!("no preset for provider {:?}", p.provider)))?;
        let pick = |given: &Option<String>, default: &str| {
            given.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(default).to_string()
        };
        let main = pick(&p.main, &preset.main);
        let light = pick(&p.light, if preset.light.is_empty() { &main } else { &preset.light });
        if main.is_empty() {
            return Err(bad("setup", "which model? `main` is required for this provider"));
        }

        let mut layers = self.layers.lock().await;
        let mut layer = Layer::new(LAYER_PRESET);
        for (role, model) in [("chat", &main), ("wake", &main), ("reflect", &main), ("compact", &light), ("judge", &light)] {
            layer.set("models", &["models", role], json!({ "provider": preset.id, "model": model }));
        }
        if let Some(url) = p.base_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            layer.set("models", &["providers", &preset.id, "base_url"], json!(url));
        }
        let key = p.api_key.trim();
        if !key.is_empty() {
            self.kernel.secrets().set(&secret_key("models", &format!("providers.{}.api_key", preset.id)), key)?;
        }
        if preset.judge == "jev" {
            layer.set("judge", &["backend"], json!("jev"));
            layer.set("judge", &["base_url"], json!(preset.jev_base_url));
            layer.set("judge", &["model"], json!(preset.jev_model));
            if !key.is_empty() {
                self.kernel.secrets().set(&secret_key("judge", "api_key"), key)?;
            }
        }
        write_layer(&self.dir, &layer)?;
        layers.preset = layer;
        self.restart(&layers).await
    }
}
