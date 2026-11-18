//! The client side of ACP v1 (https://agentclientprotocol.com): JSON-RPC 2.0, one message
//! per line over the program's stdin and stdout. Only what handing over a task needs:
//! `initialize`, `session/new`, `session/prompt`, `session/cancel`, the `session/update`
//! notifications, and `session/request_permission`. The client offers the agent no file
//! system or terminal of its own (it uses its own tools in its folder), so `fs/*` and
//! `terminal/*` requests are refused.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};

pub type Result<T> = std::result::Result<T, String>;

/// What the agent sent about one session while a prompt runs.
#[derive(Debug)]
pub enum Event {
    Update(Value),
    /// A `session/request_permission`: answer with `Client::respond`.
    Permission { id: Value, params: Value },
}

/// ACP's error code for "sign in first".
const AUTH_REQUIRED: i64 = -32000;

pub struct Client {
    stdin: tokio::sync::Mutex<ChildStdin>,
    next: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>,
    sessions: Mutex<HashMap<String, mpsc::UnboundedSender<Event>>>,
    closed: AtomicBool,
    /// The last lines the program wrote to stderr, to say why it ended.
    stderr: Arc<Mutex<Vec<String>>>,
    child: Mutex<Option<Child>>,
    /// `name version` from `initialize`.
    program: OnceLock<String>,
}

