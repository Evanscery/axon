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
//!
//! What the assistant learns about its own settings goes through the settings door
//! ([`door`]): it is written to the learned layer at once and takes effect when the
//! plugins are restarted, which the host does as soon as no run is in progress.

mod door;
mod presets;

pub use presets::{Preset, PRESETS};

use axon_kernel::config::{LAYER_DEFAULT, LAYER_EVOLVED, LAYER_PRESET, LAYER_USER};
use axon_kernel::secrets::secret_key;
use axon_kernel::{
    json, Error, FileSecrets, Kernel, Layer, LoadReport, PrivacyMode, Result, SecretStore, Subscription, Value,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{Mutex, Notify};
use tokio::time::Instant;

const DEFAULTS: &str = include_str!("../defaults.toml");

/// A program shipped with the app, next to its executable.
#[cfg(not(target_os = "android"))]
fn shipped(name: &str) -> Option<String> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    [dir.join(&file), dir.join("resources").join(&file)]
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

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

/// The layers and where they are kept. The host changes them for the user, the
/// settings door for the assistant.
pub(crate) struct Settings {
    dir: PathBuf,
    system_locale: Option<String>,
    layers: Mutex<Layers>,
    /// Config paths that may be learned, by plugin name.
    evolvable: OnceLock<BTreeMap<String, BTreeSet<String>>>,
    /// The learned layer changed: the plugins have to be restarted.
    learned: Notify,
}

impl Settings {
    /// The layers in the order they apply.
    fn stack(&self, layers: &Layers) -> Result<Vec<Layer>> {
        let mut default = Layer::from_toml(LAYER_DEFAULT, DEFAULTS)?;
        if let Some(locale) = &self.system_locale {
            default.set("kernel", &["locale"], Value::String(locale.clone()));
        }
        // Where the model files of the models inside the app are kept.
        let models = self.dir.join("models").to_string_lossy().into_owned();
        default.set("local", &["dir"], Value::String(models));
        // Where the speech program of calls lives, and the `uv` the installer brought.
        #[cfg(not(target_os = "android"))]
        {
            let dir = self.dir.join("voice").to_string_lossy().into_owned();
            default.set("voice", &["dir"], Value::String(dir));
            if let Some(uv) = shipped("uv") {
                default.set("voice", &["uv"], Value::String(uv));
            }
        }
        Ok(vec![default, layers.preset.clone(), layers.evolved.clone(), layers.user.clone()])
    }
}

pub struct Host {
    kernel: Arc<Kernel>,
    settings: Arc<Settings>,
    /// Restarts the plugins after the assistant learned a setting.
    relearn: tokio::task::JoinHandle<()>,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.relearn.abort();
    }
}

/// How long nothing may happen before learned settings are put to use: the plugins are
/// restarted only when no run has been in progress for this long.
const SETTLE: Duration = Duration::from_secs(2);
/// Learned settings are put to use after this long even if runs never pause.
const SETTLE_AT_MOST: Duration = Duration::from_secs(600);

