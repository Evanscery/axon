//! Outside agents as tools. Each agent in the settings (a program that speaks ACP: Claude
//! Code through its ACP adapter, Gemini CLI, Codex, goose, dsh …) becomes the capability
//! `external.<agent>`; the assistant hands it a task and gets its answer back. The program
//! is started with the first task and closed after a while without one; it keeps its
//! sessions meanwhile, so a follow-up task can go on where the last one stopped.
//!
//! The agent works in its folder with its own model and tools. When it asks before a step,
//! the settings answer for the user: `read` lets it look (read, search, think, fetch),
//! `edit` also change files, `all` also run commands; what is not allowed is refused and
//! reported with the answer. Desktops only: a phone runs no such programs.

mod acp;

use acp::{Client, Event};
use axon_contracts::external::{self, Agent, Agents, Answer, State, Task};
use axon_kernel::capability::{CallCx, CapSpec, Capability, FnCapability};
use axon_kernel::{Egress, Runtime};
use axon_kernel::{async_trait, Ctx, Error, Manifest, Plugin, Result, Value};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

fn yes() -> bool {
    true
}
fn minutes_default() -> f64 {
    20.0
}
fn idle_default() -> f64 {
    10.0
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ExternalConfig {
    /// The agents, by a short name of letters, digits, `_` and `-`.
    #[schemars(extend("x-level" = "advanced"))]
    pub agents: BTreeMap<String, AgentConfig>,
    /// Longest one task may take, in minutes; then it is cancelled.
    #[schemars(extend("x-level" = "advanced"))]
    pub minutes: f64,
    /// Minutes without a task after which the program is closed (and its sessions end).
    #[schemars(extend("x-level" = "advanced"))]
    pub idle_minutes: f64,
}

impl Default for ExternalConfig {
    fn default() -> Self {
        ExternalConfig { agents: BTreeMap::new(), minutes: minutes_default(), idle_minutes: idle_default() }
    }
}

/// What the agent may do without the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Allow {
    /// Look: read, search, think, fetch.
    #[default]
    Read,
    /// Also change, move and delete files.
    Edit,
    /// Also run commands.
    All,
}

