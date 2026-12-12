//! The plugin between a line, a model and a speech program that are all played by the
//! test: a stand-in line plugin that owns the `call.*` names and the audio stream, the
//! test kit's scripted model, and a TCP client speaking the program's side of the wire.
//! Nothing is started, nothing leaves the machine.

use axon_call_pipecat::Voice;
use axon_contracts::call::{self, Call, Direction, LineState, Speaker, State};
use axon_contracts::{memory, models};
use axon_kernel::capability::FnCapability;
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{async_trait, json, Ctx, End, Kernel, Layer, Manifest, MemorySecrets, Plugin, SecretStore, Value};
use axon_testkit::{FakeModel, Reply, Stub};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const TOKEN: &str = "t0ken";

// ── The line ────────────────────────────────────────────────────────────────────────

#[derive(Clone, Default)]
struct Line {
    ctx: Arc<Mutex<Option<Ctx>>>,
    on: Arc<Mutex<bool>>,
    voices: Arc<Mutex<Vec<call::Voice>>>,
    notes: Arc<Mutex<Vec<call::Line>>>,
    hangups: Arc<Mutex<Vec<String>>>,
}

impl Line {
    fn state(&self) -> LineState {
        let state = if *self.on.lock().unwrap() { "online" } else { "off" };
        LineState { line: "sip".into(), state: state.into(), ..Default::default() }
    }

    fn ctx(&self) -> Ctx {
        self.ctx.lock().unwrap().clone().unwrap()
    }

    /// The account was entered: the line is there now.
    fn turn_on(&self) {
        *self.on.lock().unwrap() = true;
        self.ctx().emit(call::TOPIC_LINE, serde_json::to_value(self.state()).unwrap()).unwrap();
    }

    /// A call is connected: its sound is on offer.
    fn connect(&self, call: &Call) -> End {
        let end = self.ctx().open_stream(call::STREAM_AUDIO, &call.id, 10).unwrap();
        self.ctx().emit(call::TOPIC_STARTED, serde_json::to_value(call).unwrap()).unwrap();
        end
    }

    /// The user took the call over.
    fn take(&self, call: &Call) {
        let taken = Call { taken: true, listening: true, ..call.clone() };
        self.ctx().emit(call::TOPIC_STATE, serde_json::to_value(taken).unwrap()).unwrap();
    }

    fn voice(&self) -> Option<call::Voice> {
        self.voices.lock().unwrap().last().cloned()
    }

