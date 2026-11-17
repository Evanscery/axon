//! Tools of MCP servers, as capabilities. Each server in the settings gets a task that
//! connects (Streamable HTTP, or a program over stdio on desktops), lists the server's
//! tools and registers one capability `mcp.<server>.<tool>` per tool; the agent offers
//! them as it offers its own (`mcp.*`). When the server says its tools changed, they are
//! listed again; when it goes away, its tools are withdrawn and it is tried again later,
//! waiting longer each time. A server that wants the user to sign in waits for
//! `mcpc.sign_in` (see `auth`).

mod auth;
pub mod config;
mod names;

use axon_contracts::mcp::{self, State};
use axon_kernel::capability::FnCapability;
use axon_kernel::{async_trait, CallCx, CapSpec, Capability, Ctx, Egress, Error, Manifest, Plugin, Result, Runtime};
use config::{McpConfig, Server};
use rmcp::model::{CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, ClientRequest, Implementation, PingRequest};
use rmcp::service::{NotificationContext, RoleClient, RunningService};
use rmcp::{ClientHandler, Peer, ServiceError, ServiceExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Notify};
use tokio::task::JoinHandle;

/// Whether a server can be a program here.
const PROGRAMS: bool = cfg!(not(target_os = "android"));
/// The longest a server may take to connect, or to list its tools.
const PATIENCE: Duration = Duration::from_secs(30);
/// The first wait before trying a server again.
const FIRST_RETRY: Duration = Duration::from_secs(2);
/// Characters of a reason a server failed.
const REASON_CHARS: usize = 300;

#[derive(Default)]
pub struct McpClient {
    tasks: Mutex<Vec<JoinHandle<()>>>,
    shared: Mutex<Option<Arc<Shared>>>,
}

struct Shared {
    ctx: Ctx,
    cfg: McpConfig,
    /// By server id, in the settings' order.
    states: Mutex<Vec<mcp::Server>>,
    /// By server id: wakes its task to try again now (after a sign-in).
    kicks: HashMap<String, Arc<Notify>>,
    /// By server id: a sign-in waiting for the browser.
    signing: Mutex<HashMap<String, JoinHandle<()>>>,
}

impl Shared {
    fn t(&self, key: &str, args: &[(&str, &str)]) -> String {
        let args: Vec<_> = args.iter().map(|(k, v)| (*k, (*v).into())).collect();
        self.ctx.i18n.t(key, &args)
    }

    fn set(&self, state: mcp::Server) {
        {
            let mut states = self.states.lock().unwrap();
            match states.iter_mut().find(|s| s.server == state.server) {
                Some(s) if *s == state => return,
                Some(s) => *s = state.clone(),
                None => states.push(state.clone()),
            }
        }
        if let Ok(payload) = serde_json::to_value(&state) {
            let _ = self.ctx.emit(mcp::TOPIC_SERVER, payload);
        }
    }

    /// The page the browser comes back to after a sign-in.
    fn page(&self, result: Result<(), &str>) -> String {
        let (title, text) = match result {
            Ok(()) => (self.t("mcp-signed-in", &[]), self.t("mcp-signed-in-note", &[])),
            Err(e) => (self.t("mcp-sign-in-failed", &[("error", &cut(e, REASON_CHARS))]), String::new()),
        };
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        format!(
            "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\"><title>Axon</title>\
             <body style=\"font:16px/1.5 system-ui,sans-serif;max-width:32rem;margin:15vh auto;padding:0 1rem\">\
             <h1 style=\"font-size:1.3rem\">{}</h1><p>{}</p></body>",
            esc(&title),
            esc(&text)
        )
    }

    fn failed(&self, server: &str, reason: String) {
        tracing::info!(server, %reason, "MCP server failed");
        self.set(mcp::Server { server: server.into(), state: State::Failed, tools: Vec::new(), error: Some(reason) });
    }
}

/// Whether the server turned the token (or its absence) down: HTTP 401 or 403, in the
/// words of rmcp's transport errors.
fn refused(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    ["authorization required", "auth required", "insufficient scope", "http 401", "http 403", "401 unauthorized", "403 forbidden"]
        .iter()
        .any(|s| error.contains(s))
}

fn cut(text: &str, chars: usize) -> String {
    let mut s: String = text.chars().take(chars).collect();
    if text.chars().count() > chars {
        s.push('…');
    }
    s
}

