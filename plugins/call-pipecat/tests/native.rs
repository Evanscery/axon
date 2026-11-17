//! Whole calls through the engine built into the app, with every outside party played by
//! the test: the plugin's end of the pipe, Soniox and Fish (WebSockets on loopback). No
//! key, no network, no model. The same calls as the speech program's own tests
//! (sidecars/call-pipecat/tests/test_call.py): what the plugin relies on is the order of
//! the messages, what the model is asked, what is reported as said, the sound that comes
//! back, and how a call is ended.

use axon_call_pipecat::native;
use axon_call_pipecat::wire::{self, FromVoice, Listen, Said, Speak, Start, ToVoice};
use axon_contracts::call::Speaker;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{DuplexStream, ReadHalf, WriteHalf};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::Message;

const FRAME: usize = 320;

fn loud() -> Vec<u8> {
    9000i16.to_le_bytes().repeat(FRAME / 2)
}

fn silent() -> Vec<u8> {
    vec![0; FRAME]
}

type Headers = Arc<Mutex<HashMap<String, String>>>;

async fn accept(listener: &TcpListener, headers: Headers) -> Option<tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>> {
    let (tcp, _) = listener.accept().await.ok()?;
    tokio_tungstenite::accept_hdr_async(tcp, move |request: &Request, response: Response| {
        let mut seen = headers.lock().unwrap();
        for (name, value) in request.headers() {
            seen.insert(name.as_str().to_string(), value.to_str().unwrap_or("").to_string());
        }
        Ok(response)
    })
    .await
    .ok()
}

/// Hears loud sound followed by quiet as one sentence, the next from `lines`.
#[derive(Clone, Default)]
struct Soniox {
    lines: Arc<Mutex<Vec<String>>>,
    config: Arc<Mutex<Option<Value>>>,
    headers: Headers,
    finalized: Arc<Mutex<u32>>,
}

impl Soniox {
    async fn serve(self, listener: TcpListener) {
        while let Some(mut ws) = accept(&listener, self.headers.clone()).await {
            let me = self.clone();
            tokio::spawn(async move {
                let (mut loud, mut quiet) = (0usize, 0usize);
                while let Some(Ok(message)) = ws.next().await {
                    match message {
                        Message::Text(text) => {
                            let value: Value = serde_json::from_str(&text).unwrap();
                            if value.get("type").and_then(Value::as_str) == Some("finalize") {
                                *me.finalized.lock().unwrap() += 1;
                            } else if me.config.lock().unwrap().is_none() {
                                *me.config.lock().unwrap() = Some(value);
                            }
                        }
                        Message::Binary(pcm) => {
                            let max = pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap_or(0);
                            if max > 1000 {
                                loud += pcm.len();
                                quiet = 0;
                            } else {
                                quiet += pcm.len();
                            }
                            // 0.5 s of voice, 0.25 s of quiet.
                            let line = (loud >= 8000 && quiet >= 4000).then(|| {
                                let mut lines = me.lines.lock().unwrap();
                                (!lines.is_empty()).then(|| lines.remove(0))
                            });
                            if let Some(Some(line)) = line {
                                loud = 0;
                                let tokens = json!({"tokens": [{"text": line, "is_final": true}, {"text": "<end>", "is_final": true}]});
                                let _ = ws.send(Message::text(tokens.to_string())).await;
                            }
                        }
                        _ => {}
                    }
                }
            });
        }
    }
}

#[derive(Deserialize)]
struct FishEvent {
    event: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    request: Option<Value>,
}

/// Answers every text with a third of a second of one constant sample at its rate, and
/// `stop` with `finish`.
#[derive(Clone, Default)]
struct Fish {
    texts: Arc<Mutex<Vec<String>>>,
    request: Arc<Mutex<Option<Value>>>,
    headers: Headers,
}

#[derive(serde::Serialize)]
struct Audio {
    event: &'static str,
    #[serde(with = "serde_bytes")]
    audio: Vec<u8>,
}

