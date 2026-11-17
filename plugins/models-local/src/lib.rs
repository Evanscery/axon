//! Models inside the app. A model is one GGUF file in the plugin's folder; it is read
//! into memory when first asked and dropped after a while without use. One answer is
//! written at a time: a phone has one set of cores, and two models at once would not
//! fit in its memory.
//!
//! Nothing the user says leaves the device through this plugin. The only network use
//! is downloading a model file when the user asks for one.

pub mod config;
pub mod engine;
mod files;
#[cfg(feature = "llama")]
mod llama;
#[cfg(any(feature = "llama", test))]
mod shape;

use axon_contracts::local::{self, Chat, Choose, Chosen, Delta, FileState, Model, Ref, Reply};
use axon_kernel::capability::{CallCx, FnCapability};
use axon_kernel::{async_trait, json, Ctx, Egress, Error, FluentValue, Manifest, Plugin, Result, Value};
use config::{Entry, LocalConfig};
use engine::{Engine, Load, Loaded};
use files::{Failure, Files};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

/// A download under way or stopped.
struct Job {
    task: Option<JoinHandle<()>>,
    error: Option<String>,
}

/// The model in memory.
struct Slot {
    id: String,
    loaded: Arc<dyn Loaded>,
    used: Instant,
}

struct Inner {
    ctx: Ctx,
    cfg: LocalConfig,
    files: Files,
    engine: Option<Arc<dyn Engine>>,
    http: reqwest::Client,
    jobs: Mutex<HashMap<String, Job>>,
    /// Held for as long as a model is being read or is answering.
    slot: tokio::sync::Mutex<Option<Slot>>,
}

/// Sets `stop` when the caller stops waiting, so the engine does not write on for nobody.
struct Waiting(Arc<AtomicBool>);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Inner {
    fn t(&self, key: &str, args: &[(&str, FluentValue)]) -> String {
        self.ctx.i18n.t(key, args)
    }

    fn entry(&self, id: &str) -> Option<Entry> {
        if let Some(e) = self.cfg.catalog.iter().find(|e| e.id == id) {
            return Some(e.clone());
        }
        // A file the user put in the folder themselves.
        (config::safe(id) && self.files.ready(id).is_some()).then(|| Entry {
            id: id.into(),
            name: id.into(),
            ..Default::default()
        })
    }

    fn found(&self, capability: &str, id: &str) -> Result<Entry> {
        self.entry(id).ok_or_else(|| Error::InvalidArgs {
            capability: capability.into(),
            message: self.t("local-unknown", &[("id", id.to_string().into())]),
        })
    }

    fn window(&self, entry: &Entry) -> u32 {
        match entry.window {
            0 => self.cfg.window,
            most => most.min(self.cfg.window),
        }
    }

    fn model(&self, entry: &Entry) -> Model {
        let jobs = self.jobs.lock().unwrap();
        let job = jobs.get(&entry.id);
        let (state, have) = match self.files.ready(&entry.id) {
            Some(size) => (FileState::Ready, size),
            None => {
                let have = self.files.partial(&entry.id);
                match job {
                    Some(Job { task: Some(_), .. }) => (FileState::Fetching, have),
                    Some(Job { error: Some(_), .. }) => (FileState::Failed, have),
                    _ => (FileState::Absent, have),
                }
            }
        };
        let error = match state {
            FileState::Failed => job.and_then(|j| j.error.clone()),
            _ if self.engine.is_none() => Some(self.t("local-no-engine", &[])),
            _ => None,
        };
        Model {
            id: entry.id.clone(),
            name: entry.name.clone(),
            state,
            size: if entry.size > 0 { entry.size } else { have },
            have,
            memory_mb: entry.memory_mb,
            window: self.window(entry),
            tools: entry.tools,
            runnable: self.engine.is_some(),
            error,
        }
    }

    fn models(&self) -> Vec<Model> {
        let known: Vec<&str> = self.cfg.catalog.iter().map(|e| e.id.as_str()).collect();
        let mut all: Vec<Model> = self.cfg.catalog.iter().filter(|e| config::safe(&e.id)).map(|e| self.model(e)).collect();
        for (id, _) in self.files.others(&known) {
            if let Some(entry) = self.entry(&id) {
                all.push(self.model(&entry));
            }
        }
        all
    }

    fn tell(&self, entry: &Entry) {
        let _ = self.ctx.emit(local::TOPIC_MODEL, json!(self.model(entry)));
    }

