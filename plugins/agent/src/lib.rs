//! Runs of the main model.
//!
//! A run is: build the context → ask the model → call the tools it asks for → repeat,
//! until it answers in text, the token budget is used up or the step limit is reached.
//! A background run also ends once it has notified the user.
//! Chat continues a session; wake, batch, schedule and reflect runs each get a short
//! session of their own and leave one line in a digest the chat is shown later.
//!
//! Tools are capabilities: whatever is registered and allowed by config is offered to the
//! model under its capability name with dots as underscores. A tool sees the caller
//! `agent:<kind>:<run>`.

mod config;
mod db;

pub use config::AgentConfig;

use axon_contracts::agent::{
    self, Recall, RunDelta, RunEnd, RunKind, RunRequest, RunResult, RunStarted, RunStep,
    SessionQuery, Stop, TranscriptQuery,
};
use axon_contracts::context::{self, BuildRequest, Built, Section, SectionArgs, Spill, Spilled};
use axon_contracts::models::{self, ChatRequest, ChatResponse, Message, ToolSpec};
use axon_contracts::{notify, Usage};
use axon_kernel::capability::FnCapability;
use axon_kernel::envelope::{new_id, now_ms};
use axon_kernel::{async_trait, json, Ctx, Egress, Error, Manifest, Plugin, Result, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;

#[derive(Default)]
pub struct Agent;

#[async_trait]
impl Plugin for Agent {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "agent".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [
                agent::RUN,
                agent::SESSIONS,
                agent::TRANSCRIPT,
                agent::DIGEST,
                agent::RECALL,
                agent::STOP,
                agent::FORGET,
            ]
            .map(String::from)
            .to_vec(),
            emits: [
                agent::TOPIC_STARTED,
                agent::TOPIC_DELTA,
                agent::TOPIC_STEP,
                agent::TOPIC_FINISHED,
            ]
            .map(String::from)
            .to_vec(),
            requires: vec![models::CHAT.into()],
            egress: Egress::None,
            config_schema: serde_json::to_value(schemars::schema_for!(AgentConfig))
                .unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: AgentConfig = ctx.config_as()?;
        db::migrate(&ctx.store)?;
        let inner = Arc::new(Inner {
            ctx: ctx.clone(),
            cfg,
            sessions: Mutex::new(HashMap::new()),
            stops: Mutex::new(HashMap::new()),
        });
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            agent::STOP,
            "Stop a run that is going: it ends with what it has.",
            move |s: Stop, _cx| {
                let i = i.clone();
                async move {
                    let stopped = i.stops.lock().unwrap().get(&s.run).map(|tx| tx.send(true).is_ok()).unwrap_or(false);
                    Ok(json!({ "stopped": stopped }))
                }
            },
        ))?;

        let i = inner.clone();
        ctx.provide(FnCapability::new(
            agent::RUN,
            "Run the main model once: a chat turn, a wake-up, a batch, a scheduled task or a reflection.",
            move |req: RunRequest, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(i.run(req).await?)?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            agent::SESSIONS,
            "List sessions, most recent first.",
            move |q: SessionQuery, _cx| {
                let i = i.clone();
                async move {
                    let limit = q.limit.unwrap_or(50).min(500);
                    Ok(serde_json::to_value(db::sessions(&i.ctx.store, q.kind, limit)?)?)
                }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            agent::TRANSCRIPT,
            "Every message of a session.",
            move |q: TranscriptQuery, _cx| {
                let i = i.clone();
                async move { Ok(serde_json::to_value(db::transcript(&i.ctx.store, &q.session)?)?) }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            agent::FORGET,
            "Delete a conversation.",
            move |q: TranscriptQuery, _cx| {
                let i = i.clone();
                async move {
                    // A run going in it would write it back; the chat stops it first.
                    if i.sessions.lock().unwrap().get(&q.session).is_some_and(|m| m.try_lock().is_err()) {
                        return Err(Error::Refused("a run is going in this conversation; stop it first".into()));
                    }
                    Ok(json!({ "forgotten": db::forget(&i.ctx.store, &q.session)? }))
                }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            agent::DIGEST,
            "What the assistant did in the background since the chat last looked.",
            move |args: SectionArgs, _cx| {
                let i = i.clone();
                async move {
                    // Only the chat is told, and only once.
                    let mut text = String::new();
                    if args.kind == RunKind::Chat {
                        for (_, kind, line) in db::take_digest(&i.ctx.store)? {
                            text.push_str(&format!("- [{kind}] {line}\n"));
                        }
                    }
                    Ok(serde_json::to_value(Section { text })?)
                }
            },
        ))?;
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            agent::RECALL,
            "Search your past conversations with the user and your past background runs \
             for passages containing the given words. Use it when the user refers to \
             something said or done earlier that is not in front of you.",
            move |q: Recall, _cx| {
                let i = i.clone();
                async move {
                    let limit = q.limit.unwrap_or(5).clamp(1, 20);
                    Ok(serde_json::to_value(db::recall(&i.ctx.store, &q.query, limit)?)?)
                }
            },
        ))?;
        Ok(())
    }
}

