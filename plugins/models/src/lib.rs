//! Model gateway. Callers name a role; config says which provider and model serve it and
//! what to fall back to. Every call is recorded in a ledger.
//!
//! Provider protocols (OpenAI-compatible, Anthropic, Gemini) are rig-core's. This plugin
//! adds what is Axon's own: roles, the privacy gate per provider, retries, fallback and
//! the ledger. A provider with the protocol `local` is not on the network at all: its
//! requests go to the `models-local` plugin, in this process.

mod config;
mod db;
mod wire;

pub use config::{Location, ModelsConfig, Price, Protocol, Provider, RoleModel, Target};

use axon_contracts::models::{
    self, ChatRequest, ChatResponse, Check, Checked, Delta, Failing, Health, Message, RoleInfo, Spent,
    SpendQuery, Stop, Trouble,
};
use axon_contracts::{local, Usage};
use axon_kernel::capability::{CallCx, FnCapability};
use axon_kernel::envelope::{new_id, now_ms};
use axon_kernel::{async_trait, Ctx, Egress, Error, Manifest, Plugin, Result, Value};
use futures::StreamExt;
use rig_core::completion::{CompletionRequest, CompletionResponse};
use rig_core::error::{ErrorKind, ProviderError};
use rig_core::http_client::{DynHttpClient, Exchange, HeaderMap, HttpMiddleware};
use rig_core::operation::Completion;
use rig_core::providers::anthropic::AnthropicConfig;
use rig_core::providers::gemini::GeminiConfig;
use rig_core::providers::openai::OpenAIConfig;
use rig_core::streaming::{Item, StreamEvent};
use rig_core::wasm_compat::WasmBoxedFuture;
use rig_core::DynModel;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub struct Models {
    http: Option<DynHttpClient>,
}

impl Models {
    /// With a transport of the caller's instead of the network (tests).
    pub fn with_http(http: DynHttpClient) -> Self {
        Models { http: Some(http) }
    }
}

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

struct ExtraHeaders(HeaderMap);

impl HttpMiddleware for ExtraHeaders {
    fn before_request_headers<'a>(
        &'a self,
        _exchange: Exchange<'a>,
        headers: &'a mut HeaderMap,
    ) -> WasmBoxedFuture<'a, rig_core::http_client::Result<()>> {
        Box::pin(async move {
            for (k, v) in self.0.iter() {
                headers.insert(k.clone(), v.clone());
            }
            Ok(())
        })
    }
}

#[async_trait]
impl Plugin for Models {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "models".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [models::CHAT, models::ROLES, models::SPEND, models::HEALTH, models::CHECK]
                .map(String::from)
                .to_vec(),
            emits: [models::TOPIC_DELTA, models::TOPIC_SPENT, models::TOPIC_HEALTH].map(String::from).to_vec(),
            egress: Egress::ThirdParty,
            config_schema: serde_json::to_value(schemars::schema_for!(ModelsConfig))
                .unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    fn egress(&self, config: &Value) -> Egress {
        match serde_json::from_value::<ModelsConfig>(config.clone()) {
            Ok(cfg) => cfg.egress(),
            Err(_) => Egress::ThirdParty,
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: ModelsConfig = ctx.config_as()?;
        db::migrate(&ctx.store)?;
        let http = match &self.http {
            Some(h) => h.clone(),
            None => {
                let client = rig_reqwest::reqwest::Client::builder()
                    .timeout(Duration::from_secs(cfg.timeout_seconds.max(5)))
                    .connect_timeout(Duration::from_secs(15))
                    .build()
                    .map_err(Error::plugin)?;
                DynHttpClient::new(rig_reqwest::ReqwestClient::from(client))
            }
        };
        let inner = Arc::new(Inner {
            ctx: ctx.clone(),
            cfg,
            http,
            built: Mutex::new(HashMap::new()),
        });

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            models::CHAT,
            "Ask the model that serves a role.",
            move |req: ChatRequest, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.chat(req, &cx).await?)?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            models::ROLES,
            "The model behind each role.",
            move |_: NoArgs, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.roles())?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            models::HEALTH,
            "The providers whose last call failed, and why.",
            move |_: NoArgs, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(Health { failing: db::failing(&i.ctx.store)? })?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            models::CHECK,
            "Ask a role's model for one word: whether its address, key and name work.",
            move |q: Check, cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.check(q, &cx).await?)?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            models::SPEND,
            "Tokens and cost since a point in time (default: today).",
            move |q: SpendQuery, _cx| {
                let i = i.clone();
                async move {
                    let since = q.since.unwrap_or_else(start_of_today);
                    Ok(serde_json::to_value(db::spend(&i.ctx.store, &q, since)?)?)
                }
            },
        ))
    }
}

