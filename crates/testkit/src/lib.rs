//! Offline stand-ins for the parts that cost money. Each takes the real plugin's name and
//! provides the real capability, so the plugin under test cannot tell the difference.
//!
//! No test in this repository calls a real model unless it goes through the budgeted
//! acceptance harness (see docs/TESTING.md).

use axon_contracts::agent::{self, RunRequest, RunResult, RunStep};
use axon_contracts::judge::{self, Answer, JudgeRequest, JudgeResponse};
use axon_contracts::models::{self, ChatRequest, ChatResponse, Message, RoleInfo, Stop, ToolCall};
use axon_contracts::{notify, Usage};
use axon_kernel::capability::FnCapability;
use axon_kernel::{async_trait, Ctx, Manifest, Plugin, Registry, Result};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// The shipped registry, for tests that load real plugins next to fakes.
pub fn registry() -> Registry {
    Registry::builtin()
}

type JudgeScript = dyn Fn(&JudgeRequest) -> Result<BTreeMap<String, Answer>> + Send + Sync;

/// A judge that answers from a script. Records every request.
#[derive(Clone)]
pub struct FakeJudge {
    script: Arc<JudgeScript>,
    pub requests: Arc<Mutex<Vec<JudgeRequest>>>,
}

impl FakeJudge {
    pub fn new(
        script: impl Fn(&JudgeRequest) -> Result<BTreeMap<String, Answer>> + Send + Sync + 'static,
    ) -> Self {
        FakeJudge {
            script: Arc::new(script),
            requests: Default::default(),
        }
    }

    /// Answers every question with the same probabilities for its first options, in
    /// order: `uniform(&[0.8, 0.15, 0.05])`.
    pub fn uniform(probabilities: &'static [f64]) -> Self {
        FakeJudge::new(move |req| {
            Ok(req
                .questions
                .iter()
                .map(|(name, q)| {
                    let scores = q
                        .criteria
                        .iter()
                        .enumerate()
                        .map(|(i, c)| (c.clone(), probabilities.get(i).copied().unwrap_or(0.0)));
                    (name.clone(), Answer::from_scores(scores))
                })
                .collect())
        })
    }

    pub fn calls(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

/// `answer(&[("now", 0.8), ("later", 0.15), ("ignore", 0.05)])`
pub fn answer(scores: &[(&str, f64)]) -> Answer {
    Answer::from_scores(scores.iter().map(|(k, v)| (k.to_string(), *v)))
}

#[async_trait]
impl Plugin for FakeJudge {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "judge".into(),
            version: "fake".into(),
            provides: vec![judge::DECIDE.into()],
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let this = self.clone();
        ctx.provide(FnCapability::new(
            judge::DECIDE,
            "Scripted judge.",
            move |req: JudgeRequest, _cx| {
                let this = this.clone();
                async move {
                    this.requests.lock().unwrap().push(req.clone());
                    let answers = (this.script)(&req)?;
                    Ok(serde_json::to_value(JudgeResponse {
                        answers,
                        backend: "fake".into(),
                        usage: Usage::default(),
                        ms: 0,
                    })?)
                }
            },
        ))
    }
}

/// What a scripted run does.
#[derive(Debug, Clone, Default)]
pub struct Scripted {
    /// Final text.
    pub text: String,
    /// Whether the run "calls" `notify.send` (recorded as a step; nothing is sent).
    pub notifies: bool,
    pub tokens: u64,
    /// Fail the run with this error.
    pub error: Option<String>,
}

type AgentScript = dyn Fn(&RunRequest) -> Scripted + Send + Sync;

/// An agent that records run requests and returns scripted results without any model.
#[derive(Clone)]
pub struct FakeAgent {
    script: Arc<AgentScript>,
    pub requests: Arc<Mutex<Vec<RunRequest>>>,
}

impl FakeAgent {
    pub fn new(script: impl Fn(&RunRequest) -> Scripted + Send + Sync + 'static) -> Self {
        FakeAgent {
            script: Arc::new(script),
            requests: Default::default(),
        }
    }