struct Inner {
    ctx: Ctx,
    cfg: AgentConfig,
    /// One run at a time per session.
    sessions: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The runs going, each with the switch that stops it.
    stops: Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>,
}

/// `wake.watch` → `wake_watch`: tool names may not contain dots.
fn tool_name(capability: &str) -> String {
    capability.replace('.', "_")
}

/// Whether one of these steps told the user something.
fn told(steps: &[RunStep]) -> bool {
    steps.iter().any(|s| s.ok && s.name == notify::SEND)
}

fn cut(text: &str, chars: usize) -> String {
    let mut s: String = text.chars().take(chars).collect();
    if text.chars().count() > chars {
        s.push('…');
    }
    s
}

impl Inner {
    /// The tools this kind of run may use, and the capability behind each tool name.
    fn tools(&self, kind: RunKind) -> (Vec<ToolSpec>, BTreeMap<String, String>) {
        let mut specs = Vec::new();
        let mut names = BTreeMap::new();
        for (_owner, spec) in self.ctx.capabilities() {
            let capability = spec.name.clone();
            if !self.cfg.allows(kind, &capability) {
                continue;
            }
            let name = tool_name(&capability);
            specs.push(ToolSpec {
                name: name.clone(),
                description: spec.description,
                input_schema: spec.input_schema,
            });
            names.insert(name, capability);
        }
        // A stable order keeps the prompt prefix identical between runs (cache hits).
        specs.sort_by(|a, b| a.name.cmp(&b.name));
        (specs, names)
    }

    async fn build(&self, req: &RunRequest, role: &str, session: &db::Session) -> Result<Built> {
        if self.ctx.has(context::BUILD) {
            let built = self
                .ctx
                .invoke(
                    context::BUILD,
                    serde_json::to_value(BuildRequest {
                        role: role.to_string(),
                        kind: req.kind,
                        history: session.history.clone(),
                        summary: session.summary.clone(),
                        input: req.input.clone(),
                        items: req.items.clone(),
                        verdicts: req.verdicts.clone(),
                        level: req.level.clone(),
                        reserve: self.cfg.reply_tokens,
                    })?,
                )
                .await?;
            return Ok(serde_json::from_value(built)?);
        }
        // No context plugin: the bare turn, with whatever arrived attached as JSON.
        let mut turn = req.input.clone();
        if !req.items.is_empty() {
            turn.push_str(&format!(
                "\n\n{}",
                serde_json::to_string(&json!({ "items": req.items, "verdicts": req.verdicts }))?
            ));
        }
        let mut messages = session.history.clone();
        messages.push(Message::user(turn.clone()));
        Ok(Built {
            messages,
            turn,
            compacted: None,
            tokens: 0,
        })
    }

