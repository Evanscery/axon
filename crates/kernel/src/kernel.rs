use crate::bus::{Bus, Subscription};
use crate::capability::{CallCx, CapSpec, Capabilities};
use crate::config::{compose, Layer, Resolved, LAYER_EVOLVED};
use crate::envelope::Event;
use crate::error::{Error, Result};
use crate::i18n::I18n;
use crate::plugin::{Ctx, Egress, Manifest, Plugin};
use crate::privacy::PrivacyMode;
use crate::registry::Registry;
use crate::secrets::{MemorySecrets, SecretStore};
use crate::store::Store;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};

/// Id and name of the entry that configures the kernel itself.
pub const KERNEL_ENTRY: &str = "kernel";

/// How [`Kernel::dropped_evolved`] says a plugin runs without what it learned.
const SET_ASIDE: &str = " learned settings set aside";

pub type Factory = Arc<dyn Fn() -> Arc<dyn Plugin> + Send + Sync>;

/// The kernel's own settings, read from the `kernel` entry like any plugin's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KernelConfig {
    #[serde(default)]
    pub privacy: PrivacyMode,
    /// UI and notification language, e.g. `zh-CN`, `en`, `ja`.
    #[serde(default)]
    pub locale: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum LoadStatus {
    Started,
    Disabled,
    /// Not started on purpose. `why` is `privacy` or `contract`.
    Refused { why: String, detail: String },
    Failed { error: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LoadReport {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub status: LoadStatus,
    /// Capabilities it requires that nothing provides.
    pub missing: Vec<String>,
    pub egress: Option<Egress>,
}

pub struct KernelBuilder {
    factories: BTreeMap<String, Factory>,
    store: Option<Store>,
    registry: Registry,
    i18n: Arc<I18n>,
    secrets: Arc<dyn SecretStore>,
}

impl Default for KernelBuilder {
    fn default() -> Self {
        KernelBuilder {
            factories: BTreeMap::new(),
            store: None,
            registry: Registry::builtin(),
            i18n: Arc::new(I18n::default()),
            secrets: Arc::new(MemorySecrets::default()),
        }
    }
}

impl KernelBuilder {
    /// Makes a plugin available under its manifest name. It runs only if a config entry
    /// asks for it.
    pub fn plugin<P, F>(mut self, make: F) -> Self
    where
        P: Plugin + 'static,
        F: Fn() -> P + Send + Sync + 'static,
    {
        let name = make().manifest().name;
        self.factories
            .insert(name, Arc::new(move || Arc::new(make()) as Arc<dyn Plugin>));
        self
    }

    pub fn store(mut self, store: Store) -> Self {
        self.store = Some(store);
        self
    }

    pub fn registry(mut self, registry: Registry) -> Self {
        self.registry = registry;
        self
    }

    pub fn i18n(mut self, i18n: Arc<I18n>) -> Self {
        self.i18n = i18n;
        self
    }

    pub fn secrets(mut self, secrets: Arc<dyn SecretStore>) -> Self {
        self.secrets = secrets;
        self
    }

    pub fn build(self) -> Result<Kernel> {
        let store = match self.store {
            Some(s) => s,
            None => Store::memory()?,
        };
        Ok(Kernel {
            bus: Bus::default(),
            caps: Arc::new(Capabilities::default()),
            streams: Arc::new(crate::stream::Streams::default()),
            store,
            i18n: self.i18n,
            secrets: self.secrets,
            registry: self.registry,
            factories: self.factories,
            running: tokio::sync::Mutex::new(Vec::new()),
            state: RwLock::new(State::default()),
        })
    }
}

#[derive(Default)]
struct State {
    config: KernelConfig,
    resolved: Vec<Resolved>,
    reports: Vec<LoadReport>,
    dropped: Vec<String>,
}

pub struct Kernel {
    bus: Bus,
    caps: Arc<Capabilities>,
    streams: Arc<crate::stream::Streams>,
    store: Store,
    i18n: Arc<I18n>,
    secrets: Arc<dyn SecretStore>,
    registry: Registry,
    factories: BTreeMap<String, Factory>,
    running: tokio::sync::Mutex<Vec<(String, Arc<dyn Plugin>)>>,
    state: RwLock<State>,
}

impl Kernel {
    pub fn builder() -> KernelBuilder {
        KernelBuilder::default()
    }

    /// Composes the layers and starts every enabled entry, in order. A plugin that cannot
    /// start never stops the others: the outcome of each is in the returned reports.
    pub async fn start(&self, layers: &[Layer]) -> Result<Vec<LoadReport>> {
        let mut running = self.running.lock().await;
        if !running.is_empty() {
            return Err(Error::Config("the kernel is already started".into()));
        }

        let (layers, mut dropped) = self.bound_evolved(layers)?;
        let mut resolved = compose(&layers)?;

        let config = match resolved.iter().position(|r| r.id == KERNEL_ENTRY) {
            Some(i) => {
                let entry = resolved.remove(i);
                serde_json::from_value::<KernelConfig>(entry.config)
                    .map_err(|e| Error::Config(format!("kernel: {e}")))?
            }
            None => KernelConfig::default(),
        };
        if let Some(locale) = &config.locale {
            self.i18n.set_locale(locale);
        }

        let mut reports = Vec::new();
        for i in 0..resolved.len() {
            let (report, plain) = self.start_entry(&resolved[i], &config, &layers, &mut running, &mut dropped).await;
            if let Some(plain) = plain {
                resolved[i] = plain;
            }
            reports.push(report);
        }

        self.find_missing(&mut reports);

        {
            let mut state = self.state.write().unwrap();
            state.config = config;
            state.resolved = resolved;
            state.reports = reports.clone();
            state.dropped = dropped;
        }
        self.bus.publish(Event::new(
            "kernel.started",
            KERNEL_ENTRY,
            json!({ "plugins": reports }),
        ));
        Ok(reports)
    }

    /// Stops plugins in reverse order of starting.
    pub async fn stop(&self) {
        let mut running = self.running.lock().await;
        while let Some((id, plugin)) = running.pop() {
            if let Err(e) = plugin.stop().await {
                tracing::warn!(plugin = %id, error = %e, "plugin did not stop cleanly");
            }
            self.caps.unregister_owner(&id);
        }
        self.bus
            .publish(Event::new("kernel.stopped", KERNEL_ENTRY, Value::Null));
    }

    /// Puts new layers to use. Only the plugins whose entry changed (config, name,
    /// enabled), and those in `touched` (their secrets changed), are stopped and started
    /// again; the rest keep running, with their calls, connections and sessions. A new
    /// language needs no restart. A new privacy mode changes what may run at all: then
    /// everything starts again.
    pub async fn reload(&self, layers: &[Layer], touched: &BTreeSet<String>) -> Result<Vec<LoadReport>> {
        let mut running = self.running.lock().await;
        if running.is_empty() {
            drop(running);
            return self.start(layers).await;
        }
        let (bounded, mut dropped) = self.bound_evolved(layers)?;
        let mut resolved = compose(&bounded)?;
        let config = match resolved.iter().position(|r| r.id == KERNEL_ENTRY) {
            Some(i) => serde_json::from_value::<KernelConfig>(resolved.remove(i).config)
                .map_err(|e| Error::Config(format!("kernel: {e}")))?,
            None => KernelConfig::default(),
        };
        let (old, old_reports, old_privacy) = {
            let state = self.state.read().unwrap();
            (state.resolved.clone(), state.reports.clone(), state.config.privacy)
        };
        if config.privacy != old_privacy {
            drop(running);
            self.stop().await;
            return self.start(layers).await;
        }
        if let Some(locale) = &config.locale {
            self.i18n.set_locale(locale);
        }

        let same = |r: &Resolved| {
            !touched.contains(&r.id)
                && old.iter().any(|o| o.id == r.id && o.name == r.name && o.disabled == r.disabled && o.config == r.config)
        };
        let changed: BTreeSet<String> = old
            .iter()
            .filter(|o| !resolved.iter().any(|r| r.id == o.id))
            .map(|o| o.id.clone())
            .chain(resolved.iter().filter(|r| !same(r)).map(|r| r.id.clone()))
            .collect();

        // Stop the changed ones, last started first.
        let mut i = running.len();
        while i > 0 {
            i -= 1;
            if changed.contains(&running[i].0) {
                let (id, plugin) = running.remove(i);
                if let Err(e) = plugin.stop().await {
                    tracing::warn!(plugin = %id, error = %e, "plugin did not stop cleanly");
                }
                self.caps.unregister_owner(&id);
            }
        }
        // A plugin that keeps running keeps the note that its learned settings were set aside.
        let set_aside = |d: &String| d.contains(SET_ASIDE) && d.split(':').next().is_some_and(|id| !changed.contains(id));
        dropped.extend(self.state.read().unwrap().dropped.iter().filter(|d| set_aside(d)).cloned());

        let mut reports = Vec::new();
        for i in 0..resolved.len() {
            if !changed.contains(&resolved[i].id) {
                if let Some(r) = old_reports.iter().find(|r| r.id == resolved[i].id) {
                    reports.push(r.clone());
                    continue;
                }
            }
            let (report, plain) = self.start_entry(&resolved[i], &config, &bounded, &mut running, &mut dropped).await;
            if let Some(plain) = plain {
                resolved[i] = plain;
            }
            reports.push(report);
        }
        self.find_missing(&mut reports);
        {
            let mut state = self.state.write().unwrap();
            state.config = config;
            state.resolved = resolved;
            state.reports = reports.clone();
            state.dropped = dropped;
        }
        self.bus.publish(Event::new(
            "kernel.reloaded",
            KERNEL_ENTRY,
            json!({ "restarted": changed, "plugins": reports }),
        ));
        Ok(reports)
    }

    /// Puts new layers to use; see [`Kernel::reload`].
    pub async fn restart(&self, layers: &[Layer]) -> Result<Vec<LoadReport>> {
        self.reload(layers, &BTreeSet::new()).await
    }

    /// Lists for each started plugin what it requires and nothing provides.
    fn find_missing(&self, reports: &mut [LoadReport]) {
        for report in reports.iter_mut() {
            report.missing.clear();
            if report.status != LoadStatus::Started {
                continue;
            }
            if let Some(factory) = self.factories.get(&report.name) {
                report.missing = factory()
                    .manifest()
                    .requires
                    .into_iter()
                    .filter(|c| !self.caps.has(c))
                    .collect();
            }
        }
    }

    /// Starts one entry. Returns its report, and the entry as it ran when its learned
    /// settings had to be set aside.
    async fn start_entry(
        &self,
        entry: &Resolved,
        config: &KernelConfig,
        layers: &[Layer],
        running: &mut Vec<(String, Arc<dyn Plugin>)>,
        dropped: &mut Vec<String>,
    ) -> (LoadReport, Option<Resolved>) {
        let mut plain_entry = None;
        let mut report = LoadReport {
            id: entry.id.clone(),
            name: entry.name.clone(),
            status: LoadStatus::Disabled,
            missing: Vec::new(),
            egress: None,
        };
        if entry.disabled {
            return (report, None);
        }
        let Some(factory) = self.factories.get(&entry.name) else {
            report.status = LoadStatus::Failed {
                error: format!("no plugin named {} in this build", entry.name),
            };
            return (report, None);
        };
        let plugin = factory();
        let manifest = plugin.manifest();

        let problems = self.registry.check_manifest(&manifest);
        if !problems.is_empty() {
            report.status = LoadStatus::Refused {
                why: "contract".into(),
                detail: problems.join("; "),
            };
            return (report, None);
        }

        let egress = plugin.egress(&entry.config).min(manifest.egress);
        report.egress = Some(egress);
        if !config.privacy.allows(egress) {
            report.status = LoadStatus::Refused {
                why: "privacy".into(),
                detail: format!(
                    "{} sends data to {egress:?}; the privacy mode is {:?}",
                    entry.name, config.privacy
                ),
            };
            return (report, None);
        }

        let manifest = Arc::new(manifest);
        let ctx = |cfg: &Value| Ctx {
            id: entry.id.clone(),
            config: cfg.clone(),
            privacy: config.privacy,
            store: self.store.clone(),
            i18n: self.i18n.clone(),
            secrets: self.secrets.clone(),
            manifest: manifest.clone(),
            bus: self.bus.clone(),
            caps: self.caps.clone(),
            streams: self.streams.clone(),
        };
        match plugin.start(ctx(&entry.config)).await {
            Ok(()) => {
                report.status = LoadStatus::Started;
                running.push((entry.id.clone(), plugin));
            }
            Err(e) => {
                self.caps.unregister_owner(&entry.id);
                report.status = LoadStatus::Failed {
                    error: e.to_string(),
                };
                // What the assistant taught itself must never stop a plugin from
                // running: start it once more as if nothing had been learned.
                let unlearned = entry
                    .origin
                    .values()
                    .any(|layer| layer == LAYER_EVOLVED)
                    .then(|| layers.iter().filter(|l| l.name != LAYER_EVOLVED).cloned().collect::<Vec<_>>())
                    .and_then(|plain| compose(&plain).ok())
                    .and_then(|plain| plain.into_iter().find(|r| r.id == entry.id));
                if let Some(plain) = unlearned {
                    let plugin = factory();
                    match plugin.start(ctx(&plain.config)).await {
                        Ok(()) => {
                            dropped.push(format!("{}:{SET_ASIDE}: {e}", entry.id));
                            report.status = LoadStatus::Started;
                            running.push((entry.id.clone(), plugin));
                            plain_entry = Some(plain);
                        }
                        Err(_) => self.caps.unregister_owner(&entry.id),
                    }
                }
            }
        }
        (report, plain_entry)
    }

    /// The evolved layer holds what the assistant taught itself, so it is held to bounds:
    /// it may only set config fields whose schema says `x-evolvable: true`. It can never
    /// touch the kernel entry (privacy mode), add, enable or disable a plugin. Anything
    /// else in it is dropped here and listed in [`Kernel::dropped_evolved`].
    fn bound_evolved(&self, layers: &[Layer]) -> Result<(Vec<Layer>, Vec<String>)> {
        let mut out = Vec::with_capacity(layers.len());
        let mut dropped = Vec::new();
        for (i, layer) in layers.iter().enumerate() {
            if layer.name != LAYER_EVOLVED {
                out.push(layer.clone());
                continue;
            }
            let names: BTreeMap<String, String> = compose(&layers[..i])?
                .into_iter()
                .map(|r| (r.id, r.name))
                .collect();
            let mut bounded = Layer::new(LAYER_EVOLVED);
            for entry in &layer.entries {
                if entry.id == KERNEL_ENTRY {
                    dropped.push(format!("{KERNEL_ENTRY}: the kernel entry cannot be learned"));
                    continue;
                }
                let Some(name) = names.get(&entry.id) else {
                    dropped.push(format!("{}: not a plugin an earlier layer declares", entry.id));
                    continue;
                };
                if entry.name.is_some() || entry.disabled.is_some() {
                    dropped.push(format!("{}: name / disabled cannot be learned", entry.id));
                }
                let allowed = self
                    .factories
                    .get(name)
                    .map(|f| evolvable_paths(&f().manifest().config_schema))
                    .unwrap_or_default();
                let mut kept = serde_json::Map::new();
                if let Some(Value::Object(cfg)) = &entry.config {
                    keep_allowed(cfg, &[], &allowed, &mut kept, &entry.id, &mut dropped);
                }
                if !kept.is_empty() {
                    bounded.entries.push(crate::config::Entry {
                        id: entry.id.clone(),
                        name: None,
                        disabled: None,
                        config: Some(Value::Object(kept)),
                    });
                }
            }
            out.push(bounded);
        }
        Ok((out, dropped))
    }

    pub fn bus(&self) -> &Bus {
        &self.bus
    }

    pub fn subscribe(&self, pattern: &str) -> Subscription {
        self.bus.subscribe(pattern)
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn i18n(&self) -> &Arc<I18n> {
        &self.i18n
    }

    pub fn secrets(&self) -> &Arc<dyn SecretStore> {
        &self.secrets
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn config(&self) -> KernelConfig {
        self.state.read().unwrap().config.clone()
    }

    /// Composed entries (without the kernel entry), as started.
    pub fn resolved(&self) -> Vec<Resolved> {
        self.state.read().unwrap().resolved.clone()
    }

    pub fn reports(&self) -> Vec<LoadReport> {
        self.state.read().unwrap().reports.clone()
    }

    /// What was removed from the evolved layer for being out of bounds.
    pub fn dropped_evolved(&self) -> Vec<String> {
        self.state.read().unwrap().dropped.clone()
    }

    /// Manifests of every plugin in this build, running or not. The settings page is
    /// generated from their config schemas.
    pub fn manifests(&self) -> Vec<Manifest> {
        self.factories.values().map(|f| f().manifest()).collect()
    }

    pub fn capabilities(&self) -> Vec<(String, CapSpec)> {
        self.caps.list()
    }

    /// A capability call from outside the plugins (the UI, a test).
    pub async fn invoke(&self, capability: &str, args: Value, caller: &str) -> Result<Value> {
        self.caps
            .invoke(capability, args, &CallCx::from(caller))
            .await
    }
}

/// Dotted paths of the properties marked `x-evolvable: true` in a config schema. A marked
/// object covers everything under it. The values of a map are one step named `*`:
/// `levels.*.immediate` is that field in every entry of the map `levels`.
pub fn evolvable_paths(schema: &Value) -> BTreeSet<String> {
    fn walk(schema: &Value, root: &Value, path: &str, out: &mut BTreeSet<String>, depth: u8) {
        if depth > 16 {
            return;
        }
        let schema = resolve_ref(schema, root);
        if schema.get("x-evolvable").and_then(Value::as_bool) == Some(true) && !path.is_empty() {
            out.insert(path.to_string());
            return;
        }
        if let Some(props) = schema.get("properties").and_then(Value::as_object) {
            for (k, v) in props {
                let child = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                walk(v, root, &child, out, depth + 1);
            }
        }
        if let Some(values) = schema.get("additionalProperties").filter(|v| v.is_object()) {
            if !path.is_empty() {
                walk(values, root, &format!("{path}.*"), out, depth + 1);
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(schema, schema, "", &mut out, 0);
    out
}

fn resolve_ref<'a>(schema: &'a Value, root: &'a Value) -> &'a Value {
    match schema.get("$ref").and_then(Value::as_str) {
        Some(r) => r
            .strip_prefix('#')
            .and_then(|p| root.pointer(p))
            .unwrap_or(schema),
        None => schema,
    }
}

/// Whether the evolved layer may set `path` (config keys from the entry's root down),
/// given the plugin's evolvable paths. A path below a marked one is allowed with it.
pub fn evolvable(allowed: &BTreeSet<String>, path: &[&str]) -> bool {
    allowed.iter().any(|pattern| {
        let pattern: Vec<&str> = pattern.split('.').collect();
        pattern.len() <= path.len() && pattern.iter().zip(path).all(|(p, k)| *p == "*" || p == k)
    })
}

fn keep_allowed(
    cfg: &serde_json::Map<String, Value>,
    path: &[&str],
    allowed: &BTreeSet<String>,
    kept: &mut serde_json::Map<String, Value>,
    id: &str,
    dropped: &mut Vec<String>,
) {
    for (k, v) in cfg {
        let mut child = path.to_vec();
        child.push(k);
        if evolvable(allowed, &child) {
            kept.insert(k.clone(), v.clone());
        } else if let Some(map) = v.as_object() {
            let mut sub = serde_json::Map::new();
            keep_allowed(map, &child, allowed, &mut sub, id, dropped);
            if !sub.is_empty() {
                kept.insert(k.clone(), Value::Object(sub));
            }
        } else {
            dropped.push(format!("{id}: {} cannot be learned", child.join(".")));
        }
    }
}