#[async_trait]
impl Plugin for McpClient {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "mcp-client".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: vec![mcp::FAMILY.into(), mcp::SERVERS.into(), mcp::SIGN_IN.into()],
            emits: vec![mcp::TOPIC_SERVER.into()],
            egress: Egress::ThirdParty,
            runtime: Runtime::Mcp,
            config_schema: serde_json::to_value(schemars::schema_for!(McpConfig)).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn egress(&self, config: &Value) -> Egress {
        match serde_json::from_value::<McpConfig>(config.clone()) {
            Ok(cfg) => cfg.egress(),
            Err(_) => Egress::ThirdParty,
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: McpConfig = ctx.config_as()?;
        ctx.i18n.load(
            "mcp",
            &[
                ("en", include_str!("../../../locales/en/mcp.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/mcp.ftl")),
                ("ja", include_str!("../../../locales/ja/mcp.ftl")),
            ],
        )?;
        let kicks = cfg.servers.iter().map(|s| (s.id.clone(), Arc::new(Notify::new()))).collect();
        let shared = Arc::new(Shared {
            ctx: ctx.clone(),
            cfg: cfg.clone(),
            states: Mutex::new(Vec::new()),
            kicks,
            signing: Mutex::new(HashMap::new()),
        });
        let mut tasks = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for server in &cfg.servers {
            let mut state = mcp::Server { server: server.id.clone(), ..Default::default() };
            let problem = match server.check() {
                Err(p) => Some(shared.t(p.message(), &[("id", &server.id)])),
                Ok(()) if !seen.insert(server.id.clone()) => Some(shared.t("mcp-twice", &[("id", &server.id)])),
                Ok(()) if server.is_program() && !PROGRAMS => Some(shared.t("mcp-no-programs", &[])),
                Ok(()) => None,
            };
            if let Some(problem) = problem {
                state.state = State::Failed;
                state.error = Some(problem);
                shared.states.lock().unwrap().push(state);
                continue;
            }
            if !server.enabled {
                state.state = State::Off;
                shared.states.lock().unwrap().push(state);
                continue;
            }
            shared.states.lock().unwrap().push(state);
            tasks.push(tokio::spawn(run(shared.clone(), server.clone())));
        }
        let states = shared.clone();
        ctx.provide(FnCapability::new(mcp::SERVERS, "MCP servers, their state and tools", move |_: Value, _cx| {
            let servers = mcp::Servers { programs: PROGRAMS, servers: states.states.lock().unwrap().clone() };
            async move { Ok(serde_json::to_value(servers)?) }
        }))?;
        let signer = shared.clone();
        ctx.provide(FnCapability::new(mcp::SIGN_IN, "Sign in to an MCP server that asks for it", move |args: Value, _cx| {
            let shared = signer.clone();
            async move { sign_in(shared, serde_json::from_value(args)?).await }
        }))?;
        *self.tasks.lock().unwrap() = tasks;
        *self.shared.lock().unwrap() = Some(shared);
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        // Dropping a connection's task closes it (and ends a program).
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
        if let Some(shared) = self.shared.lock().unwrap().take() {
            for (_, task) in shared.signing.lock().unwrap().drain() {
                task.abort();
            }
        }
        Ok(())
    }
}

/// Hears from a server that its tools changed.
#[derive(Clone)]
struct Watch {
    changed: mpsc::UnboundedSender<()>,
}

impl ClientHandler for Watch {
    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        let _ = self.changed.send(());
    }

    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(ClientCapabilities::default(), Implementation::new("axon", env!("CARGO_PKG_VERSION")))
    }
}

type Connection = RunningService<RoleClient, Watch>;

async fn connect(ctx: &Ctx, server: &Server, token: Option<String>, watch: Watch) -> std::result::Result<Connection, String> {
    if server.is_program() {
        return program(server, token, watch).await;
    }
    use rmcp::transport::auth::AuthClient;
    use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
    use rmcp::transport::StreamableHttpClientTransport;
    let mut config = StreamableHttpClientTransportConfig::with_uri(server.url.trim());
    if let Some(token) = token {
        config = config.auth_header(token);
        return watch.serve(StreamableHttpClientTransport::from_config(config)).await.map_err(|e| e.to_string());
    }
    match auth::signed_in(ctx, server).await? {
        Some(manager) => {
            let client = AuthClient::new(reqwest::Client::default(), manager);
            watch.serve(StreamableHttpClientTransport::with_client(client, config)).await.map_err(|e| e.to_string())
        }
        None => watch.serve(StreamableHttpClientTransport::from_config(config)).await.map_err(|e| e.to_string()),
    }
}