impl Allow {
    fn covers(self, kind: &str) -> bool {
        match kind {
            "read" | "search" | "think" | "fetch" | "switch_mode" => true,
            "edit" | "delete" | "move" => self != Allow::Read,
            _ => self == Allow::All,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct AgentConfig {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// What to hand it, for the assistant: "coding in the app's repository".
    #[serde(default)]
    pub description: String,
    /// The program, e.g. `npx`, `gemini`, `codex-acp`.
    #[serde(default)]
    pub command: String,
    /// Its arguments, e.g. `["-y", "@zed-industries/claude-code-acp"]` or `["--experimental-acp"]`.
    #[serde(default)]
    pub args: Vec<String>,
    /// The folder it works in.
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub allow: Allow,
}

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Characters of the agent's words kept in the answer (its last ones).
const TEXT_CHARS: usize = 12_000;
const STEPS: usize = 60;

fn tail(text: &str, chars: usize) -> String {
    let n = text.chars().count();
    if n <= chars {
        return text.to_string();
    }
    let kept: String = text.chars().skip(n - chars).collect();
    format!("…{kept}")
}

/// One agent: its settings and, while it runs, its program.
struct Runner {
    id: String,
    config: AgentConfig,
    client: tokio::sync::Mutex<Option<Arc<Client>>>,
    /// Tasks under way, and when the last one ended.
    busy: Mutex<(u32, Instant)>,
    limit: Duration,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    agents: Mutex<Vec<Agent>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    runners: Mutex<Vec<Arc<Runner>>>,
}

impl Shared {
    fn set(&self, id: &str, f: impl FnOnce(&mut Agent)) {
        if let Some(a) = self.agents.lock().unwrap().iter_mut().find(|a| a.agent == id) {
            f(a);
        }
    }
}

impl Runner {
    async fn client(&self) -> std::result::Result<Arc<Client>, String> {
        let mut slot = self.client.lock().await;
        if let Some(c) = slot.as_ref().filter(|c| c.alive()) {
            return Ok(c.clone());
        }
        *slot = None;
        let c = Client::start(self.config.command.trim(), &self.config.args, self.config.folder.trim()).await;
        let c = c.inspect_err(|e| self.shared.set(&self.id, |a| (a.state, a.error) = (State::Failed, Some(e.clone()))))?;
        let program = c.program().map(str::to_string);
        self.shared.set(&self.id, |a| (a.state, a.error, a.program) = (State::Ready, None, program));
        *slot = Some(c.clone());
        Ok(c)
    }

    async fn run(&self, task: Task) -> std::result::Result<Answer, String> {
        if task.task.trim().is_empty() {
            return Err("the task is empty".into());
        }
        let client = self.client().await?;
        let session = match task.session.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => s.to_string(),
            None => client.new_session(self.config.folder.trim()).await?,
        };
        let (mut events, mut done) = client.prompt(&session, &task.task).await?;
        let mut answer = Answer { session: session.clone(), ..Default::default() };
        let mut text = String::new();
        // Steps by id, in the order they came: title, kind, status.
        let mut steps: Vec<(String, String, String, String)> = Vec::new();
        let deadline = tokio::time::Instant::now() + self.limit;
        let mut cancelled = false;
        let result = loop {
            tokio::select! {
                biased;
                Some(event) = events.recv() => match event {
                    Event::Update(params) => update(&params["update"], &mut text, &mut steps),
                    Event::Permission { id, params } => {
                        let call = &params["toolCall"];
                        let step = call["toolCallId"].as_str().unwrap_or_default();
                        let known = steps.iter().find(|s| s.0 == step);
                        let kind = call["kind"].as_str().or(known.map(|s| s.2.as_str())).unwrap_or("other").to_string();
                        let title = call["title"].as_str().or(known.map(|s| s.1.as_str())).unwrap_or(&kind).to_string();
                        let allowed = !cancelled && self.config.allow.covers(&kind);
                        let wanted: &[&str] = if allowed { &["allow_once", "allow_always"] } else { &["reject_once", "reject_always"] };
                        let options = params["options"].as_array().cloned().unwrap_or_default();
                        let option = wanted.iter().find_map(|w| options.iter().find(|o| o["kind"] == *w));
                        let outcome = match option {
                            Some(o) if !cancelled => json!({ "outcome": "selected", "optionId": o["optionId"] }),
                            _ => json!({ "outcome": "cancelled" }),
                        };
                        if !allowed && !cancelled {
                            answer.refused.push(title);
                        }
                        let _ = client.respond(id, json!({ "outcome": outcome })).await;
                    }
                },
                r = &mut done => break r.unwrap_or_else(|_| Err("the program ended".into())),
                _ = tokio::time::sleep_until(deadline), if !cancelled => {
                    cancelled = true;
                    let _ = client.notify("session/cancel", json!({ "sessionId": session })).await;
                    // It has a little while to stop and answer `cancelled`.
                    let _ = tokio::time::timeout(Duration::from_secs(15), &mut done).await
                        .map(|r| r.unwrap_or_else(|_| Err("the program ended".into())));
                    break Ok(json!({ "stopReason": "time" }));
                }
            }
        };
        // The reader hands updates over before the answer: what came first is queued.
        while let Ok(event) = events.try_recv() {
            if let Event::Update(params) = event {
                update(&params["update"], &mut text, &mut steps);
            }
        }
        client.finish(&session);
        let result = result?;
        answer.stop = if cancelled { "time".into() } else { result["stopReason"].as_str().unwrap_or("end_turn").to_string() };
        answer.text = tail(text.trim(), TEXT_CHARS);
        let skipped = steps.len().saturating_sub(STEPS);
        answer.steps = steps
            .into_iter()
            .skip(skipped)
            .map(|(_, title, _, status)| if status.is_empty() { title } else { format!("{title}: {status}") })
            .collect();
        Ok(answer)
    }
}

/// Takes in one `session/update`.
fn update(u: &Value, text: &mut String, steps: &mut Vec<(String, String, String, String)>) {
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    match u["sessionUpdate"].as_str().unwrap_or_default() {
        "agent_message_chunk" => {
            if u["content"]["type"] == "text" {
                text.push_str(u["content"]["text"].as_str().unwrap_or_default());
            }
        }
        "tool_call" => {
            let id = s(&u["toolCallId"]);
            steps.retain(|x| x.0 != id);
            steps.push((id, s(&u["title"]), s(&u["kind"]), s(&u["status"])));
        }
        "tool_call_update" => {
            let id = s(&u["toolCallId"]);
            if !steps.iter().any(|x| x.0 == id) {
                steps.push((id.clone(), String::new(), String::new(), String::new()));
            }
            let step = steps.iter_mut().find(|x| x.0 == id).expect("just made");
            for (field, slot) in [("title", &mut step.1), ("kind", &mut step.2), ("status", &mut step.3)] {
                if let Some(v) = u[field].as_str() {
                    *slot = v.to_string();
                }
            }
        }
        _ => {}
    }
}

struct Tool {
    spec: CapSpec,
    runner: Arc<Runner>,
}

#[async_trait]
impl Capability for Tool {
    fn spec(&self) -> CapSpec {
        self.spec.clone()
    }

    async fn invoke(&self, args: Value, _cx: &CallCx) -> Result<Value> {
        let task: Task = serde_json::from_value(args).map_err(|e| Error::Plugin(format!("{}: {e}", self.spec.name)))?;
        let r = &self.runner;
        {
            let mut busy = r.busy.lock().unwrap();
            busy.0 += 1;
        }
        r.shared.set(&r.id, |a| a.state = State::Busy);
        let answer = r.run(task).await;
        let still = {
            let mut busy = r.busy.lock().unwrap();
            busy.0 -= 1;
            busy.1 = Instant::now();
            busy.0
        };
        let alive = r.client.lock().await.as_ref().is_some_and(|c| c.alive());
        r.shared.set(&r.id, |a| {
            if let Err(e) = &answer {
                a.error = Some(e.clone());
            }
            a.state = match (still, alive) {
                (0, true) => State::Ready,
                (0, false) => State::Failed,
                _ => State::Busy,
            };
        });
        let answer = answer.map_err(|e| Error::Plugin(format!("{}: {e}", r.id)))?;
        Ok(serde_json::to_value(answer)?)
    }
}

#[derive(Default)]
pub struct ExternalAgent {
    shared: Arc<Shared>,
}

#[async_trait]
impl Plugin for ExternalAgent {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "external-agent".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: vec![external::FAMILY.into(), external::LIST.into()],
            runtime: Runtime::ExternalAgent,
            egress: Egress::ThirdParty,
            config_schema: serde_json::to_value(schemars::schema_for!(ExternalConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    /// The programs talk to their own model services, wherever those are.
    fn egress(&self, config: &Value) -> Egress {
        let config: ExternalConfig = serde_json::from_value(config.clone()).unwrap_or_default();
        if config.agents.values().any(|a| a.enabled) && cfg!(not(target_os = "android")) {
            Egress::ThirdParty
        } else {
            Egress::None
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let config: ExternalConfig = ctx.config_as()?;
        let shared = self.shared.clone();
        ctx.provide(FnCapability::new(external::LIST, "Outside agents and their state", move |_: Value, _cx| {
            let agents = shared.agents.lock().unwrap().clone();
            async move { Ok(serde_json::to_value(Agents { programs: cfg!(not(target_os = "android")), agents })?) }
        }))?;
        let limit = Duration::from_secs_f64((config.minutes.max(0.0) * 60.0).max(1.0));
        let mut agents = Vec::new();
        for (id, ac) in &config.agents {
            let mut agent = Agent { agent: id.clone(), ..Default::default() };
            let problem = if !ac.enabled {
                agent.state = State::Off;
                None
            } else if !valid_name(id) {
                Some("the name may have letters, digits, _ and - only")
            } else if cfg!(target_os = "android") {
                Some("outside agents run on computers only")
            } else if ac.command.trim().is_empty() {
                Some("the program to start is missing")
            } else if ac.folder.trim().is_empty() || !std::path::Path::new(ac.folder.trim()).is_dir() {
                Some("the folder it works in is missing or not a folder")
            } else {
                None
            };
            if let Some(p) = problem {
                agent.state = State::Failed;
                agent.error = Some(p.into());
            }
            let ready = ac.enabled && problem.is_none();
            agents.push(agent);
            if !ready {
                continue;
            }
            let runner = Arc::new(Runner {
                id: id.clone(),
                config: ac.clone(),
                client: tokio::sync::Mutex::new(None),
                busy: Mutex::new((0, Instant::now())),
                limit,
                shared: self.shared.clone(),
            });
            let about = if ac.description.trim().is_empty() { String::new() } else { format!(" For: {}.", ac.description.trim()) };
            let may = match ac.allow {
                Allow::Read => "It may only look, not change files or run commands.",
                Allow::Edit => "It may change files there, not run commands.",
                Allow::All => "It may change files and run commands there.",
            };
            let description = format!(
                "Hand a task to {id}, an outside agent working in {} with its own model and tools.{about} {may} \
                 Describe the task in full: it knows nothing of this conversation. Its answer gives a session to \
                 pass back with a follow-up task.",
                ac.folder.trim()
            );
            let input = serde_json::to_value(schemars::schema_for!(Task)).unwrap_or(Value::Null);
            let tool = Arc::new(Tool {
                spec: CapSpec { name: format!("{}{id}", external::PREFIX), description, input_schema: input },
                runner: runner.clone(),
            });
            if let Err(e) = ctx.provide(tool) {
                let error = e.to_string();
                if let Some(a) = agents.last_mut() {
                    (a.state, a.error) = (State::Failed, Some(error));
                }
                continue;
            }
            self.shared.runners.lock().unwrap().push(runner);
        }
        *self.shared.agents.lock().unwrap() = agents;

        // Programs without a task for a while are closed.
        let idle = Duration::from_secs_f64((config.idle_minutes.max(0.0) * 60.0).max(1.0));
        let shared = self.shared.clone();
        let reaper = tokio::spawn(async move {
            let mut tick = tokio::time::interval(idle.min(Duration::from_secs(60)));
            loop {
                tick.tick().await;
                let runners = shared.runners.lock().unwrap().clone();
                for r in runners {
                    let quiet = {
                        let busy = r.busy.lock().unwrap();
                        busy.0 == 0 && busy.1.elapsed() >= idle
                    };
                    if !quiet {
                        continue;
                    }
                    if let Some(c) = r.client.lock().await.take() {
                        c.close();
                        shared.set(&r.id, |a| (a.state, a.error) = (State::Idle, None));
                    }
                }
            }
        });
        self.shared.tasks.lock().unwrap().push(reaper);
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        for t in self.shared.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        let runners: Vec<_> = self.shared.runners.lock().unwrap().drain(..).collect();
        for r in runners {
            if let Some(c) = r.client.lock().await.take() {
                c.close();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_setting_lets_through() {
        assert!(Allow::Read.covers("read") && Allow::Read.covers("search") && !Allow::Read.covers("edit"));
        assert!(Allow::Edit.covers("delete") && !Allow::Edit.covers("execute") && !Allow::Edit.covers("other"));
        assert!(Allow::All.covers("execute") && Allow::All.covers("other"));
    }

    #[test]
    fn long_words_keep_their_end() {
        assert_eq!(tail("abcdef", 3), "…def");
        assert_eq!(tail("abc", 3), "abc");
    }
}