    async fn run(self: &Arc<Self>, req: RunRequest) -> Result<RunResult> {
        let kind = req.kind;
        let run = new_id();
        let session_id = req.session.clone().unwrap_or_else(new_id);
        let lock = self
            .sessions
            .lock()
            .unwrap()
            .entry(session_id.clone())
            .or_default()
            .clone();
        let _one_at_a_time = lock.lock().await;

        let store = &self.ctx.store;
        let session = db::open(store, &session_id, kind, now_ms())?;
        let role = self.cfg.role(kind);
        let budget = req.budget.unwrap_or_else(|| self.cfg.budget(kind));
        self.ctx.emit_following(
            agent::TOPIC_STARTED,
            &run,
            serde_json::to_value(RunStarted {
                run: run.clone(),
                session: session_id.clone(),
                kind,
            })?,
        )?;

        let mut result = RunResult {
            run: run.clone(),
            session: session_id.clone(),
            kind,
            ..Default::default()
        };
        let relay = req.stream.then(|| self.relay_deltas(&run));
        let (stop, stopped) = tokio::sync::watch::channel(false);
        self.stops.lock().unwrap().insert(run.clone(), stop);
        let went = self.steps(&req, &role, budget, session, &mut result, stopped).await;
        self.stops.lock().unwrap().remove(&run);
        if let Err(e) = went {
            result.end = RunEnd::Error;
            result.error = Some(e.to_string());
        }
        if let Some(task) = relay {
            // Let deltas already on the bus through before the run is declared finished.
            tokio::task::yield_now().await;
            task.abort();
        }

        let title = if req.input.trim().is_empty() {
            req.items.first().map(|i| i.title.clone()).unwrap_or_default()
        } else {
            req.input.clone()
        };
        db::set_title_if_empty(store, &session_id, &cut(title.trim(), 60))?;
        if kind != RunKind::Chat {
            db::add_digest(store, now_ms(), kind, &self.digest_line(&result), self.cfg.digest_lines)?;
        }
        self.ctx
            .emit_following(agent::TOPIC_FINISHED, &run, serde_json::to_value(&result)?)?;
        Ok(result)
    }

    /// One line for the chat about a background run: what the user was told, else how
    /// the run ended.
    fn digest_line(&self, result: &RunResult) -> String {
        let told = result
            .steps
            .iter()
            .find(|s| s.ok && s.name == notify::SEND)
            .and_then(|s| s.arguments.get("title").and_then(Value::as_str));
        match (told, &result.error) {
            (Some(title), _) => format!("notified the user: {}", cut(title, 160)),
            (None, Some(e)) => format!("failed: {}", cut(e, 160)),
            (None, None) => format!("no notification. {}", cut(result.text.trim(), 160)),
        }
    }

    fn relay_deltas(self: &Arc<Self>, run: &str) -> JoinHandle<()> {
        let mut deltas = self.ctx.subscribe(models::TOPIC_DELTA);
        let (this, run) = (self.clone(), run.to_string());
        tokio::spawn(async move {
            while let Some(ev) = deltas.recv().await {
                if ev.corr.as_deref() != Some(run.as_str()) {
                    continue;
                }
                if let Ok(d) = serde_json::from_value::<models::Delta>(ev.payload.clone()) {
                    let payload = serde_json::to_value(RunDelta { text: d.text }).unwrap_or(Value::Null);
                    let _ = this.ctx.emit_following(agent::TOPIC_DELTA, &run, payload);
                }
            }
        })
    }