fn start_of_today() -> i64 {
    use chrono::{Local, TimeZone};
    let midnight = Local::now().date_naive().and_hms_opt(0, 0, 0).unwrap_or_default();
    Local
        .from_local_datetime(&midnight)
        .earliest()
        .map(|t| t.timestamp_millis())
        .unwrap_or_else(|| now_ms() - 24 * 60 * 60 * 1000)
}

struct Inner {
    ctx: Ctx,
    cfg: ModelsConfig,
    http: DynHttpClient,
    built: Mutex<HashMap<String, DynModel<Completion>>>,
}

enum Failure {
    /// Worth trying the same model again.
    Retry(String, Trouble, Option<Duration>),
    /// Try the next model.
    Next(String, Trouble),
}

/// What the user can do about a provider's failure.
fn trouble(e: &ProviderError) -> Trouble {
    let r = e.report();
    let code = r.code.as_deref().unwrap_or_default().to_ascii_lowercase();
    let words = format!("{code} {}", r.message).to_ascii_lowercase();
    let quota = ["quota", "credit", "billing", "balance", "insufficient"].iter().any(|w| words.contains(w));
    match r.http_status {
        Some(401 | 403) => Trouble::Key,
        Some(402) => Trouble::Quota,
        Some(429) if quota => Trouble::Quota,
        Some(429) => Trouble::Busy,
        Some(404) => Trouble::Model,
        Some(_) => Trouble::Other,
        None => match r.kind {
            ErrorKind::Http | ErrorKind::Timeout | ErrorKind::Url => Trouble::Unreachable,
            _ if quota => Trouble::Quota,
            _ => Trouble::Other,
        },
    }
}

impl Inner {
    fn roles(&self) -> Vec<RoleInfo> {
        self.cfg
            .models
            .iter()
            .map(|(role, m)| RoleInfo {
                role: role.clone(),
                provider: m.provider.clone(),
                model: m.model.clone(),
                window: m.window,
                tools: m.tools,
                local: self
                    .cfg
                    .providers
                    .get(&m.provider)
                    .is_some_and(|p| p.egress() == Egress::None),
            })
            .collect()
    }

    fn model(&self, provider: &str, model: &str) -> Result<DynModel<Completion>> {
        let key = format!("{provider}/{model}");
        if let Some(m) = self.built.lock().unwrap().get(&key) {
            return Ok(m.clone());
        }
        let p = self
            .cfg
            .providers
            .get(provider)
            .ok_or_else(|| Error::Config(format!("models: no provider named {provider}")))?;
        // The kernel checked the config as a whole at start; this holds for each call.
        if !self.ctx.privacy.allows(p.egress()) {
            return Err(Error::Refused(format!(
                "provider {provider} is not allowed in the current privacy mode"
            )));
        }
        let api_key = self
            .ctx
            .secret(&format!("providers.{provider}.api_key"))?
            .unwrap_or_default();
        let http = if p.headers.is_empty() {
            self.http.clone()
        } else {
            let headers: HashMap<String, String> = p.headers.clone().into_iter().collect();
            let map = HeaderMap::try_from(&headers)
                .map_err(|e| Error::Config(format!("models: headers of {provider}: {e}")))?;
            self.http.clone().with_middleware(ExtraHeaders(map))
        };
        let base = p.base_url.trim();
        let built = match p.protocol {
            Protocol::Openai => {
                if base.is_empty() {
                    return Err(Error::Config(format!("models: provider {provider} has no base_url")));
                }
                OpenAIConfig::new(api_key).with_base_url(base).connect(http).chat(model).erase()
            }
            Protocol::Anthropic => {
                let c = AnthropicConfig::new(api_key);
                let c = if base.is_empty() { c } else { c.with_base_url(base) };
                c.connect(http).completion(model).erase()
            }
            Protocol::Gemini => {
                let c = GeminiConfig::new(api_key);
                let c = if base.is_empty() { c } else { c.with_base_url(base) };
                c.connect(http).completion(model).erase()
            }
            // `chat` sends these to the plugin that runs them; nothing is built.
            Protocol::Local => {
                return Err(Error::Config(format!("models: provider {provider} runs inside the app")));
            }
        };
        self.built.lock().unwrap().insert(key, built.clone());
        Ok(built)
    }