impl Fish {
    async fn serve(self, listener: TcpListener) {
        while let Some(mut ws) = accept(&listener, self.headers.clone()).await {
            let me = self.clone();
            tokio::spawn(async move {
                let mut rate = 0usize;
                while let Some(Ok(message)) = ws.next().await {
                    let Message::Binary(bytes) = message else { continue };
                    let event: FishEvent = rmp_serde::from_slice(&bytes).unwrap();
                    match event.event.as_str() {
                        "start" => {
                            let request = event.request.unwrap();
                            rate = request["sample_rate"].as_u64().unwrap() as usize;
                            *me.request.lock().unwrap() = Some(request);
                        }
                        "text" => {
                            me.texts.lock().unwrap().push(event.text.unwrap());
                            let audio = Audio { event: "audio", audio: 6000i16.to_le_bytes().repeat(rate / 3) };
                            let _ = ws.send(Message::binary(rmp_serde::to_vec_named(&audio).unwrap())).await;
                        }
                        "stop" => {
                            let finish = json!({"event": "finish", "reason": "stop"});
                            let _ = ws.send(Message::binary(rmp_serde::to_vec_named(&finish).unwrap())).await;
                            let _ = ws.close(None).await;
                            break;
                        }
                        _ => {}
                    }
                }
            });
        }
    }
}

/// The plugin's end of the pipe.
struct Plugin {
    w: WriteHalf<DuplexStream>,
    got: mpsc::UnboundedReceiver<wire::Frame>,
    pending: Vec<FromVoice>,
    sound: Vec<u8>,
    engine: tokio::task::JoinHandle<String>,
    reading: tokio::task::JoinHandle<()>,
}

fn kind(m: &FromVoice) -> &'static str {
    match m {
        FromVoice::Hello { .. } => "hello",
        FromVoice::Ready => "ready",
        FromVoice::Failed { .. } => "failed",
        FromVoice::Ask { .. } => "ask",
        FromVoice::Cancel { .. } => "cancel",
        FromVoice::Said { .. } => "said",
        FromVoice::Hangup => "hangup",
        FromVoice::Error { .. } => "error",
        FromVoice::Stopped => "stopped",
        FromVoice::Unknown => "unknown",
    }
}

impl Plugin {
    fn start() -> Plugin {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let engine = tokio::spawn(native::run(theirs));
        let (mut r, w): (ReadHalf<DuplexStream>, _) = tokio::io::split(ours);
        let (tx, got) = mpsc::unbounded_channel();
        let reading = tokio::spawn(async move {
            while let Ok(frame) = wire::read(&mut r).await {
                if tx.send(frame).is_err() {
                    break;
                }
            }
        });
        Plugin { w, got, pending: Vec::new(), sound: Vec::new(), engine, reading }
    }

    async fn send(&mut self, message: ToVoice) {
        wire::write_json(&mut self.w, &message).await.unwrap();
    }

    /// The next message of one of `kinds`; sound on the way is kept.
    async fn next(&mut self, kinds: &[&str], within: f32) -> FromVoice {
        let wait = async {
            loop {
                if let Some(i) = self.pending.iter().position(|m| kinds.contains(&kind(m))) {
                    return self.pending.remove(i);
                }
                match self.got.recv().await.expect("the engine left") {
                    wire::Frame::Audio(pcm) => self.sound.extend(pcm),
                    wire::Frame::Json(m) => self.pending.push(m),
                }
            }
        };
        tokio::time::timeout(Duration::from_secs_f32(within), wait)
            .await
            .unwrap_or_else(|_| panic!("no {kinds:?} in {within} s; pending: {:?}", self.pending))
    }

    /// Sound from the phone, at the pace of a real line; what arrives meanwhile is kept.
    async fn speak(&mut self, frame: &[u8], seconds: f32) {
        for _ in 0..(seconds / 0.02) as usize {
            wire::write_audio(&mut self.w, frame).await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            while let Ok(got) = self.got.try_recv() {
                match got {
                    wire::Frame::Audio(pcm) => self.sound.extend(pcm),
                    wire::Frame::Json(m) => self.pending.push(m),
                }
            }
        }
    }