    pub fn runs(&self) -> Vec<RunRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl Plugin for FakeAgent {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "agent".into(),
            version: "fake".into(),
            provides: vec![agent::RUN.into()],
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let this = self.clone();
        ctx.provide(FnCapability::new(
            agent::RUN,
            "Scripted agent.",
            move |req: RunRequest, _cx| {
                let this = this.clone();
                async move {
                    let n = {
                        let mut reqs = this.requests.lock().unwrap();
                        reqs.push(req.clone());
                        reqs.len()
                    };
                    let s = (this.script)(&req);
                    let steps = if s.notifies {
                        vec![RunStep {
                            name: notify::SEND.into(),
                            ok: true,
                            ..Default::default()
                        }]
                    } else {
                        Vec::new()
                    };
                    Ok(serde_json::to_value(RunResult {
                        run: format!("run{n}"),
                        session: format!("s{n}"),
                        kind: req.kind,
                        text: s.text,
                        steps,
                        usage: Usage {
                            input: s.tokens,
                            ..Default::default()
                        },
                        end: if s.error.is_some() {
                            agent::RunEnd::Error
                        } else {
                            agent::RunEnd::Done
                        },
                        error: s.error,
                    })?)
                }
            },
        ))
    }
}

type ModelScript = dyn Fn(&ChatRequest, usize) -> Result<Reply> + Send + Sync;

/// What a scripted model answers.
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub text: String,
    /// Tools to call: capability name as the model was offered it, and arguments.
    pub calls: Vec<(String, axon_kernel::Value)>,
    pub usage: Usage,
}

impl Reply {
    pub fn text(text: &str) -> Self {
        Reply {
            text: text.into(),
            usage: Usage { input: 100, output: 20, cached: 0 },
            ..Default::default()
        }
    }
    pub fn call(name: &str, arguments: axon_kernel::Value) -> Self {
        Reply {
            calls: vec![(name.into(), arguments)],
            usage: Usage { input: 100, output: 20, cached: 0 },
            ..Default::default()
        }
    }
}

/// A model gateway that answers from a script: `script(request, n)` where `n` counts
/// calls from 0. Records every request. Every role has the same window.
#[derive(Clone)]
pub struct FakeModel {
    script: Arc<ModelScript>,
    pub requests: Arc<Mutex<Vec<ChatRequest>>>,
    pub window: u32,
}

impl FakeModel {
    pub fn new(script: impl Fn(&ChatRequest, usize) -> Result<Reply> + Send + Sync + 'static) -> Self {
        FakeModel {
            script: Arc::new(script),
            requests: Default::default(),
            window: 32_000,
        }
    }

    pub fn window(mut self, window: u32) -> Self {
        self.window = window;
        self
    }

    pub fn calls(&self) -> Vec<ChatRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct NoArgs {}

#[async_trait]
impl Plugin for FakeModel {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "models".into(),
            version: "fake".into(),
            provides: vec![models::CHAT.into(), models::ROLES.into()],
            emits: vec![models::TOPIC_DELTA.into()],
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let this = self.clone();
        let bus = ctx.clone();
        ctx.provide(FnCapability::new(
            models::CHAT,
            "Scripted model.",
            move |req: ChatRequest, cx| {
                let (this, bus) = (this.clone(), bus.clone());
                async move {
                    let n = {
                        let mut reqs = this.requests.lock().unwrap();
                        reqs.push(req.clone());
                        reqs.len() - 1
                    };
                    let reply = (this.script)(&req, n)?;
                    if req.stream && !reply.text.is_empty() {
                        let delta = serde_json::to_value(models::Delta { text: reply.text.clone() })?;
                        match &cx.corr {
                            Some(corr) => bus.emit_following(models::TOPIC_DELTA, corr, delta)?,
                            None => bus.emit(models::TOPIC_DELTA, delta)?,
                        };
                    }
                    let mut message = Message::assistant(reply.text);
                    message.tool_calls = reply
                        .calls
                        .into_iter()
                        .enumerate()
                        .map(|(i, (name, arguments))| ToolCall { id: format!("call{n}_{i}"), name, arguments })
                        .collect();
                    Ok(serde_json::to_value(ChatResponse {
                        stop: if message.tool_calls.is_empty() { Stop::End } else { Stop::ToolCalls },
                        message,
                        usage: reply.usage,
                        provider: "fake".into(),
                        model: "fake".into(),
                    })?)
                }
            },
        ))?;
        let window = self.window;
        ctx.provide(FnCapability::new(models::ROLES, "Scripted roles.", move |_: NoArgs, _cx| async move {
            let roles: Vec<RoleInfo> = ["chat", "wake", "reflect", "compact"]
                .iter()
                .map(|r| RoleInfo {
                    role: r.to_string(),
                    provider: "fake".into(),
                    model: "fake".into(),
                    window,
                    tools: true,
                    local: false,
                })
                .collect();
            Ok(serde_json::to_value(roles)?)
        }))
    }
}
