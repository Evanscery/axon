//! The plugin with everything outside it played by the test: a scripted engine in place
//! of llama.cpp, a file server on loopback in place of the model host, and a stand-in
//! gateway that calls with a correlation id. No model, no network.

use axon_contracts::local::{self, Chat, Choose, Chosen, FileState, Model, Reply};
use axon_contracts::models::{Message, Stop};
use axon_contracts::Usage;
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{async_trait, json, Ctx, Kernel, Layer, Manifest, Plugin, Value};
use axon_models_local::engine::{Engine, Load, Loaded};
use axon_models_local::Local;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A model file is whatever was downloaded; this one's content is `BODY`.
const BODY: &[u8] = b"GGUF-not-really-0123456789-abcdefghijklmnopqrstuvwxyz-0123456789-the-end";
const BODY_SHA256: &str = "set-in-world";

/// Says what it was loaded from, in words, and counts.
#[derive(Default)]
struct Script {
    loads: Mutex<Vec<String>>,
    /// Makes an answer wait until the test lets it go.
    hold: AtomicBool,
    stopped: AtomicBool,
}

struct ScriptedModel(Arc<Script>, String);

struct Scripted(Arc<Script>);

impl Engine for Scripted {
    fn load(&self, file: &Path, load: &Load) -> Result<Arc<dyn Loaded>, String> {
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        if std::fs::read(file).map_err(|e| e.to_string())?.starts_with(b"broken") {
            return Err("not a GGUF file".into());
        }
        self.0.loads.lock().unwrap().push(format!("{name} window={} threads={}", load.window, load.threads));
        Ok(Arc::new(ScriptedModel(self.0.clone(), name)))
    }
}

impl Loaded for ScriptedModel {
    fn chat(&self, req: &Chat, limit: u32, said: &mut dyn FnMut(&str), stop: &AtomicBool) -> Result<Reply, String> {
        while self.0.hold.load(Ordering::Relaxed) {
            if stop.load(Ordering::Relaxed) {
                self.0.stopped.store(true, Ordering::Relaxed);
                return Err("stopped".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let last = req.messages.last().map(|m| m.content.clone()).unwrap_or_default();
        if last == "fail" {
            return Err("out of memory".into());
        }
        let words = [format!("{} heard: ", self.1), last, format!(" (limit {limit})")];
        for w in &words {
            said(w);
        }
        Ok(Reply {
            message: Message::assistant(words.concat()),
            stop: Stop::End,
            usage: Usage { input: 7, output: 3, cached: 0 },
        })
    }

    fn choose(&self, req: &Choose) -> Result<Chosen, String> {
        let share = 1.0 / req.options.len() as f64;
        Ok(Chosen {
            probabilities: req.options.iter().map(|o| (o.clone(), share)).collect(),
            usage: Usage { input: 5, output: 0, cached: 0 },
        })
    }
}

/// Stands where the model gateway is: the one plugin that asks `local.chat`.
#[derive(Clone, Default)]
struct Gateway(Arc<Mutex<Option<Ctx>>>);

#[async_trait]
impl Plugin for Gateway {
    fn manifest(&self) -> Manifest {
        Manifest { name: "models".into(), version: "0".into(), ..Default::default() }
    }
    async fn start(&self, ctx: Ctx) -> axon_kernel::Result<()> {
        *self.0.lock().unwrap() = Some(ctx);
        Ok(())
    }
}

/// How the file server behaves, per request in order; the last entry repeats.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Serve {
    Whole,
    /// Sends this many bytes of what was asked for, then drops the connection.
    Cut(usize),
    Status(u16),
}

struct Host {
    port: u16,
    /// The `Range` header of every request, `-` when there was none.
    ranges: Arc<Mutex<Vec<String>>>,
}

async fn host(plan: Vec<Serve>) -> Host {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let ranges = Arc::new(Mutex::new(Vec::new()));
    let seen = ranges.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                if socket.read(&mut byte).await.unwrap_or(0) == 0 {
                    break;
                }
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).to_string();
            let range = head
                .lines()
                .find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(|r| r.trim().to_string()));
            let n = {
                let mut seen = seen.lock().unwrap();
                seen.push(range.clone().unwrap_or_else(|| "-".into()));
                seen.len() - 1
            };
            let serve = *plan.get(n).or(plan.last()).unwrap();
            let from: usize = range.as_deref().and_then(|r| r.trim_end_matches('-').parse().ok()).unwrap_or(0);
            let rest = &BODY[from.min(BODY.len())..];
            let head = match (serve, range.is_some()) {
                (Serve::Status(code), _) => format!("HTTP/1.1 {code} No\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"),
                (_, true) => format!(
                    "HTTP/1.1 206 Partial Content\r\ncontent-length: {}\r\ncontent-range: bytes {from}-{}/{}\r\nconnection: close\r\n\r\n",
                    rest.len(),
                    BODY.len() - 1,
                    BODY.len()
                ),
                (_, false) => format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", rest.len()),
            };
            let _ = socket.write_all(head.as_bytes()).await;
            match serve {
                Serve::Whole => {
                    let _ = socket.write_all(rest).await;
                }
                Serve::Cut(n) => {
                    let _ = socket.write_all(&rest[..n.min(rest.len())]).await;
                }
                Serve::Status(_) => {}
            }
            let _ = socket.shutdown().await;
        }
    });
    Host { port, ranges }
}