/// Starts signing in to a server; it connects once the user agreed in the browser.
async fn sign_in(shared: Arc<Shared>, request: mcp::SignIn) -> Result<Value> {
    let server = shared
        .cfg
        .servers
        .iter()
        .find(|s| s.id == request.server && s.enabled && !s.is_program() && shared.kicks.contains_key(&s.id))
        .cloned()
        .ok_or_else(|| Error::InvalidArgs { capability: mcp::SIGN_IN.into(), message: format!("no server {} to sign in to", request.server) })?;
    let started = auth::begin(&shared.ctx, &server)
        .await
        .map_err(|e| Error::Plugin(shared.t("mcp-sign-in-failed", &[("error", &cut(&e, REASON_CHARS))])))?;
    let page = started.page.clone();
    let waiting = shared.clone();
    let id = server.id.clone();
    let task = tokio::spawn(async move {
        let done = tokio::time::timeout(auth::SIGN_IN_PATIENCE, started.finish(|r| waiting.page(r))).await;
        match done {
            Ok(Ok(())) => {
                tracing::info!(server = %id, "signed in to MCP server");
                if let Some(kick) = waiting.kicks.get(&id) {
                    kick.notify_one();
                }
            }
            Ok(Err(e)) => waiting.set(mcp::Server {
                server: id.clone(),
                state: State::SignIn,
                tools: Vec::new(),
                error: Some(waiting.t("mcp-sign-in-failed", &[("error", &cut(&e, REASON_CHARS))])),
            }),
            // Left unfinished: the server still waits for a sign-in.
            Err(_) => {}
        }
        waiting.signing.lock().unwrap().remove(&id);
    });
    if let Some(earlier) = shared.signing.lock().unwrap().insert(server.id.clone(), task) {
        earlier.abort();
    }
    Ok(serde_json::to_value(mcp::SignInPage { url: page })?)
}