    /// Seconds of what was spoken that is not silence.
    fn voiced(&self) -> f32 {
        self.sound.chunks_exact(2).filter(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() > 1000).count() as f32 / 8000.0
    }

    async fn answer(&mut self, id: u64, texts: &[&str], hangup: bool) {
        for text in texts {
            self.send(ToVoice::Text { id, text: text.to_string() }).await;
        }
        self.send(ToVoice::Done { id, hangup }).await;
    }
}

struct World {
    soniox: Soniox,
    fish: Fish,
    stt: String,
    tts: String,
}

async fn world(lines: &[&str]) -> (World, Plugin) {
    let soniox = Soniox { lines: Arc::new(Mutex::new(lines.iter().map(|l| l.to_string()).collect())), ..Default::default() };
    let fish = Fish::default();
    let stt = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tts = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let urls = (format!("ws://{}", stt.local_addr().unwrap()), format!("ws://{}", tts.local_addr().unwrap()));
    tokio::spawn(soniox.clone().serve(stt));
    tokio::spawn(fish.clone().serve(tts));
    let mut plugin = Plugin::start();
    plugin.next(&["ready"], 5.0).await;
    (World { soniox, fish, stt: urls.0, tts: urls.1 }, plugin)
}

impl World {
    fn start(&self) -> Start {
        Start {
            call: "c1".into(),
            system: "You are on the phone for Mio.".into(),
            connected: "(The call is connected.)".into(),
            quiet: "(Nobody is speaking.)".into(),
            speaks_first: false,
            first_wait: 3.0,
            quiet_seconds: 8,
            quiet_times: 2,
            stt: Listen { key: "k-stt".into(), languages: vec!["ja".into(), "zh-CN".into(), "en".into()], url: Some(self.stt.clone()) },
            tts: Speak { key: "k-tts".into(), voice: "voice-1".into(), model: "s2.1-pro".into(), latency: "balanced".into(), url: Some(self.tts.clone()) },
        }
    }
}

fn said(role: &str, content: &str) -> Said {
    Said { role: role.into(), content: content.into() }
}