struct World {
    k: Kernel,
    dir: PathBuf,
    script: Arc<Script>,
    gateway: Gateway,
    host: Host,
    models: axon_kernel::Subscription,
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

async fn world(plan: Vec<Serve>, sum: &str) -> World {
    let dir = std::env::temp_dir().join(format!("axon-local-{}", axon_kernel::envelope::new_id()));
    let host = host(plan).await;
    let script = Arc::new(Script::default());
    let gateway = Gateway::default();
    let (s, g) = (script.clone(), gateway.clone());
    let k = Kernel::builder()
        .i18n(Arc::new(axon_kernel::I18n::new("en")))
        .plugin(move || g.clone())
        .plugin(move || Local::with_engine(Arc::new(Scripted(s.clone()))))
        .build()
        .unwrap();
    let sum = if sum == BODY_SHA256 { sha256(BODY) } else { sum.to_string() };
    let text = format!(
        r#"
[[entry]]
id = "models"
name = "models"

[[entry]]
id = "local"
name = "models-local"
[entry.config]
dir = {dir:?}
window = 4096
threads = 3

[[entry.config.catalog]]
id = "small"
name = "Small 1B"
url = "http://127.0.0.1:{port}/small.gguf"
sha256 = "{sum}"
size = {size}
memory_mb = 900
tools = true

[[entry.config.catalog]]
id = "big"
name = "Big 4B"
url = "http://127.0.0.1:{port}/big.gguf"
size = {size}
window = 2048
"#,
        dir = dir.to_string_lossy(),
        port = host.port,
        size = BODY.len(),
    );
    let models = k.subscribe(local::TOPIC_MODEL);
    let report = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    assert!(format!("{report:?}").contains("Started"), "{report:?}");
    World { k, dir, script, gateway, host, models }
}

impl World {
    async fn ask(&self, capability: &str, args: Value) -> axon_kernel::Result<Value> {
        self.k.invoke(capability, args, "ui").await
    }

    async fn list(&self) -> Vec<Model> {
        serde_json::from_value(self.ask(local::MODELS, json!({})).await.unwrap()).unwrap()
    }

    /// Waits until model `id` is reported in `state`; returns every state seen on the way.
    async fn until(&mut self, id: &str, state: FileState) -> Vec<Model> {
        let mut seen = Vec::new();
        let wait = async {
            loop {
                let event = self.models.recv().await.expect("the bus is open");
                let m: Model = serde_json::from_value(event.payload.clone()).unwrap();
                if m.id != id {
                    continue;
                }
                seen.push(m.clone());
                if m.state == state {
                    return;
                }
            }
        };
        if tokio::time::timeout(Duration::from_secs(10), wait).await.is_err() {
            panic!("{id} never became {state:?}; seen: {:?}", seen.iter().map(|m| (m.state, m.have)).collect::<Vec<_>>());
        }
        seen
    }