#[cfg(not(target_os = "android"))]
async fn program(server: &Server, token: Option<String>, watch: Watch) -> std::result::Result<Connection, String> {
    use rmcp::transport::TokioChildProcess;
    let mut command = tokio::process::Command::new(server.command.trim());
    command.args(&server.args).kill_on_drop(true);
    if let (Some(token), false) = (token, server.token_env.trim().is_empty()) {
        command.env(server.token_env.trim(), token);
    }
    #[cfg(windows)]
    {
        // No console window for it.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let (transport, _) = TokioChildProcess::builder(command)
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", server.command.trim()))?;
    watch.serve(transport).await.map_err(|e| e.to_string())
}

#[cfg(target_os = "android")]
async fn program(_: &Server, _: Option<String>, _: Watch) -> std::result::Result<Connection, String> {
    Err("programs do not run on this device".into())
}

/// One server, for as long as the plugin runs.
async fn run(shared: Arc<Shared>, server: Server) {
    let id = server.id.clone();
    let token = shared.ctx.secret(&server.secret_field()).ok().flatten();
    let longest = Duration::from_secs(shared.cfg.retry_seconds.max(5));
    let kick = shared.kicks.get(&id).cloned().unwrap_or_default();
    // Waits before trying again; a sign-in cuts the wait short.
    let rest = |wait: Duration| {
        let kick = kick.clone();
        async move {
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = kick.notified() => {}
            }
        }
    };
    let mut wait = FIRST_RETRY;
    loop {
        shared.set(mcp::Server { server: id.clone(), state: State::Connecting, ..Default::default() });
        let (changed_tx, mut changed) = mpsc::unbounded_channel();
        let connected = tokio::time::timeout(PATIENCE, connect(&shared.ctx, &server, token.clone(), Watch { changed: changed_tx })).await;
        let connection = match connected {
            Ok(Ok(connection)) => connection,
            Ok(Err(e)) if refused(&e) && token.is_none() && !server.is_program() => {
                // Asks for a sign-in: trying again changes nothing until the user signs in.
                shared.set(mcp::Server { server: id.clone(), state: State::SignIn, tools: Vec::new(), error: None });
                kick.notified().await;
                wait = FIRST_RETRY;
                continue;
            }
            Ok(Err(e)) => {
                let reason = if refused(&e) {
                    shared.t("mcp-refused", &[])
                } else {
                    shared.t("mcp-unreachable", &[("error", &cut(&e, REASON_CHARS))])
                };
                shared.failed(&id, reason);
                rest(wait).await;
                wait = (wait * 2).min(longest);
                continue;
            }
            Err(_) => {
                shared.failed(&id, shared.t("mcp-slow", &[]));
                rest(wait).await;
                wait = (wait * 2).min(longest);
                continue;
            }
        };
        let peer = connection.peer().clone();
        // Ends when the connection does; aborting it closes the connection.
        let mut ended = tokio::spawn(connection.waiting());
        // A connection over HTTP does not notice a server that went away until it asks
        // something: it asks now and then, and when a tool's call could not get through.
        let check = Arc::new(Notify::new());
        let every = Duration::from_secs(shared.cfg.check_seconds.max(1));
        let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        let mut ours: Vec<String> = Vec::new();
        let reason = 'connected: loop {
            match tokio::time::timeout(PATIENCE, peer.list_all_tools()).await {
                Ok(Ok(tools)) => {
                    let names = offer(&shared, &server, &peer, &check, tools, &mut ours);
                    shared.set(mcp::Server { server: id.clone(), state: State::Ready, tools: names, error: None });
                    wait = FIRST_RETRY;
                }
                Ok(Err(e)) => break shared.t("mcp-list", &[("error", &cut(&e.to_string(), REASON_CHARS))]),
                Err(_) => break shared.t("mcp-slow", &[]),
            }
            loop {
                tokio::select! {
                    Some(()) = changed.recv() => {
                        // Several notices in a row are one listing.
                        while changed.try_recv().is_ok() {}
                        break;
                    }
                    _ = &mut ended => break 'connected shared.t("mcp-closed", &[]),
                    _ = ticks.tick() => {}
                    _ = check.notified() => {}
                }
                let ping = ClientRequest::PingRequest(PingRequest { method: Default::default(), extensions: Default::default() });
                if !matches!(tokio::time::timeout(PATIENCE, peer.send_request(ping)).await, Ok(Ok(_))) {
                    break 'connected shared.t("mcp-closed", &[]);
                }
            }
        };
        for name in ours.drain(..) {
            shared.ctx.withdraw(&name);
        }
        ended.abort();
        shared.failed(&id, reason);
        rest(wait).await;
        wait = (wait * 2).min(longest);
    }
}

/// Registers the server's tools (those the settings allow) in place of the ones before.
/// The tools' names as the server gives them.
fn offer(
    shared: &Arc<Shared>,
    server: &Server,
    peer: &Peer<RoleClient>,
    check: &Arc<Notify>,
    tools: Vec<rmcp::model::Tool>,
    ours: &mut Vec<String>,
) -> Vec<String> {
    for name in ours.drain(..) {
        shared.ctx.withdraw(&name);
    }
    let mut taken = std::collections::BTreeSet::new();
    let mut offered = Vec::new();
    for tool in tools {
        if !server.tools.is_empty() && !server.tools.iter().any(|t| *t == tool.name) {
            continue;
        }
        let name = names::capability(&server.id, &tool.name, &taken);
        taken.insert(name.clone());
        let mut schema = Value::Object((*tool.input_schema).clone());
        if schema.get("type").is_none() {
            schema["type"] = json!("object");
        }
        let description = tool
            .description
            .as_deref()
            .filter(|d| !d.trim().is_empty())
            .map(str::to_string)
            .or_else(|| tool.title.clone())
            .unwrap_or_else(|| tool.name.to_string());
        let capability = Arc::new(Tool {
            spec: CapSpec { name: name.clone(), description: cut(&description, 2000), input_schema: schema },
            tool: tool.name.to_string(),
            peer: peer.clone(),
            check: check.clone(),
            shared: shared.clone(),
        });
        match shared.ctx.provide(capability) {
            Ok(()) => {
                ours.push(name);
                offered.push(tool.name.to_string());
            }
            Err(e) => tracing::warn!(server = %server.id, tool = %tool.name, "not offered: {e}"),
        }
    }
    offered
}