fn spawn(command: &str, args: &[String], folder: &str) -> std::io::Result<Child> {
    let attempt = |program: &str| {
        let mut c = Command::new(program);
        c.args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if !folder.is_empty() {
            c.current_dir(folder);
        }
        #[cfg(windows)]
        {
            // No console window for it.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        c.spawn()
    };
    match attempt(command) {
        // `npx`, `uvx` … are .cmd files on Windows, not found without the extension.
        Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::NotFound && !command.contains('.') => {
            attempt(&format!("{command}.cmd"))
        }
        r => r,
    }
}

impl Client {
    /// Starts the program and agrees on the protocol.
    pub async fn start(command: &str, args: &[String], folder: &str) -> Result<Arc<Client>> {
        let mut child = spawn(command, args, folder).map_err(|e| format!("{command}: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take().ok_or("no stderr")?;
        let tail = Arc::new(Mutex::new(Vec::<String>::new()));
        {
            let tail = tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let mut t = tail.lock().unwrap();
                    t.push(line.chars().take(400).collect());
                    let n = t.len();
                    if n > 6 {
                        t.drain(..n - 6);
                    }
                }
            });
        }
        let client = Arc::new(Client {
            stdin: tokio::sync::Mutex::new(stdin),
            next: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
            stderr: tail,
            child: Mutex::new(Some(child)),
            program: OnceLock::new(),
        });
        tokio::spawn(read(Arc::downgrade(&client), stdout));
        let init = json!({
            "protocolVersion": 1,
            "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
            "clientInfo": { "name": "axon", "version": env!("CARGO_PKG_VERSION") },
        });
        let answer = tokio::time::timeout(Duration::from_secs(60), client.request("initialize", init))
            .await
            .map_err(|_| "it did not answer within a minute: is it an ACP agent?".to_string())??;
        if answer["protocolVersion"].as_u64() != Some(1) {
            return Err(format!("it speaks ACP version {}, not 1", answer["protocolVersion"]));
        }
        let info = &answer["agentInfo"];
        let name = [info["title"].as_str().or(info["name"].as_str()), info["version"].as_str()];
        let _ = client.program.set(name.into_iter().flatten().collect::<Vec<_>>().join(" "));
        Ok(client)
    }

    pub fn program(&self) -> Option<&str> {
        self.program.get().map(String::as_str).filter(|s| !s.is_empty())
    }

    pub fn alive(&self) -> bool {
        !self.closed.load(Ordering::Relaxed)
    }

    /// Ends the program.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.start_kill();
        }
    }

    /// Why it is not there any more.
    fn ended(&self) -> String {
        let tail = self.stderr.lock().unwrap().join("\n");
        if tail.trim().is_empty() {
            "the program ended".into()
        } else {
            format!("the program ended: {}", tail.trim())
        }
    }

    async fn send(&self, message: Value) -> Result<()> {
        if !self.alive() {
            return Err(self.ended());
        }
        let mut line = serde_json::to_vec(&message).map_err(|e| e.to_string())?;
        line.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        let written = async {
            stdin.write_all(&line).await?;
            stdin.flush().await
        };
        written.await.map_err(|_| self.ended())
    }

    /// Sends a request and waits for its answer.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let (id, rx) = self.begin(method, params).await?;
        let answer = rx.await;
        self.pending.lock().unwrap().remove(&id);
        answer.unwrap_or_else(|_| Err(self.ended()))
    }

    /// Sends a request; its answer comes on the receiver.
    async fn begin(&self, method: &str, params: Value) -> Result<(u64, oneshot::Receiver<Result<Value>>)> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        if let Err(e) = self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await {
            self.pending.lock().unwrap().remove(&id);
            return Err(e);
        }
        Ok((id, rx))
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params })).await
    }

    pub async fn respond(&self, id: Value, result: Value) -> Result<()> {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result })).await
    }

    /// A new session working in `folder`.
    pub async fn new_session(&self, folder: &str) -> Result<String> {
        let answer = self.request("session/new", json!({ "cwd": folder, "mcpServers": [] })).await?;
        answer["sessionId"].as_str().map(str::to_string).ok_or_else(|| "session/new: no sessionId".into())
    }

    /// Starts a prompt turn: the session's events and then the answer arrive on the
    /// returned receivers. The events stop when `finish` is called.
    pub async fn prompt(
        &self,
        session: &str,
        text: &str,
    ) -> Result<(mpsc::UnboundedReceiver<Event>, oneshot::Receiver<Result<Value>>)> {
        let (tx, events) = mpsc::unbounded_channel();
        self.sessions.lock().unwrap().insert(session.to_string(), tx);
        let params = json!({ "sessionId": session, "prompt": [{ "type": "text", "text": text }] });
        match self.begin("session/prompt", params).await {
            Ok((_, done)) => Ok((events, done)),
            Err(e) => {
                self.finish(session);
                Err(e)
            }
        }
    }

    pub fn finish(&self, session: &str) {
        self.sessions.lock().unwrap().remove(session);
    }

    fn deliver(&self, message: Value) -> Option<Value> {
        let method = message["method"].as_str().map(str::to_string);
        let id = message.get("id").cloned().filter(|v| !v.is_null());
        match (method, id) {
            (None, Some(id)) => {
                let Some(id) = id.as_u64() else { return None };
                let answer = match message.get("error") {
                    Some(e) => Err(rpc_error(e)),
                    None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                };
                if let Some(tx) = self.pending.lock().unwrap().remove(&id) {
                    let _ = tx.send(answer);
                }
                None
            }
            (Some(method), id) => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let session = params["sessionId"].as_str().unwrap_or_default().to_string();
                let to = self.sessions.lock().unwrap().get(&session).cloned();
                match (method.as_str(), id) {
                    ("session/update", None) => {
                        if let Some(to) = to {
                            let _ = to.send(Event::Update(params));
                        }
                        None
                    }
                    ("session/request_permission", Some(id)) => match to {
                        Some(to) => {
                            let _ = to.send(Event::Permission { id, params });
                            None
                        }
                        // Nobody is working on that session.
                        None => Some(json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": { "outcome": "cancelled" } } })),
                    },
                    (_, Some(id)) => Some(json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": { "code": -32601, "message": format!("{method} is not offered by this client") },
                    })),
                    (_, None) => None,
                }
            }
            (None, None) => None,
        }
    }
}

fn rpc_error(e: &Value) -> String {
    let message = e["message"].as_str().unwrap_or("error");
    if e["code"].as_i64() == Some(AUTH_REQUIRED) {
        return format!("{message}: the agent wants you to sign in; run it once in a terminal and sign in there");
    }
    match e.get("data").filter(|d| !d.is_null()) {
        Some(Value::String(d)) => format!("{message}: {d}"),
        Some(d) => format!("{message}: {d}"),
        None => message.to_string(),
    }
}

async fn read(client: std::sync::Weak<Client>, stdout: ChildStdout) {
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Some(client) = client.upgrade() else { return };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            // Not ours: some programs print a banner to stdout.
            tracing::debug!(line = %line.chars().take(200).collect::<String>(), "not JSON-RPC");
            continue;
        };
        if let Some(reply) = client.deliver(message) {
            let _ = client.send(reply).await;
        }
    }
    if let Some(client) = client.upgrade() {
        // Let the stderr reader catch the last words.
        tokio::time::sleep(Duration::from_millis(50)).await;
        client.closed.store(true, Ordering::Relaxed);
        let error = client.ended();
        for (_, tx) in client.pending.lock().unwrap().drain() {
            let _ = tx.send(Err(error.clone()));
        }
        client.sessions.lock().unwrap().clear();
    }
}