    async fn chat(&self, req: ChatRequest, cx: &CallCx) -> Result<ChatResponse> {
        let (role, rm) = self
            .cfg
            .role(&req.role)
            .ok_or_else(|| Error::Config(format!("models: no model is configured for the role {}", req.role)))?;
        let mut targets = vec![(rm.provider.as_str(), rm.model.as_str())];
        targets.extend(rm.fallback.iter().map(|t| (t.provider.as_str(), t.model.as_str())));

        let mut errors = Vec::new();
        for (provider, model_id) in targets {
            match self.target(role, rm.temperature, provider, model_id, &req, self.cfg.retries, cx).await {
                Ok(resp) => return Ok(resp),
                Err((e, _)) => errors.push(format!("{provider}/{model_id}: {e}")),
            }
        }
        Err(Error::plugin(format!("models: role {role} failed: {}", errors.join("; "))))
    }

    /// One word from the role's own model, without retries or fallbacks.
    async fn check(&self, q: Check, cx: &CallCx) -> Result<Checked> {
        let name = q.role.unwrap_or_else(|| "chat".into());
        let (role, rm) = self
            .cfg
            .role(&name)
            .ok_or_else(|| Error::Config(format!("models: no model is configured for the role {name}")))?;
        let req = ChatRequest {
            role: role.to_string(),
            messages: vec![Message::user("Reply with the single word OK.")],
            tools: Vec::new(),
            max_tokens: Some(16),
            temperature: None,
            stream: false,
            purpose: "check".into(),
        };
        let (provider, model) = (rm.provider.as_str(), rm.model.as_str());
        Ok(match self.target(role, rm.temperature, provider, model, &req, 0, cx).await {
            Ok(_) => Checked { ok: true, provider: provider.into(), model: model.into(), ..Default::default() },
            Err((detail, trouble)) => {
                Checked { ok: false, provider: provider.into(), model: model.into(), trouble: Some(trouble), detail }
            }
        })
    }

    /// Asks one model, trying again as long as the failure may pass. Its provider's health
    /// is kept: failing with why, or well again.
    #[allow(clippy::too_many_arguments)]
    async fn target(
        &self,
        role: &str,
        temperature: Option<f32>,
        provider: &str,
        model_id: &str,
        req: &ChatRequest,
        retries: u32,
        cx: &CallCx,
    ) -> std::result::Result<ChatResponse, (String, Trouble)> {
        let outcome = self.attempt(role, temperature, provider, model_id, req, retries, cx).await;
        let changed = match &outcome {
            Ok(_) => db::recovered(&self.ctx.store, provider),
            Err((detail, trouble)) => db::failed(
                &self.ctx.store,
                &Failing {
                    provider: provider.into(),
                    model: model_id.into(),
                    trouble: *trouble,
                    detail: detail.chars().take(600).collect(),
                    ts: now_ms(),
                },
            )
            .map(|_| true),
        };
        match changed {
            Ok(true) => {
                if let Ok(failing) = db::failing(&self.ctx.store) {
                    let _ = self.ctx.emit(models::TOPIC_HEALTH, serde_json::to_value(Health { failing }).unwrap_or(Value::Null));
                }
            }
            Ok(false) => {}
            Err(e) => tracing::warn!("models: keeping the health of {provider}: {e}"),
        }
        outcome
    }

    #[allow(clippy::too_many_arguments)]
    async fn attempt(
        &self,
        role: &str,
        temperature: Option<f32>,
        provider: &str,
        model_id: &str,
        req: &ChatRequest,
        retries: u32,
        cx: &CallCx,
    ) -> std::result::Result<ChatResponse, (String, Trouble)> {
        let inside = self.cfg.providers.get(provider).is_some_and(|p| p.protocol == Protocol::Local);
        let model = match inside {
            true => None,
            false => match self.model(provider, model_id) {
                Ok(m) => Some(m),
                Err(e @ Error::Refused(_)) => return Err((e.to_string(), Trouble::Privacy)),
                Err(e) => return Err((e.to_string(), Trouble::Other)),
            },
        };
        let mut attempt = 0;
        loop {
            let started = now_ms();
            let outcome = match &model {
                Some(model) => {
                    let wire_req = wire::request(req, None, temperature).map_err(|e| (e.to_string(), Trouble::Other))?;
                    match self.call(model, wire_req, req.stream, cx).await {
                        Ok(resp) => wire::response(&resp).map_err(|e| Failure::Next(e.to_string(), Trouble::Other)),
                        Err(e) => Err(e),
                    }
                }
                None => self.inside(model_id, req, temperature, cx).await,
            };
            match outcome {
                Ok((message, stop, usage)) => {
                    let spent = Spent {
                        role: role.to_string(),
                        purpose: req.purpose.clone(),
                        provider: provider.to_string(),
                        model: model_id.to_string(),
                        usage,
                        usd: self.cfg.usd(provider, model_id, usage),
                        ms: (now_ms() - started).max(0) as u64,
                    };
                    let recorded = db::record(&self.ctx.store, now_ms(), &spent).and_then(|_| {
                        let payload = serde_json::to_value(&spent)?;
                        match &cx.corr {
                            Some(corr) => self.ctx.emit_following(models::TOPIC_SPENT, corr, payload)?,
                            None => self.ctx.emit(models::TOPIC_SPENT, payload)?,
                        };
                        Ok(())
                    });
                    if let Err(e) = recorded {
                        tracing::warn!("models: recording a call: {e}");
                    }
                    return Ok(ChatResponse {
                        message,
                        stop,
                        usage,
                        provider: provider.to_string(),
                        model: model_id.to_string(),
                    });
                }
                Err(Failure::Retry(e, _, wait)) if attempt < retries => {
                    tracing::warn!("models: {provider}/{model_id} failed, trying again: {e}");
                    let backoff = Duration::from_millis(500 * 4u64.pow(attempt.min(4)));
                    tokio::time::sleep(wait.unwrap_or(backoff).min(Duration::from_secs(20))).await;
                    attempt += 1;
                }
                Err(Failure::Retry(e, t, _)) | Err(Failure::Next(e, t)) => return Err((e, t)),
            }
        }
    }