/// One tool of a server.
struct Tool {
    spec: CapSpec,
    /// The server's name for it.
    tool: String,
    peer: Peer<RoleClient>,
    /// Asks the server's task to see whether the server is still there.
    check: Arc<Notify>,
    shared: Arc<Shared>,
}

#[async_trait]
impl Capability for Tool {
    fn spec(&self) -> CapSpec {
        self.spec.clone()
    }

    async fn invoke(&self, args: Value, _cx: &CallCx) -> Result<Value> {
        let mut params = CallToolRequestParams::new(self.tool.clone());
        match args {
            Value::Object(arguments) => params = params.with_arguments(arguments),
            Value::Null => {}
            other => return Err(Error::Plugin(format!("{}: the arguments must be an object, not {other}", self.spec.name))),
        }
        let patience = Duration::from_secs(self.shared.cfg.call_seconds.max(1));
        let result = match tokio::time::timeout(patience, self.peer.call_tool(params)).await {
            Ok(Ok(result)) => result,
            Ok(Err(e)) => {
                if matches!(e, ServiceError::TransportSend(_) | ServiceError::TransportClosed) {
                    self.check.notify_one();
                }
                return Err(Error::Plugin(self.shared.t("mcp-call", &[("tool", &self.spec.name), ("error", &cut(&e.to_string(), REASON_CHARS))])))
            }
            Err(_) => {
                let seconds = patience.as_secs().to_string();
                return Err(Error::Plugin(self.shared.t("mcp-call-slow", &[("tool", &self.spec.name), ("seconds", &seconds)])));
            }
        };
        let (answer, failed) = answer(&result, self.shared.cfg.result_chars.max(100));
        if failed {
            let text = match answer {
                Value::String(s) => s,
                other => other.to_string(),
            };
            return Err(Error::Plugin(self.shared.t("mcp-call", &[("tool", &self.spec.name), ("error", &text)])));
        }
        Ok(answer)
    }
}

/// What a tool answered, for the assistant: its text, or its structured answer when it
/// gave no text; whether it reported an error.
fn answer(result: &CallToolResult, chars: usize) -> (Value, bool) {
    let failed = result.is_error == Some(true);
    let mut parts = Vec::new();
    for block in &result.content {
        let Ok(block) = serde_json::to_value(block) else { continue };
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
        let part = match block.get("type").and_then(Value::as_str) {
            Some("text") => text(&block, "text"),
            Some("image") => Some(format!("[image {}]", text(&block, "mimeType").unwrap_or_default())),
            Some("audio") => Some(format!("[audio {}]", text(&block, "mimeType").unwrap_or_default())),
            Some("resource") => block.get("resource").and_then(|r| text(r, "text").or_else(|| text(r, "uri").map(|u| format!("[{u}]")))),
            Some("resource_link") => text(&block, "uri").map(|u| format!("[{u}]")),
            _ => None,
        };
        parts.extend(part);
    }
    let structured = result.structured_content.clone().filter(|v| !v.is_null());
    let value = match (parts.is_empty(), structured) {
        (true, Some(value)) if value.to_string().chars().count() <= chars => value,
        (true, Some(value)) => Value::String(cut(&value.to_string(), chars)),
        _ => Value::String(cut(&parts.join("\n\n"), chars)),
    };
    (value, failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::ContentBlock;

    #[test]
    fn an_answer_is_its_text_or_else_its_structure() {
        let r = CallToolResult::success(vec![ContentBlock::text("one"), ContentBlock::text("two")]);
        assert_eq!(answer(&r, 100), (json!("one\n\ntwo"), false));
        let r = CallToolResult::structured(json!({ "temp": 21 }));
        // `structured` also writes the structure as text; the text is what is handed over.
        assert_eq!(answer(&r, 100).0, json!("{\"temp\":21}"));
        let mut r = CallToolResult::success(vec![]);
        r.structured_content = Some(json!({ "temp": 21 }));
        assert_eq!(answer(&r, 100), (json!({ "temp": 21 }), false));
        assert_eq!(answer(&r, 5).0, json!("{\"tem…"));
        let r = CallToolResult::error(vec![ContentBlock::text("no such city")]);
        assert_eq!(answer(&r, 100), (json!("no such city"), true));
        let r = CallToolResult::success(vec![ContentBlock::text("x".repeat(50))]);
        assert_eq!(answer(&r, 10).0.as_str().unwrap().chars().count(), 11);
    }
}