    fn fetch(self: &Arc<Self>, id: &str) -> Result<Model> {
        let entry = self.found(local::FETCH, id)?;
        if self.files.ready(id).is_some() {
            return Ok(self.model(&entry));
        }
        if entry.url.trim().is_empty() {
            return Err(Error::InvalidArgs {
                capability: local::FETCH.into(),
                message: self.t("local-unknown", &[("id", id.to_string().into())]),
            });
        }
        let mut jobs = self.jobs.lock().unwrap();
        if matches!(jobs.get(id), Some(Job { task: Some(_), .. })) {
            drop(jobs);
            return Ok(self.model(&entry));
        }
        let (inner, e) = (self.clone(), entry.clone());
        let task = tokio::spawn(async move {
            let (told, of) = (inner.clone(), e.clone());
            let outcome = inner.files.fetch(&inner.http, &e, move |_| told.tell(&of)).await;
            let error = outcome.err().map(|why| match why {
                Failure::Http(status) => inner.t("local-fetch-http", &[("status", i64::from(status).into())]),
                Failure::Io(error) => inner.t("local-fetch-io", &[("error", error.into())]),
                Failure::Damaged => inner.t("local-fetch-damaged", &[]),
            });
            if let Some(error) = &error {
                tracing::warn!("models-local: {}: {error}", e.id);
            }
            match error {
                Some(error) => inner.jobs.lock().unwrap().insert(e.id.clone(), Job { task: None, error: Some(error) }),
                None => inner.jobs.lock().unwrap().remove(&e.id),
            };
            inner.tell(&e);
        });
        jobs.insert(id.to_string(), Job { task: Some(task), error: None });
        drop(jobs);
        let model = self.model(&entry);
        let _ = self.ctx.emit(local::TOPIC_MODEL, json!(model));
        Ok(model)
    }

    fn cancel(&self, id: &str) -> Result<Model> {
        let entry = self.found(local::CANCEL, id)?;
        if let Some(Job { task: Some(task), .. }) = self.jobs.lock().unwrap().remove(id) {
            task.abort();
        }
        self.tell(&entry);
        Ok(self.model(&entry))
    }

    async fn remove(&self, id: &str) -> Result<()> {
        let entry = self.found(local::REMOVE, id)?;
        if let Some(Job { task: Some(task), .. }) = self.jobs.lock().unwrap().remove(id) {
            task.abort();
        }
        let mut slot = self.slot.lock().await;
        if slot.as_ref().is_some_and(|s| s.id == id) {
            *slot = None;
        }
        self.files.remove(id)?;
        drop(slot);
        self.tell(&entry);
        Ok(())
    }

    /// The model `id` in memory, read from its file if another one (or none) was there.
    async fn loaded(&self, capability: &str, id: &str, slot: &mut Option<Slot>) -> Result<Arc<dyn Loaded>> {
        let entry = self.found(capability, id)?;
        let Some(engine) = self.engine.clone() else {
            return Err(Error::Refused(self.t("local-no-engine", &[])));
        };
        if let Some(s) = slot.as_mut().filter(|s| s.id == id) {
            s.used = Instant::now();
            return Ok(s.loaded.clone());
        }
        if self.files.ready(id).is_none() {
            return Err(Error::Refused(self.t("local-absent", &[("name", entry.name.clone().into())])));
        }
        // The one before goes first: two models do not fit side by side.
        *slot = None;
        let (file, load) = (self.files.file(id), Load { window: self.window(&entry), threads: self.cfg.threads() });
        let started = Instant::now();
        let loaded = tokio::task::spawn_blocking(move || engine.load(&file, &load))
            .await
            .map_err(Error::plugin)?
            .map_err(|error| Error::plugin(self.t("local-load", &[("name", entry.name.clone().into()), ("error", error.into())])))?;
        tracing::info!("models-local: {id} loaded in {} ms", started.elapsed().as_millis());
        *slot = Some(Slot { id: id.to_string(), loaded: loaded.clone(), used: Instant::now() });
        Ok(loaded)
    }

    fn failed(&self, id: &str, error: String) -> Error {
        Error::plugin(self.t("local-run", &[("id", id.to_string().into()), ("error", error.into())]))
    }

    async fn chat(self: &Arc<Self>, req: Chat, cx: &CallCx) -> Result<Reply> {
        let mut slot = self.slot.lock().await;
        let loaded = self.loaded(local::CHAT, &req.model, &mut slot).await?;
        let limit = req.max_tokens.unwrap_or(self.cfg.max_tokens).max(1);
        let stop = Arc::new(AtomicBool::new(false));
        let waiting = Waiting(stop.clone());
        let (inner, corr, id) = (self.clone(), cx.corr.clone(), req.model.clone());
        let reply = tokio::task::spawn_blocking(move || {
            let stream = req.stream;
            let mut said = |text: &str| {
                if !stream || text.is_empty() {
                    return;
                }
                let payload = json!(Delta { text: text.to_string() });
                let _ = match &corr {
                    Some(corr) => inner.ctx.emit_following(local::TOPIC_DELTA, corr, payload),
                    None => inner.ctx.emit(local::TOPIC_DELTA, payload),
                };
            };
            loaded.chat(&req, limit, &mut said, &stop)
        })
        .await
        .map_err(Error::plugin)?
        .map_err(|error| self.failed(&id, error))?;
        drop(waiting);
        if let Some(s) = slot.as_mut() {
            s.used = Instant::now();
        }
        Ok(reply)
    }