    /// Asks a model that runs inside the app. What it writes is passed on as
    /// `models.delta`, like any other provider's.
    async fn inside(
        &self,
        model: &str,
        req: &ChatRequest,
        temperature: Option<f32>,
        cx: &CallCx,
    ) -> std::result::Result<(Message, Stop, Usage), Failure> {
        let ask = local::Chat {
            model: model.to_string(),
            messages: req.messages.clone(),
            tools: req.tools.clone(),
            max_tokens: req.max_tokens,
            temperature: req.temperature.or(temperature),
            stream: req.stream,
        };
        let args = serde_json::to_value(&ask).map_err(|e| Failure::Next(e.to_string(), Trouble::Other))?;
        // The words of this call only: they follow an id of its own.
        let following = new_id();
        let mut words = self.ctx.subscribe(local::TOPIC_DELTA);
        let pass = |event: &axon_kernel::Event| {
            if event.corr.as_deref() != Some(following.as_str()) {
                return;
            }
            let _ = match &cx.corr {
                Some(corr) => self.ctx.emit_following(models::TOPIC_DELTA, corr, event.payload.clone()),
                None => self.ctx.emit(models::TOPIC_DELTA, event.payload.clone()),
            };
        };
        let answer = self.ctx.invoke_following(local::CHAT, &following, args);
        tokio::pin!(answer);
        let answer = loop {
            tokio::select! {
                biased;
                Some(event) = words.recv() => pass(&event),
                answer = &mut answer => break answer,
            }
        };
        // What was written just before the answer came back.
        while let Ok(Some(event)) = tokio::time::timeout(Duration::ZERO, words.recv()).await {
            pass(&event);
        }
        // The same model would fail the same way: the next one is tried.
        let reply: local::Reply = answer
            .and_then(|value| Ok(serde_json::from_value(value)?))
            .map_err(|e| Failure::Next(e.to_string(), Trouble::Other))?;
        Ok((reply.message, reply.stop, reply.usage))
    }

    async fn call(
        &self,
        model: &DynModel<Completion>,
        req: CompletionRequest,
        stream: bool,
        cx: &CallCx,
    ) -> std::result::Result<CompletionResponse, Failure> {
        let fail = |e: ProviderError, may_retry: bool| {
            let wait = e.report().retry_after(std::time::SystemTime::now());
            if may_retry && e.is_retryable() {
                Failure::Retry(e.to_string(), trouble(&e), wait)
            } else {
                Failure::Next(e.to_string(), trouble(&e))
            }
        };
        if !stream {
            return model.call(req).await.map_err(|e| fail(e, true));
        }
        let mut s = model.stream(req).map_err(|e| fail(e, true))?;
        // Once text has gone out, trying again would say it twice.
        let mut said = false;
        while let Some(item) = s.next().await {
            match item {
                Ok(Item::Event(StreamEvent::Text { text, .. })) if !text.is_empty() => {
                    said = true;
                    let payload = serde_json::to_value(Delta { text }).unwrap_or(Value::Null);
                    let _ = match &cx.corr {
                        Some(corr) => self.ctx.emit_following(models::TOPIC_DELTA, corr, payload),
                        None => self.ctx.emit(models::TOPIC_DELTA, payload),
                    };
                }
                Ok(_) => {}
                Err(e) => return Err(fail(e, !said)),
            }
        }
        s.finish().await.map_err(|e| fail(e, !said))
    }
}