    async fn steps(
        &self,
        req: &RunRequest,
        role: &str,
        budget: u64,
        session: db::Session,
        result: &mut RunResult,
        mut stopped: tokio::sync::watch::Receiver<bool>,
    ) -> Result<()> {
        let store = &self.ctx.store;
        let (kind, run, session_id) = (req.kind, result.run.clone(), result.session.clone());
        let (tools, names) = self.tools(kind);
        let built = self.build(req, role, &session).await?;
        if let Some(c) = &built.compacted {
            db::fold(store, &session_id, &c.summary, c.dropped)?;
        }
        let said = req.input.trim();
        let shown = (!said.is_empty() && said != built.turn).then_some(said);
        db::append_shown(store, &session_id, &Message::user(built.turn.clone()), shown, now_ms())?;
        let mut messages = built.messages;
        let sub = format!("{}:{run}", kind.as_str());

        for _ in 0..self.cfg.max_steps.max(1) {
            if result.usage.total() >= budget {
                result.end = RunEnd::Budget;
                return Ok(());
            }
            if *stopped.borrow() {
                result.end = RunEnd::Stopped;
                return Ok(());
            }
            // Stopping drops the model call in flight: nothing of it was kept yet.
            let asked = self
                .ctx
                .invoke_following(
                    models::CHAT,
                    &run,
                    serde_json::to_value(ChatRequest {
                        role: role.to_string(),
                        messages: messages.clone(),
                        tools: tools.clone(),
                        max_tokens: Some(self.cfg.reply_tokens),
                        temperature: None,
                        stream: req.stream,
                        purpose: kind.as_str().to_string(),
                    })?,
                );
            let reply = tokio::select! {
                reply = asked => reply?,
                _ = stopped.wait_for(|s| *s) => {
                    result.end = RunEnd::Stopped;
                    return Ok(());
                }
            };
            let reply: ChatResponse = serde_json::from_value(reply)?;
            let mut usage: Usage = reply.usage;
            // Cached input is counted once by the provider; the budget counts what was paid for.
            usage.cached = usage.cached.min(usage.input);
            result.usage.add(usage);
            db::append(store, &session_id, &reply.message, now_ms())?;
            messages.push(reply.message.clone());

            if reply.message.tool_calls.is_empty() {
                result.text = reply.message.content;
                result.end = RunEnd::Done;
                return Ok(());
            }
            for call in &reply.message.tool_calls {
                // Every call the model made gets an answer, so the session stays whole.
                let (ok, text) = match names.get(&call.name) {
                    _ if *stopped.borrow() => (false, "error: the user stopped this run".to_string()),
                    None => (false, format!("error: there is no tool named {}", call.name)),
                    Some(capability) => {
                        match self
                            .ctx
                            .invoke_as(capability, call.arguments.clone(), &sub, Some(&run))
                            .await
                        {
                            Ok(v) => (true, self.shown(v).await),
                            Err(e) => (false, format!("error: {e}")),
                        }
                    }
                };
                let step = RunStep {
                    name: names.get(&call.name).cloned().unwrap_or_else(|| call.name.clone()),
                    arguments: call.arguments.clone(),
                    ok,
                    preview: cut(&text, 300),
                };
                self.ctx
                    .emit_following(agent::TOPIC_STEP, &run, serde_json::to_value(&step)?)?;
                result.steps.push(step);
                let message = Message::tool(call.id.clone(), text);
                db::append(store, &session_id, &message, now_ms())?;
                messages.push(message);
            }
            if *stopped.borrow() {
                result.end = RunEnd::Stopped;
                return Ok(());
            }
            // In a background run the notification is the answer: asking the model once
            // more, only to hear that it is done, would cost a whole context again.
            if kind != RunKind::Chat && told(&result.steps[result.steps.len() - reply.message.tool_calls.len()..]) {
                result.end = RunEnd::Done;
                return Ok(());
            }
        }
        result.end = RunEnd::MaxSteps;
        Ok(())
    }

    /// A tool result as the model sees it: JSON text, the tail kept out of the context
    /// when it is long.
    async fn shown(&self, value: Value) -> String {
        let text = match value {
            Value::String(s) => s,
            other => other.to_string(),
        };
        let keep = self.cfg.tool_result_chars;
        if text.chars().count() <= keep {
            return text;
        }
        if self.ctx.has(context::SPILL) {
            let spilled = self
                .ctx
                .invoke(context::SPILL, json!(Spill { text: text.clone(), keep }))
                .await
                .and_then(|v| Ok(serde_json::from_value::<Spilled>(v)?));
            if let Ok(s) = spilled {
                return s.text;
            }
        }
        cut(&text, keep)
    }
}