    /// Waits until the voice says (or has said) it is ready, or not ready because of
    /// `reason`. By time, not tries: a busy CI machine is slow to start things.
    async fn told(&self, ready: bool, reason: &str) -> call::Voice {
        let until = std::time::Instant::now() + Duration::from_secs(30);
        while std::time::Instant::now() < until {
            let said = self.voices.lock().unwrap().iter().rev().find(|v| v.ready == ready && v.error.as_deref().unwrap_or("").contains(reason)).cloned();
            if let Some(v) = said {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the voice never said ready={ready} ({reason}); it said {:?}", self.voices.lock().unwrap());
    }
}

#[async_trait]
impl Plugin for Line {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "sip".into(),
            version: "0".into(),
            provides: [call::VOICE, call::NOTE, call::HANGUP, call::LINES].map(String::from).to_vec(),
            emits: [call::TOPIC_STARTED, call::TOPIC_LINE, call::TOPIC_STATE].map(String::from).to_vec(),
            streams: vec![call::STREAM_AUDIO.into()],
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> axon_kernel::Result<()> {
        let me = self.clone();
        ctx.provide(FnCapability::new(call::VOICE, "", move |v: call::Voice, _cx| {
            me.voices.lock().unwrap().push(v);
            async { Ok(json!({})) }
        }))?;
        let me = self.clone();
        ctx.provide(FnCapability::new(call::NOTE, "", move |line: call::Line, _cx| {
            me.notes.lock().unwrap().push(line);
            async { Ok(json!({})) }
        }))?;
        let me = self.clone();
        ctx.provide(FnCapability::new(call::HANGUP, "", move |r: call::Ref, _cx| {
            me.hangups.lock().unwrap().push(r.call);
            async { Ok(json!({})) }
        }))?;
        let me = self.clone();
        ctx.provide(FnCapability::new(call::LINES, "", move |_: Value, _cx| {
            let lines = serde_json::to_value(vec![me.state()]);
            async { Ok(lines?) }
        }))?;
        *self.ctx.lock().unwrap() = Some(ctx);
        Ok(())
    }
}

// ── The speech program ──────────────────────────────────────────────────────────────

struct Program {
    stream: TcpStream,
    /// Sound received while waiting for a message.
    sound: Vec<u8>,
}

enum Got {
    Sound(Vec<u8>),
    Message(Value),
}

impl Program {
    /// Connects once the plugin listens. By time, not by tries: on Windows a refused
    /// connection takes seconds.
    async fn connect(port: u16, line: &Line) -> Program {
        let until = std::time::Instant::now() + Duration::from_secs(30);
        while std::time::Instant::now() < until {
            if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
                return Program { stream, sound: Vec::new() };
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the plugin never listened on {port}; it said {:?}", line.voices.lock().unwrap());
    }

    async fn write(&mut self, kind: u8, body: &[u8]) {
        let mut message = vec![kind];
        message.extend_from_slice(&(body.len() as u32).to_be_bytes());
        message.extend_from_slice(body);
        self.stream.write_all(&message).await.unwrap();
    }

    async fn say(&mut self, message: Value) {
        self.write(2, message.to_string().as_bytes()).await;
    }

    async fn play(&mut self, pcm: &[u8]) {
        self.write(1, pcm).await;
    }

    async fn read(&mut self) -> Option<Got> {
        let mut head = [0u8; 5];
        self.stream.read_exact(&mut head).await.ok()?;
        let mut body = vec![0; u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize];
        self.stream.read_exact(&mut body).await.ok()?;
        Some(if head[0] == 1 { Got::Sound(body) } else { Got::Message(serde_json::from_slice(&body).unwrap()) })
    }

    /// The next message; sound on the way is kept.
    async fn next(&mut self) -> Value {
        let wait = async {
            loop {
                match self.read().await.expect("the plugin closed the connection") {
                    Got::Sound(pcm) => self.sound.extend(pcm),
                    Got::Message(message) => return message,
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(5), wait).await.expect("a message from the plugin")
    }

    /// The whole answer to question `id`: its text, and whether it ended the call.
    async fn answer(&mut self, id: u64) -> (String, Value) {
        let mut text = String::new();
        loop {
            let message = self.next().await;
            assert_eq!(message["id"], id, "{message}");
            if message["type"] == "text" {
                text.push_str(message["text"].as_str().unwrap());
            } else {
                return (text, message);
            }
        }
    }
}

// ── The world ───────────────────────────────────────────────────────────────────────

struct World {
    k: Kernel,
    line: Line,
    model: FakeModel,
    port: u16,
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

async fn world(keys: bool, line_on: bool, config: &str, locale: &str, says: &'static [&'static str]) -> World {
    let line = Line::default();
    *line.on.lock().unwrap() = line_on;
    let model = FakeModel::new(move |_, n| match says.get(n).copied().unwrap_or("Hello.") {
        "!" => Err(axon_kernel::Error::Plugin("429 too many requests".into())),
        text => Ok(Reply::text(text)),
    });
    let memory = Stub::new("memory").on(memory::STATE, |_, _| {
        Ok(json!({ "profile": [{ "id": 1, "text": "Allergic to shrimp", "ts": 0, "by": "user" }], "notes": [],
                   "profile_limit": 100, "notes_limit": 100 }))
    });
    let secrets = Arc::new(MemorySecrets::default());
    if keys {
        secrets.set("voice/listen_key", "key-to-listen").unwrap();
        secrets.set("voice/speak_key", "key-to-speak").unwrap();
    }
    let port = free_port();
    // Unless the test starts the real program, the test is the program.
    let config = match config.contains("start = true") {
        true => config.to_string(),
        false => format!("start = false\nport = {port}\ntoken = \"{TOKEN}\"\n{config}"),
    };
    let (l, m) = (line.clone(), model.clone());
    let k = Kernel::builder()
        .i18n(Arc::new(axon_kernel::I18n::new(locale)))
        .secrets(secrets)
        .plugin(move || l.clone())
        .plugin(move || m.clone())
        .plugin(move || memory.clone())
        .plugin(Voice::default)
        .build()
        .unwrap();
    let text = format!(
        r#"
[[entry]]
id = "voice"
name = "call-pipecat"
[entry.config]
on_behalf_of = "Mio Tanaka"
voice = "voice-7"
{config}

[[entry]]
id = "sip"
name = "sip"

[[entry]]
id = "models"
name = "models"

[[entry]]
id = "memory"
name = "memory"
"#
    );
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    for r in &reports {
        assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
    }
    World { k, line, model, port }
}

impl World {
    /// The program, let in and ready.
    async fn program(&self) -> Program {
        let mut program = Program::connect(self.port, &self.line).await;
        program.say(json!({ "type": "hello", "token": TOKEN, "version": 1 })).await;
        program.say(json!({ "type": "ready" })).await;
        self.line.told(true, "").await;
        program
    }
}

fn a_call(id: &str, direction: Direction, language: &str) -> Call {
    Call {
        id: id.into(),
        line: "sip".into(),
        direction,
        peer: "0312345678".into(),
        state: State::Talking,
        goal: if direction == Direction::Out { "Book a table for two at 19:00 on Friday.".into() } else { String::new() },
        language: language.into(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_keys_or_without_a_line_nothing_is_started() {
    let w = world(false, true, "", "en", &[]).await;
    let told = w.line.told(false, "Soniox").await;
    assert!(told.error.unwrap().contains("Fish Audio"));
    assert!(TcpStream::connect(("127.0.0.1", w.port)).await.is_err(), "nothing listens");
    w.k.stop().await;

    // Keys, but no phone line: it waits for one.
    let w = world(true, false, "", "zh-CN", &[]).await;
    w.line.told(false, "未设置电话线路").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(TcpStream::connect(("127.0.0.1", w.port)).await.is_err(), "nothing listens");
    w.line.turn_on();
    w.line.told(false, "通话语音启动中").await;
    w.program().await;
    w.k.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_we_placed_is_spoken_through_the_program_and_the_model_gateway() {
    let w = world(true, true, "", "en", &["ありがとうございます。失礼いたします。[end]", "!"]).await;
    w.line.told(false, "Call voice starting").await;

    // Something else on this machine finds the port: it is not let in.
    let mut stranger = Program::connect(w.port, &w.line).await;
    stranger.say(json!({ "type": "hello", "token": "guess", "version": 1 })).await;
    assert!(stranger.read().await.is_none(), "the stranger is hung up on");
    assert!(!w.line.voice().unwrap().ready);
    let mut program = w.program().await;

    // The line connects a call: the program is told all it needs to speak it.
    let call = a_call("c1", Direction::Out, "ja");
    let mut end = w.line.connect(&call);
    let start = program.next().await;
    assert_eq!((start["type"].as_str(), start["call"].as_str()), (Some("start"), Some("c1")));
    assert_eq!(start["speaks_first"], false);
    assert_eq!(start["stt"], json!({ "key": "key-to-listen", "languages": ["ja", "en"] }));
    assert_eq!(start["tts"], json!({ "key": "key-to-speak", "voice": "voice-7", "model": "s2.1-pro", "latency": "balanced" }));
    assert_eq!(start["connected"], "（電話がつながりました。）");
    let system = start["system"].as_str().unwrap();
    for part in [
        "Mio Tanakaの代わりに電話をかけています",
        "0312345678",
        "Book a table for two at 19:00 on Friday.",
        "AI アシスタントだと名乗ってください",
        "日本語で",
        "Allergic to shrimp",
        "[end]",
    ] {
        assert!(system.contains(part), "the model is told {part:?}:\n{system}");
    }

    // Sound, both ways. The program's comes in pieces of any size; the line gets frames.
    let heard: Vec<u8> = (0..call::FRAME_BYTES).map(|i| i as u8).collect();
    end.tx.send(heard.clone()).await.unwrap();
    while program.sound.len() < call::FRAME_BYTES {
        match program.read().await.unwrap() {
            Got::Sound(pcm) => program.sound.extend(pcm),
            Got::Message(m) => panic!("{m}"),
        }
    }
    assert_eq!(program.sound, heard);
    let spoken: Vec<u8> = (0..call::FRAME_BYTES * 2).map(|i| (i % 251) as u8).collect();
    program.play(&spoken[..500]).await;
    program.play(&spoken[500..]).await;
    let mut at_line = end.rx.recv().await.unwrap();
    assert_eq!(at_line.len(), call::FRAME_BYTES);
    at_line.extend(end.rx.recv().await.unwrap());
    assert_eq!(at_line, spoken);

    // A turn: the model is asked through the gateway, as the `call` role.
    program
        .say(json!({ "type": "ask", "id": 1, "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": "はい、さくらダイニングです。" },
            { "role": "assistant", "content": "予約をお願いします。" },
            { "role": "user", "content": "かしこまりました。" },
        ]}))
        .await;
    let (text, done) = program.answer(1).await;
    assert_eq!(text, "ありがとうございます。失礼いたします。", "the mark is not spoken");
    assert_eq!(done, json!({ "type": "done", "id": 1, "hangup": true }));
    let asked = &w.model.calls()[0];
    assert_eq!((asked.role.as_str(), asked.purpose.as_str(), asked.stream), ("call", "call", true));
    assert_eq!(asked.max_tokens, Some(300));
    assert!(asked.tools.is_empty());
    let roles: Vec<_> = asked.messages.iter().map(|m| m.role).collect();
    assert_eq!(roles, [models::Role::System, models::Role::User, models::Role::Assistant, models::Role::User]);

    // A model that fails is reported, for the program to ask again.
    program.say(json!({ "type": "ask", "id": 2, "messages": [{ "role": "user", "content": "もしもし" }] })).await;
    let (text, failed) = program.answer(2).await;
    assert_eq!((text.as_str(), failed["type"].as_str()), ("", Some("failed")));
    assert!(failed["message"].as_str().unwrap().contains("429"), "{failed}");

    // What was said goes on the call's record; the goodbye ends the call.
    program.say(json!({ "type": "said", "who": "peer", "text": "かしこまりました。" })).await;
    program.say(json!({ "type": "said", "who": "assistant", "text": "ありがとうございます。失礼いたします。" })).await;
    program.say(json!({ "type": "hangup" })).await;
    for _ in 0..200 {
        if !w.line.hangups.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(*w.line.hangups.lock().unwrap(), ["c1"]);
    let notes = w.line.notes.lock().unwrap().clone();
    assert_eq!(notes.len(), 2);
    assert_eq!((notes[0].call.as_str(), notes[0].who, notes[0].text.as_str()), ("c1", Speaker::Peer, "かしこまりました。"));
    assert_eq!(notes[1].who, Speaker::Assistant);

    // The line lets go of the sound: the program is told the call is over.
    drop(end);
    assert_eq!(program.next().await, json!({ "type": "stop" }));

    // The program dies: calls cannot be spoken until it is back.
    drop(program);
    w.line.told(false, "Call voice stopped").await;
    w.k.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_we_answered_is_ours_to_open_and_the_settings_shape_what_the_model_is_told() {
    let config = "announce = false\nshare_profile = false\ninstructions = \"Never give out the home address.\"\nquiet_times = 1";
    let w = world(true, true, config, "zh-CN", &["好的，我会转达。再见。", "[end]"]).await;
    let mut program = w.program().await;
    let mut call = a_call("c2", Direction::In, "zh-CN");
    call.peer_name = Some("Alice".into());
    let _end = w.line.connect(&call);
    let start = program.next().await;
    assert_eq!((start["speaks_first"].as_bool(), start["quiet_times"].as_u64()), (Some(true), Some(1)));
    assert_eq!(start["stt"]["languages"], json!(["zh-CN", "en"]));
    let system = start["system"].as_str().unwrap();
    for part in ["替Mio Tanaka接听电话", "Alice (0312345678)", "记下留言", "被问到时绝不否认", "Never give out the home address."] {
        assert!(system.contains(part), "the model is told {part:?}:\n{system}");
    }
    assert!(!system.contains("Allergic to shrimp"), "the profile stays out");
    assert!(!system.contains("开头先说明"), "no announcement was asked for");

    // An answer without the mark goes on; one that is only the mark ends the call unspoken.
    program.say(json!({ "type": "ask", "id": 1, "messages": [{ "role": "user", "content": "（电话已接通。）" }] })).await;
    assert_eq!(program.answer(1).await, ("好的，我会转达。再见。".into(), json!({ "type": "done", "id": 1, "hangup": false })));
    program.say(json!({ "type": "ask", "id": 2, "messages": [{ "role": "user", "content": "再见" }] })).await;
    assert_eq!(program.answer(2).await, (String::new(), json!({ "type": "done", "id": 2, "hangup": true })));

    // A call in a language the prompt is not written in is still told which to speak.
    let mut third = a_call("c3", Direction::Out, "fr");
    third.goal = "Demander les horaires.".into();
    let mut other = w.line.connect(&third);
    assert_eq!(program.next().await, json!({ "type": "stop" }), "the earlier call is over for the program");
    let start = program.next().await;
    assert!(start["system"].as_str().unwrap().contains("the language with the code \"fr\""), "{start}");
    assert_eq!(start["stt"]["languages"], json!(["fr", "zh-CN", "en"]));

    // The user takes the call over: the voice lets go of it and does not hang up.
    w.line.take(&a_call("c2", Direction::In, "zh-CN"));
    w.line.take(&third);
    assert_eq!(program.next().await, json!({ "type": "stop" }));
    let let_go = tokio::time::timeout(Duration::from_secs(5), async { while other.rx.recv().await.is_some() {} }).await;
    assert!(let_go.is_ok(), "the voice let go of the call's sound");
    assert!(w.line.hangups.lock().unwrap().is_empty());
    w.k.stop().await;
}

/// The real speech program, started by the plugin: unpacked, run, let in by its token,
/// and ready. Needs a Python that has the program's packages, named by AXON_VOICE_PYTHON
/// (CI makes one with `uv sync`); without it the test does nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_real_program_starts_and_gets_ready() {
    let Ok(python) = std::env::var("AXON_VOICE_PYTHON") else {
        eprintln!("AXON_VOICE_PYTHON is not set: the real speech program is not started");
        return;
    };
    let dir = std::env::temp_dir().join(format!("axon-voice-real-{}", std::process::id()));
    let config = format!(
        // Nothing listens at these addresses: the keys in this test go nowhere.
        "start = true\nlisten_url = \"ws://127.0.0.1:9\"\nspeak_url = \"ws://127.0.0.1:9\"\ndir = {:?}\ncommand = [{python:?}, \"-m\", \"axon_voice\", \"--port\", \"{{port}}\"]",
        dir.to_string_lossy()
    );
    let w = world(true, true, &config, "en", &[]).await;
    // Loading Pipecat and the voice detector takes a while on a cold machine.
    for _ in 0..1200 {
        if w.line.voice().is_some_and(|v| v.ready) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(w.line.voice().unwrap().ready, "last: {:?}", w.line.voice());
    assert!(dir.join("axon_voice/call.py").exists(), "the program was unpacked");

    // A call reaches it and it asks for the model's first words (we answered: ours to open).
    let _end = w.line.connect(&a_call("c9", Direction::In, "en"));
    for _ in 0..300 {
        if !w.model.calls().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let asked = w.model.calls();
    assert_eq!(asked.len(), 1, "the program asked for the opening words");
    assert_eq!(asked[0].messages.last().unwrap().content, "(The call is connected.)");
    w.k.stop().await;
    let _ = std::fs::remove_dir_all(dir);
}