fn ask(m: FromVoice) -> (u64, Vec<Said>) {
    match m {
        FromVoice::Ask { id, messages } => (id, messages),
        other => panic!("not an ask: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_we_answered_is_opened_heard_answered_and_ended_by_the_model() {
    let (world, mut plugin) = world(&["Is this Mio's number?"]).await;
    plugin.send(ToVoice::Start(Box::new(Start { speaks_first: true, ..world.start() }))).await;

    // We answered: the model opens, knowing only that the call is connected.
    let (id, messages) = ask(plugin.next(&["ask"], 5.0).await);
    assert_eq!(messages, [said("system", "You are on the phone for Mio."), said("user", "(The call is connected.)")]);
    plugin.answer(id, &["Hello, this is ", "Mio's assistant. ", "Who is calling?"], false).await;
    let spoken = plugin.next(&["said"], 5.0).await;
    assert_eq!(spoken, FromVoice::Said { who: Speaker::Assistant, text: "Hello, this is Mio's assistant. Who is calling?".into() });
    assert!(plugin.voiced() > 0.3, "{:.2} s of voice reached the line", plugin.voiced());
    assert_eq!(plugin.sound.len() % 2, 0);
    // The services got the keys, the voice and the languages they were given.
    assert_eq!(world.fish.headers.lock().unwrap()["authorization"], "Bearer k-tts");
    assert_eq!(world.fish.headers.lock().unwrap()["model"], "s2.1-pro");
    let request = world.fish.request.lock().unwrap().clone().unwrap();
    assert_eq!((request["reference_id"].as_str(), request["format"].as_str(), request["sample_rate"].as_u64()), (Some("voice-1"), Some("pcm"), Some(24000)));
    assert_eq!(world.soniox.headers.lock().unwrap()["authorization"], "Bearer k-stt");
    let config = world.soniox.config.lock().unwrap().clone().unwrap();
    assert_eq!(config["language_hints"], json!(["ja", "zh", "en"]));
    assert_eq!((config["sample_rate"].as_u64(), config["audio_format"].as_str()), (Some(8000), Some("pcm_s16le")));
    // Sentences went to the voice as they were finished.
    assert_eq!(*world.fish.texts.lock().unwrap(), ["Hello, this is Mio's assistant.", " Who is calling?"]);

    // The other side speaks; when they finish the model is asked with what was said.
    plugin.speak(&loud(), 0.7).await;
    plugin.speak(&silent(), 0.5).await;
    let heard = plugin.next(&["said"], 5.0).await;
    assert_eq!(heard, FromVoice::Said { who: Speaker::Peer, text: "Is this Mio's number?".into() });
    let (id, messages) = ask(plugin.next(&["ask"], 5.0).await);
    assert_eq!(messages.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(), ["system", "user", "assistant", "user"]);
    assert_eq!(messages[2].content, "Hello, this is Mio's assistant. Who is calling?");
    assert_eq!(messages[3].content, "Is this Mio's number?");

    // The model says goodbye: its last words are spoken, then the call is ended.
    plugin.answer(id, &["Yes. I will tell her. Goodbye."], true).await;
    let last = plugin.next(&["said"], 5.0).await;
    assert_eq!(last, FromVoice::Said { who: Speaker::Assistant, text: "Yes. I will tell her. Goodbye.".into() });
    plugin.next(&["hangup"], 5.0).await;
    assert!(world.fish.texts.lock().unwrap().concat().ends_with("Goodbye."));

    plugin.send(ToVoice::Stop).await;
    plugin.next(&["stopped"], 5.0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_we_placed_waits_for_the_other_side_and_a_quiet_line_is_given_up() {
    let (world, mut plugin) = world(&["Sakura Dining, hello."]).await;
    plugin.send(ToVoice::Start(Box::new(Start { first_wait: 30.0, quiet_seconds: 1, quiet_times: 1, ..world.start() }))).await;

    // They picked up: nothing is asked of the model until they have spoken.
    plugin.speak(&silent(), 0.6).await;
    assert!(!plugin.pending.iter().any(|m| kind(m) == "ask"));
    plugin.speak(&loud(), 0.7).await;
    plugin.speak(&silent(), 0.5).await;
    let (id, messages) = ask(plugin.next(&["ask"], 5.0).await);
    assert_eq!(messages[1..], [said("user", "Sakura Dining, hello.")]);

    // The model fails once: it is asked again, with the same conversation.
    plugin.send(ToVoice::Failed { id, message: "429".into() }).await;
    let (again, same) = ask(plugin.next(&["ask"], 5.0).await);
    assert!(again != id && same == messages);
    plugin.answer(again, &["Hello, I would like to book a table."], false).await;
    assert!(matches!(plugin.next(&["said"], 5.0).await, FromVoice::Said { who: Speaker::Peer, .. }));
    assert!(matches!(plugin.next(&["said"], 5.0).await, FromVoice::Said { who: Speaker::Assistant, .. }));

    // Nobody answers: we speak into the quiet once, then give the call up.
    let (id, messages) = ask(plugin.next(&["ask"], 5.0).await);
    assert_eq!(messages.last(), Some(&said("user", "(Nobody is speaking.)")));
    plugin.answer(id, &["Hello? Are you there?"], false).await;
    plugin.next(&["hangup"], 5.0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_placed_call_nobody_opens_is_opened_by_us_and_being_cut_off_cancels_the_answer() {
    let (world, mut plugin) = world(&["Wait, who is this?"]).await;
    plugin.send(ToVoice::Start(Box::new(Start { first_wait: 0.5, ..world.start() }))).await;
    let (id, messages) = ask(plugin.next(&["ask"], 5.0).await);
    assert_eq!(messages.last(), Some(&said("user", "(The call is connected.)")));

    // While the answer is still being written, the other side speaks: it is not wanted.
    plugin.send(ToVoice::Text { id, text: "Hello, this is a long explanation. ".into() }).await;
    plugin.speak(&loud(), 0.7).await;
    plugin.speak(&silent(), 0.5).await;
    assert_eq!(plugin.next(&["cancel"], 5.0).await, FromVoice::Cancel { id });
    let (next, messages) = ask(plugin.next(&["ask"], 5.0).await);
    assert!(next > id);
    assert_eq!(messages.last(), Some(&said("user", "Wait, who is this?")));
    // The words it had already spoken stay in the conversation.
    assert_eq!(messages[messages.len() - 2], said("assistant", "Hello, this is a long explanation."));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_service_that_cannot_be_reached_is_reported_and_the_engine_stays_for_the_next_call() {
    let (world, mut plugin) = world(&[]).await;
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let nowhere = format!("ws://{}", closed.local_addr().unwrap());
    drop(closed);
    let mut broken = world.start();
    broken.stt.url = Some(nowhere);
    plugin.send(ToVoice::Start(Box::new(broken))).await;
    let FromVoice::Error { message } = plugin.next(&["error"], 15.0).await else { unreachable!() };
    assert!(message.contains("127.0.0.1"), "{message}");
    plugin.send(ToVoice::Stop).await;
    plugin.next(&["stopped"], 5.0).await;

    plugin.send(ToVoice::Start(Box::new(Start { speaks_first: true, ..world.start() }))).await;
    assert_eq!(ask(plugin.next(&["ask"], 5.0).await).0, 1);
    // The plugin goes away: both halves of its pipe are gone.
    drop(plugin.w);
    plugin.reading.abort();
    let reason = tokio::time::timeout(Duration::from_secs(5), plugin.engine).await.unwrap().unwrap();
    assert!(reason.contains("link"), "{reason}");
}

// ── The plugin with the engine built in ─────────────────────────────────────────────

mod plugin {
    use super::*;
    use axon_call_pipecat::Voice as VoicePlugin;
    use axon_contracts::call::{self, Call, Direction, LineState, State};
    use axon_kernel::capability::FnCapability;
    use axon_kernel::config::LAYER_DEFAULT;
    use axon_kernel::{async_trait, Ctx, Kernel, Layer, Manifest, MemorySecrets, Plugin as KernelPlugin, SecretStore};
    use axon_testkit::{FakeModel, Reply};

    /// The line: owns the `call.*` names the voice uses and the sound of the call.
    #[derive(Clone, Default)]
    struct Line {
        ctx: Arc<Mutex<Option<Ctx>>>,
        ready: Arc<Mutex<bool>>,
        notes: Arc<Mutex<Vec<call::Line>>>,
        hangups: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait]
    impl KernelPlugin for Line {
        fn manifest(&self) -> Manifest {
            Manifest {
                name: "sip".into(),
                version: "0".into(),
                provides: [call::VOICE, call::NOTE, call::HANGUP, call::LINES].map(String::from).to_vec(),
                emits: [call::TOPIC_STARTED, call::TOPIC_LINE].map(String::from).to_vec(),
                streams: vec![call::STREAM_AUDIO.into()],
                ..Default::default()
            }
        }

        async fn start(&self, ctx: Ctx) -> axon_kernel::Result<()> {
            let me = self.clone();
            ctx.provide(FnCapability::new(call::VOICE, "", move |v: call::Voice, _cx| {
                *me.ready.lock().unwrap() = v.ready;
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
            ctx.provide(FnCapability::new(call::LINES, "", move |_: Value, _cx| async {
                Ok(serde_json::to_value(vec![LineState { line: "sip".into(), state: "online".into(), ..Default::default() }])?)
            }))?;
            *self.ctx.lock().unwrap() = Some(ctx);
            Ok(())
        }
    }

    async fn soon(what: &str, done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{what} never happened");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_call_we_answered_is_spoken_by_the_engine_built_into_the_app() {
        let (world, _) = super::world(&["Is Mio there?"]).await;
        let line = Line::default();
        let model = FakeModel::new(|_, n| Ok(Reply::text(["Hello, this is Mio's assistant.", "She is out. Goodbye. [end]"][n.min(1)])));
        let secrets = Arc::new(MemorySecrets::default());
        secrets.set("voice/listen_key", "key-to-listen").unwrap();
        secrets.set("voice/speak_key", "key-to-speak").unwrap();
        let (l, m) = (line.clone(), model.clone());
        let k = Kernel::builder()
            .secrets(secrets)
            .plugin(move || l.clone())
            .plugin(move || m.clone())
            .plugin(VoicePlugin::default)
            .build()
            .unwrap();
        let text = format!(
            "[[entry]]\nid = \"voice\"\nname = \"call-pipecat\"\n[entry.config]\nengine = \"native\"\nshare_profile = false\n\
             listen_url = \"{}\"\nspeak_url = \"{}\"\n\n[[entry]]\nid = \"sip\"\nname = \"sip\"\n\n[[entry]]\nid = \"models\"\nname = \"models\"\n",
            world.stt, world.tts
        );
        k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
        soon("the voice is ready", || *line.ready.lock().unwrap()).await;

        // A call comes in: the engine opens it with the model's words, through the gateway.
        let ctx = line.ctx.lock().unwrap().clone().unwrap();
        let call = Call { id: "c1".into(), line: "sip".into(), direction: Direction::In, peer: "0312345678".into(), state: State::Talking, language: "en".into(), ..Default::default() };
        let mut end = ctx.open_stream(call::STREAM_AUDIO, &call.id, 64).unwrap();
        ctx.emit(call::TOPIC_STARTED, serde_json::to_value(&call).unwrap()).unwrap();
        let mut voiced = 0usize;
        let talk = async {
            // Sound reaches the line in its frames while the other side's goes to Soniox.
            let mut sent = 0;
            loop {
                tokio::select! {
                    frame = end.rx.recv() => {
                        let frame = frame.expect("the line's sound");
                        assert_eq!(frame.len(), call::FRAME_BYTES);
                        voiced += frame.chunks_exact(2).filter(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() > 1000).count();
                    }
                    _ = tokio::time::sleep(Duration::from_millis(20)) => {
                        if line.notes.lock().unwrap().is_empty() {
                            continue;
                        }
                        // After the greeting: 0.7 s of their voice, then quiet.
                        let frame = if sent < 35 { loud() } else { silent() };
                        sent += 1;
                        let _ = end.tx.send(frame).await;
                        if !line.hangups.lock().unwrap().is_empty() {
                            return;
                        }
                    }
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(15), talk).await.expect("the call ends");

        assert!(voiced as f32 / 8000.0 > 0.3, "{} s of voice reached the line", voiced as f32 / 8000.0);
        let notes: Vec<_> = line.notes.lock().unwrap().iter().map(|n| (n.who, n.text.clone())).collect();
        assert_eq!(
            notes,
            [
                (Speaker::Assistant, "Hello, this is Mio's assistant.".to_string()),
                (Speaker::Peer, "Is Mio there?".to_string()),
                (Speaker::Assistant, "She is out. Goodbye.".to_string()),
            ]
        );
        assert_eq!(*line.hangups.lock().unwrap(), ["c1"]);
        let asked = model.calls();
        assert_eq!(asked.len(), 2);
        assert_eq!((asked[1].role.as_str(), asked[1].stream), ("call", true));
        assert_eq!(world.soniox.headers.lock().unwrap()["authorization"], "Bearer key-to-listen");
        assert_eq!(world.fish.headers.lock().unwrap()["authorization"], "Bearer key-to-speak");
        k.stop().await;
    }
}