/// Waits for the learned layer to change, then for a quiet moment, then restarts.
async fn relearn(kernel: Arc<Kernel>, settings: Arc<Settings>) {
    let mut events = kernel.subscribe("*");
    let mut active: BTreeSet<String> = BTreeSet::new();
    // When to restart, and when to stop waiting for a quiet moment.
    let mut due: Option<(Instant, Instant)> = None;
    loop {
        let timer = async move {
            match due {
                Some((at, _)) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = settings.learned.notified() => {
                let now = Instant::now();
                due = Some((now + SETTLE, due.map_or(now + SETTLE_AT_MOST, |(_, last)| last)));
            }
            event = events.recv() => {
                let Some(event) = event else { return };
                let run = event.payload.get("run").and_then(Value::as_str).unwrap_or_default();
                match event.topic.as_str() {
                    axon_contracts::agent::TOPIC_STARTED => { active.insert(run.to_string()); }
                    axon_contracts::agent::TOPIC_FINISHED => { active.remove(run); }
                    // Whatever was running did not survive a restart.
                    "kernel.started" => active.clear(),
                    "kernel.reloaded" if event.payload["restarted"].as_array().is_some_and(|r| r.iter().any(|id| id == "agent")) => {
                        active.clear()
                    }
                    _ => {}
                }
            }
            _ = timer => {
                let Some((_, last)) = due else { continue };
                let now = Instant::now();
                if !active.is_empty() && now < last {
                    due = Some((now + SETTLE, last));
                    continue;
                }
                due = None;
                let layers = settings.layers.lock().await;
                let restarted = match settings.stack(&layers) {
                    Ok(stack) => kernel.restart(&stack).await.map(|_| ()),
                    Err(e) => Err(e),
                };
                if let Err(e) = restarted {
                    tracing::warn!("learned settings could not be put to use: {e}");
                }
            }
        }
    }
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
fn kernel(store: axon_kernel::Store, secrets: Arc<dyn SecretStore>, settings: Arc<Settings>) -> Result<Kernel> {
    let builder = Kernel::builder()
        .store(store)
        .secrets(secrets)
        .plugin(move || door::Door(settings.clone()))
        .plugin(axon_models::Models::default)
        .plugin(axon_models_local::Local::default)
        .plugin(axon_judge::Judge::default)
        .plugin(axon_context::Context::default)
        .plugin(axon_memory::Memory::default)
        .plugin(axon_skills::Skills::default)
        .plugin(axon_notify::Notify::default)
        .plugin(axon_agent::Agent::default)
        .plugin(axon_scheduler::Scheduler::default)
        .plugin(axon_wake::Wake::default)
        .plugin(axon_mail_imap::MailImap::default)
        .plugin(axon_reflect::Reflect::default)
        .plugin(axon_sip::Sip::default)
        .plugin(axon_call_pipecat::Voice::default)
        .plugin(axon_audio_device::AudioDevice::default)
        .plugin(axon_notify_push::NotifyNtfy::default)
        .plugin(axon_notify_push::NotifyTelegram::default)
        .plugin(axon_script_host::ScriptHost::default)
        .plugin(axon_sync::Sync::default)
        .plugin(axon_external_agent::ExternalAgent::default)
        .plugin(axon_mcp_client::McpClient::default);
    builder.build()
}

impl Host {
    pub async fn open(options: Options) -> Result<Host> {
        std::fs::create_dir_all(&options.dir)?;
        let secrets: Arc<dyn SecretStore> = match options.secrets {
            Some(s) => s,
            None => Arc::new(FileSecrets::new(options.dir.join("secrets.json"))),
        };
        let store = axon_kernel::Store::open(options.dir.join("axon.db"))?;
        let settings = Arc::new(Settings {
            layers: Mutex::new(Layers {
                preset: read_layer(&options.dir, LAYER_PRESET)?,
                evolved: read_layer(&options.dir, LAYER_EVOLVED)?,
                user: read_layer(&options.dir, LAYER_USER)?,
            }),
            dir: options.dir,
            system_locale: options.locale,
            evolvable: OnceLock::new(),
            learned: Notify::new(),
        });
        let kernel = Arc::new(kernel(store, secrets, settings.clone())?);
        let learnable = kernel
            .manifests()
            .into_iter()
            .map(|m| (m.name, axon_kernel::kernel::evolvable_paths(&m.config_schema)))
            .collect();
        let _ = settings.evolvable.set(learnable);
        {
            let layers = settings.layers.lock().await;
            kernel.start(&settings.stack(&layers)?).await?;
        }
        let relearn = tokio::spawn(relearn(kernel.clone(), settings.clone()));
        Ok(Host { kernel, settings, relearn })
    }

    pub fn kernel(&self) -> &Kernel {
        &self.kernel
    }

    /// Events from every plugin: `*`, `agent.run.*`, or one topic.
    pub fn subscribe(&self, pattern: &str) -> Subscription {
        self.kernel.subscribe(pattern)
    }

    pub async fn close(&self) {
        self.relearn.abort();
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

    /// Puts the layers to use; `touched` are the entries whose secrets changed.
    async fn restart(&self, layers: &Layers, touched: BTreeSet<String>) -> Result<Value> {
        self.kernel.reload(&self.settings.stack(layers)?, &touched).await?;
        Ok(serde_json::to_value(self.state())?)
    }

    async fn apply(&self, p: Apply) -> Result<Value> {
        let mut layers = self.settings.layers.lock().await;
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
        axon_kernel::compose(&self.settings.stack(&candidate)?)?;
        if !p.changes.is_empty() {
            write_layer(&self.settings.dir, &candidate.user)?;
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
        self.restart(&layers, p.secrets.iter().map(|s| s.id.clone()).collect()).await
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

        let mut layers = self.settings.layers.lock().await;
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
        if preset.judge == "local" {
            layer.set("judge", &["backend"], json!("local"));
            layer.set("judge", &["model"], json!(light));
        }
        if preset.judge == "jev" {
            layer.set("judge", &["backend"], json!("jev"));
            layer.set("judge", &["base_url"], json!(preset.jev_base_url));
            layer.set("judge", &["model"], json!(preset.jev_model));
            if !key.is_empty() {
                self.kernel.secrets().set(&secret_key("judge", "api_key"), key)?;
            }
        }
        write_layer(&self.settings.dir, &layer)?;
        layers.preset = layer;
        self.restart(&layers, BTreeSet::from(["models".to_string(), "judge".to_string()])).await
    }
}