    async fn choose(self: &Arc<Self>, req: Choose) -> Result<Chosen> {
        let mut distinct = req.options.clone();
        distinct.sort();
        distinct.dedup();
        if req.options.len() < 2 || distinct.len() != req.options.len() {
            return Err(Error::InvalidArgs { capability: local::CHOOSE.into(), message: self.t("local-options", &[]) });
        }
        let mut slot = self.slot.lock().await;
        let loaded = self.loaded(local::CHOOSE, &req.model, &mut slot).await?;
        let id = req.model.clone();
        let chosen = tokio::task::spawn_blocking(move || loaded.choose(&req))
            .await
            .map_err(Error::plugin)?
            .map_err(|error| self.failed(&id, error))?;
        if let Some(s) = slot.as_mut() {
            s.used = Instant::now();
        }
        Ok(chosen)
    }

    /// Frees the memory of a model nobody has asked for a while.
    async fn tidy(self: Arc<Self>) {
        let keep = Duration::from_secs(u64::from(self.cfg.keep_minutes) * 60);
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            if let Ok(mut slot) = self.slot.try_lock() {
                if slot.as_ref().is_some_and(|s| s.used.elapsed() >= keep) {
                    tracing::info!("models-local: {} left memory after {} min unused", slot.as_ref().unwrap().id, self.cfg.keep_minutes);
                    *slot = None;
                }
            }
        }
    }
}

pub struct Local {
    engine: Option<Arc<dyn Engine>>,
    inner: Mutex<Option<Arc<Inner>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Default for Local {
    fn default() -> Self {
        Local { engine: engine::built_in(), inner: Mutex::new(None), task: Mutex::new(None) }
    }
}

impl Local {
    /// With another engine than the built-in one: for tests.
    pub fn with_engine(engine: Arc<dyn Engine>) -> Self {
        Local { engine: Some(engine), inner: Mutex::new(None), task: Mutex::new(None) }
    }
}

#[async_trait]
impl Plugin for Local {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "models-local".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [local::CHAT, local::CHOOSE, local::MODELS, local::FETCH, local::CANCEL, local::REMOVE]
                .map(String::from)
                .to_vec(),
            emits: [local::TOPIC_DELTA, local::TOPIC_MODEL].map(String::from).to_vec(),
            // What the user says stays in this process. Model files come from the
            // network, on request, and carry nothing of the user's.
            egress: Egress::None,
            config_schema: serde_json::to_value(schemars::schema_for!(LocalConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: LocalConfig = ctx.config_as()?;
        ctx.i18n.load(
            "local",
            &[
                ("en", include_str!("../../../locales/en/local.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/local.ftl")),
                ("ja", include_str!("../../../locales/ja/local.ftl")),
            ],
        )?;
        if cfg.dir.trim().is_empty() {
            return Err(Error::Config("models-local: no folder for model files (dir)".into()));
        }
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(Error::plugin)?;
        let inner = Arc::new(Inner {
            files: Files { dir: cfg.dir.trim().into() },
            cfg,
            engine: self.engine.clone(),
            http,
            jobs: Default::default(),
            slot: Default::default(),
            ctx: ctx.clone(),
        });

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            local::CHAT,
            "Ask a model that runs inside the app. Called by the model gateway.",
            move |req: Chat, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.chat(req, &cx).await?)?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            local::CHOOSE,
            "How likely a model inside the app finds each of the options.",
            move |req: Choose, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.choose(req).await?)?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            local::MODELS,
            "The models that can run inside the app and which of them are downloaded.",
            move |_: Value, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.models())?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(local::FETCH, "Download a model's file.", move |r: Ref, _cx| {
            let i = i.clone();
            async move { Ok(serde_json::to_value(i.fetch(&r.model)?)?) }
        }))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(local::CANCEL, "Stop downloading a model's file.", move |r: Ref, _cx| {
            let i = i.clone();
            async move { Ok(serde_json::to_value(i.cancel(&r.model)?)?) }
        }))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(local::REMOVE, "Delete a model's file.", move |r: Ref, _cx| {
            let i = i.clone();
            async move {
                i.remove(&r.model).await?;
                Ok(json!({}))
            }
        }))?;

        *self.task.lock().unwrap() = Some(tokio::spawn(inner.clone().tidy()));
        *self.inner.lock().unwrap() = Some(inner);
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        if let Some(task) = self.task.lock().unwrap().take() {
            task.abort();
        }
        if let Some(inner) = self.inner.lock().unwrap().take() {
            for (_, job) in inner.jobs.lock().unwrap().drain() {
                if let Some(task) = job.task {
                    task.abort();
                }
            }
        }
        Ok(())
    }
}