    fn chat(&self, model: &str, text: &str) -> Value {
        json!(Chat { model: model.into(), messages: vec![Message::user(text)], stream: true, ..Default::default() })
    }
}

#[tokio::test]
async fn a_model_on_offer_is_downloaded_checked_and_only_then_called_ready() {
    let mut w = world(vec![Serve::Whole], BODY_SHA256).await;
    let offered = w.list().await;
    assert_eq!(offered.iter().map(|m| (m.id.as_str(), m.state)).collect::<Vec<_>>(), [("small", FileState::Absent), ("big", FileState::Absent)]);
    let small = &offered[0];
    assert_eq!((small.name.as_str(), small.size, small.memory_mb, small.window, small.tools, small.runnable), ("Small 1B", BODY.len() as u64, 900, 4096, true, true));
    // A model's own limit caps the window it is run with.
    assert_eq!(offered[1].window, 2048);

    let started: Model = serde_json::from_value(w.ask(local::FETCH, json!({ "model": "small" })).await.unwrap()).unwrap();
    assert_eq!(started.state, FileState::Fetching);
    let seen = w.until("small", FileState::Ready).await;
    assert_eq!(seen.last().unwrap().have, BODY.len() as u64);
    assert_eq!(std::fs::read(w.dir.join("small.gguf")).unwrap(), BODY);
    assert!(!w.dir.join("small.gguf.part").exists());
    // Asking again downloads nothing.
    let again: Model = serde_json::from_value(w.ask(local::FETCH, json!({ "model": "small" })).await.unwrap()).unwrap();
    assert_eq!(again.state, FileState::Ready);
    assert_eq!(w.host.ranges.lock().unwrap().len(), 1);

    // Unknown names are refused in words, not looked for on disk.
    let unknown = w.ask(local::FETCH, json!({ "model": "../etc/passwd" })).await.unwrap_err().to_string();
    assert!(unknown.contains("There is no model"), "{unknown}");
    w.k.stop().await;
}

#[tokio::test]
async fn a_download_that_stops_is_continued_and_a_wrong_file_is_thrown_away() {
    let mut w = world(vec![Serve::Cut(20), Serve::Whole], BODY_SHA256).await;
    w.ask(local::FETCH, json!({ "model": "small" })).await.unwrap();
    let seen = w.until("small", FileState::Failed).await;
    let failed = seen.last().unwrap();
    assert_eq!(failed.have, 20);
    assert!(failed.error.as_deref().unwrap().contains("Start it again"), "{:?}", failed.error);
    assert_eq!(w.list().await[0].state, FileState::Failed);

    // The second try asks only for what is missing.
    w.ask(local::FETCH, json!({ "model": "small" })).await.unwrap();
    w.until("small", FileState::Ready).await;
    assert_eq!(*w.host.ranges.lock().unwrap(), ["-", "20-"]);
    assert_eq!(std::fs::read(w.dir.join("small.gguf")).unwrap(), BODY);
    w.k.stop().await;

    // A file that is not the announced one never gets the final name.
    let mut w = world(vec![Serve::Whole], &"0".repeat(64)).await;
    w.ask(local::FETCH, json!({ "model": "small" })).await.unwrap();
    let seen = w.until("small", FileState::Failed).await;
    assert!(seen.last().unwrap().error.as_deref().unwrap().contains("not the one that was announced"));
    assert!(!w.dir.join("small.gguf").exists() && !w.dir.join("small.gguf.part").exists());
    w.k.stop().await;

    // The server's refusal is reported with its status.
    let mut w = world(vec![Serve::Status(404)], BODY_SHA256).await;
    w.ask(local::FETCH, json!({ "model": "small" })).await.unwrap();
    let seen = w.until("small", FileState::Failed).await;
    assert!(seen.last().unwrap().error.as_deref().unwrap().contains("404"));
    w.k.stop().await;
}

#[tokio::test]
async fn a_model_answers_once_its_file_is_here_and_its_words_follow_the_call() {
    let mut w = world(vec![Serve::Whole], BODY_SHA256).await;
    let absent = w.ask(local::CHAT, w.chat("small", "hi")).await.unwrap_err().to_string();
    assert!(absent.contains("Small 1B is not on this device yet"), "{absent}");

    w.ask(local::FETCH, json!({ "model": "small" })).await.unwrap();
    w.until("small", FileState::Ready).await;
    // The user's own file, put in the folder by hand.
    std::fs::write(w.dir.join("mine.gguf"), b"my own model").unwrap();
    assert_eq!(w.list().await.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["small", "big", "mine"]);

    let mut deltas = w.k.subscribe(local::TOPIC_DELTA);
    let gateway = w.gateway.0.lock().unwrap().clone().unwrap();
    let reply: Reply = serde_json::from_value(gateway.invoke_following(local::CHAT, "turn-1", w.chat("small", "hello")).await.unwrap()).unwrap();
    assert_eq!(reply.message.content, "small heard: hello (limit 1024)");
    assert_eq!((reply.stop, reply.usage.input, reply.usage.output), (Stop::End, 7, 3));
    let mut said = String::new();
    while said != reply.message.content {
        let event = tokio::time::timeout(Duration::from_secs(5), deltas.recv()).await.unwrap().unwrap();
        assert_eq!(event.corr.as_deref(), Some("turn-1"));
        said += event.payload["text"].as_str().unwrap();
    }

    // The same model stays in memory; another one takes its place; its limit is the caller's.
    w.ask(local::CHAT, w.chat("small", "again")).await.unwrap();
    while tokio::time::timeout(Duration::from_millis(100), deltas.recv()).await.is_ok() {}
    let mut other = w.chat("mine", "you too");
    other["max_tokens"] = json!(64);
    other["stream"] = json!(false);
    let reply: Reply = serde_json::from_value(w.ask(local::CHAT, other).await.unwrap()).unwrap();
    assert_eq!(reply.message.content, "mine heard: you too (limit 64)");
    assert!(tokio::time::timeout(Duration::from_millis(200), deltas.recv()).await.is_err(), "nothing is streamed unless asked");
    w.ask(local::CHAT, w.chat("small", "back")).await.unwrap();
    assert_eq!(*w.script.loads.lock().unwrap(), ["small window=4096 threads=3", "mine window=4096 threads=3", "small window=4096 threads=3"]);

    // The engine's failure reaches the caller in words.
    let failed = w.ask(local::CHAT, w.chat("small", "fail")).await.unwrap_err().to_string();
    assert!(failed.contains("out of memory"), "{failed}");
    std::fs::write(w.dir.join("bad.gguf"), b"broken file").unwrap();
    let unloadable = w.ask(local::CHAT, w.chat("bad", "hi")).await.unwrap_err().to_string();
    assert!(unloadable.contains("could not be started: not a GGUF file"), "{unloadable}");

    // Removing a model deletes its file, and it is asked for again like any other.
    w.ask(local::REMOVE, json!({ "model": "small" })).await.unwrap();
    assert!(!w.dir.join("small.gguf").exists());
    assert_eq!(w.list().await[0].state, FileState::Absent);
    assert!(w.ask(local::CHAT, w.chat("small", "hi")).await.is_err());
    w.k.stop().await;
}

#[tokio::test]
async fn an_answer_nobody_waits_for_is_stopped_and_options_are_weighed() {
    let w = world(vec![Serve::Whole], BODY_SHA256).await;
    std::fs::create_dir_all(&w.dir).unwrap();
    std::fs::write(w.dir.join("mine.gguf"), b"my own model").unwrap();

    w.script.hold.store(true, Ordering::Relaxed);
    let asked = tokio::time::timeout(Duration::from_millis(300), w.ask(local::CHAT, w.chat("mine", "hello"))).await;
    assert!(asked.is_err(), "the answer is held");
    for _ in 0..200 {
        if w.script.stopped.load(Ordering::Relaxed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(w.script.stopped.load(Ordering::Relaxed), "the engine was told nobody is waiting");
    w.script.hold.store(false, Ordering::Relaxed);

    let chosen: Chosen = serde_json::from_value(
        w.ask(local::CHOOSE, json!(Choose { model: "mine".into(), messages: vec![Message::user("Urgent?")], options: vec!["A".into(), "B".into()] }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(chosen.probabilities.len(), 2);
    assert!((chosen.probabilities.values().sum::<f64>() - 1.0).abs() < 1e-9);
    for bad in [vec!["A"], vec!["A", "A"]] {
        let refused = w.ask(local::CHOOSE, json!({ "model": "mine", "messages": [], "options": bad })).await.unwrap_err().to_string();
        assert!(refused.contains("at least two options"), "{refused}");
    }
    w.k.stop().await;
}
