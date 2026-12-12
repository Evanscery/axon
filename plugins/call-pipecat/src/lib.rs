//! The voice of phone calls on a desktop.
//!
//! The line plugin (`sip`) owns the calls and hands each one's sound over as the
//! `call.audio` stream. This plugin takes the far end of that stream and gives it to a
//! speech program that runs beside the app (sidecars/call-pipecat: Pipecat with Soniox
//! for listening and Fish Audio for speaking, the pipeline of hotaru-call). The program
//! holds no model key: every turn it asks this plugin for the model's words, and this
//! plugin asks the model gateway (`models.chat`, role `call`), so the ledger, the budgets
//! and the choice of model are the same as for everything else.
//!
//! What the line is told: whether speech is ready (`call.voice`), every line heard or
//! spoken (`call.note`), and when the conversation is over (`call.hangup`).
//!
//! On a phone there is no Python: the engine built into the app (`native`, the same
//! services and turn-taking in Rust) does the program's work, over a pipe instead of a
//! socket, and everything else here stays the same.

pub mod config;
pub mod native;
pub mod program;
pub mod prompt;
pub mod wire;

use axon_contracts::call::{self, Call, Direction, LineState, Speaker};
use axon_contracts::memory;
use axon_contracts::models::{self, ChatRequest, ChatResponse, Delta, Message};
use axon_kernel::envelope::{new_id, now_ms};
use axon_kernel::{async_trait, json, Ctx, Egress, End, Error, FluentValue, Manifest, Plugin, Result, Runtime, Value};
use config::VoiceConfig;
use program::Program;
use prompt::Cut;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWrite;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use wire::{Frame, FromVoice, Said, ToVoice};

/// A question to the model that is still being answered.
struct Ask {
    /// The id its `models.delta` events follow.
    corr: String,
    task: JoinHandle<()>,
    cut: Cut,
    /// The model's words received so far, as they came.
    raw: String,
}

/// The call being spoken.
struct Live {
    call: Call,
    end: End,
    /// Sound from the program not yet cut into frames.
    out: Vec<u8>,
}

impl Live {
    /// Sound from the program, to the line in the stream's frames.
    fn play(&mut self, pcm: &[u8]) {
        self.out.extend_from_slice(pcm);
        while self.out.len() >= call::FRAME_BYTES {
            let frame: Vec<u8> = self.out.drain(..call::FRAME_BYTES).collect();
            // The program keeps to the clock; a full stream means the line is not
            // taking sound, and old sound is worth nothing.
            let _ = self.end.tx.try_send(frame);
        }
    }
}

/// The next frame the line heard; never, when there is no call.
async fn heard(live: &mut Option<Live>) -> Option<Vec<u8>> {
    match live {
        Some(live) => live.end.rx.recv().await,
        None => std::future::pending().await,
    }
}

/// A task that ends with its owner.
struct Aborting(JoinHandle<()>);

impl Drop for Aborting {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What does the speaking.
enum Runner {
    /// The speech program beside the app.
    Program(Program),
    /// The engine built into the app.
    Native(JoinHandle<String>),
}

/// How the speech ended; never, when the program was not started here.
async fn ended(runner: &mut Option<Runner>) -> String {
    match runner {
        Some(Runner::Program(program)) => program.ended().await,
        Some(Runner::Native(task)) => match task.await {
            Ok(reason) => reason,
            Err(e) => e.to_string(),
        },
        None => std::future::pending().await,
    }
}

fn other(url: &str) -> Option<String> {
    Some(url.trim().to_string()).filter(|u| !u.is_empty())
}

type Answer = (u64, std::result::Result<String, String>);

struct Inner {
    ctx: Ctx,
    cfg: VoiceConfig,
    listen_key: String,
    speak_key: String,
}

impl Inner {
    fn t(&self, key: &str, args: &[(&str, FluentValue)]) -> String {
        self.ctx.i18n.t(key, args)
    }

    /// Tells the line whether calls can be spoken.
    async fn tell(&self, ready: bool, error: Option<String>) {
        let voice = serde_json::to_value(call::Voice { ready, error }).unwrap_or(Value::Null);
        if let Err(e) = self.ctx.invoke(call::VOICE, voice).await {
            tracing::debug!("call.voice: {e}");
        }
    }

    async fn line_on(&self) -> bool {
        let lines = self.ctx.invoke(call::LINES, json!({})).await;
        match lines.and_then(|v| Ok(serde_json::from_value::<Vec<LineState>>(v)?)) {
            Ok(lines) => lines.iter().any(|l| l.state != "off"),
            Err(_) => false,
        }
    }

    async fn run(self: Arc<Self>) {
        // The line plugin may start after this one, and registers its capabilities one by
        // one: asking about lines before `call.lines` is there would read as "no line".
        while !(self.ctx.has(call::VOICE) && self.ctx.has(call::LINES)) {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        if self.listen_key.is_empty() || self.speak_key.is_empty() {
            self.tell(false, Some(self.t("voice-no-keys", &[]))).await;
            return;
        }
        // Nothing is started for a line that is not there.
        let mut lines = self.ctx.subscribe(call::TOPIC_LINE);
        if !self.line_on().await {
            self.tell(false, Some(self.t("voice-no-line", &[]))).await;
            while !self.line_on().await {
                // Told when a line changes; looked at again now and then all the same.
                match tokio::time::timeout(Duration::from_secs(10), lines.recv()).await {
                    Ok(None) => return,
                    Ok(Some(_)) | Err(_) => {}
                }
            }
        }
        drop(lines);

        let mut wait = 5u64;
        loop {
            self.tell(false, Some(self.t("voice-starting", &[]))).await;
            let began = Instant::now();
            let (was_ready, reason) = self.session().await;
            tracing::warn!("the speech program is gone: {reason}");
            let key = if was_ready { "voice-stopped" } else { "voice-no-program" };
            self.tell(false, Some(self.t(key, &[("error", reason.into())]))).await;
            if began.elapsed() > Duration::from_secs(120) {
                wait = 5;
            }
            tokio::time::sleep(Duration::from_secs(wait)).await;
            wait = (wait * 2).min(300);
        }
    }

    /// One life of the speech program: started, let in, served until it is gone.
    /// Returns whether it got ready, and why it ended.
    async fn session(self: &Arc<Self>) -> (bool, String) {
        if self.cfg.engine == "native" {
            return self.inside().await;
        }
        let listener = match TcpListener::bind(("127.0.0.1", self.cfg.port)).await {
            Ok(listener) => listener,
            Err(e) => return (false, e.to_string()),
        };
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(self.cfg.port);
        let token = if self.cfg.token.is_empty() { new_id() } else { self.cfg.token.clone() };
        let mut program = None;
        if self.cfg.start {
            match Program::start(&self.cfg, port, &token) {
                Ok(started) => program = Some(Runner::Program(started)),
                Err(e) => return (false, e),
            }
        }
        // Only what knows the token is the program.
        let (frames, writer) = loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    let _ = stream.set_nodelay(true);
                    let (mut reader, writer) = stream.into_split();
                    let hello = tokio::time::timeout(Duration::from_secs(10), wire::read(&mut reader)).await;
                    match hello {
                        Ok(Ok(Frame::Json(FromVoice::Hello { token: said, version })))
                            if said == token && version == wire::VERSION =>
                        {
                            let (tx, rx) = mpsc::channel(256);
                            tokio::spawn(async move {
                                while let Ok(frame) = wire::read(&mut reader).await {
                                    if tx.send(frame).await.is_err() {
                                        break;
                                    }
                                }
                            });
                            break (rx, writer);
                        }
                        _ => tracing::warn!("something that is not the speech program connected"),
                    }
                }
                reason = ended(&mut program) => return (false, reason),
            }
        };
        drop(listener);
        self.serve(frames, writer, program).await
    }

    /// One life of the engine built into the app, over a pipe.
    async fn inside(self: &Arc<Self>) -> (bool, String) {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let engine = tokio::spawn(native::run(theirs));
        let (mut reader, writer) = tokio::io::split(ours);
        let (tx, frames) = mpsc::channel(256);
        // The pipe closes (and the engine ends) only when both of its halves are gone,
        // also when this is dropped half-way because the plugin stops.
        let reading = Aborting(tokio::spawn(async move {
            while let Ok(frame) = wire::read(&mut reader).await {
                if tx.send(frame).await.is_err() {
                    break;
                }
            }
        }));
        let ended = self.serve(frames, writer, Some(Runner::Native(engine))).await;
        drop(reading);
        ended
    }

    async fn serve<W: AsyncWrite + Unpin>(
        self: &Arc<Self>,
        mut frames: mpsc::Receiver<Frame>,
        mut w: W,
        mut program: Option<Runner>,
    ) -> (bool, String) {
        let mut ready = false;
        let mut started = self.ctx.subscribe(call::TOPIC_STARTED);
        let mut states = self.ctx.subscribe(call::TOPIC_STATE);
        let mut deltas = self.ctx.subscribe(models::TOPIC_DELTA);
        let (answers_tx, mut answers) = mpsc::unbounded_channel::<Answer>();
        let mut live: Option<Live> = None;
        let mut asks: HashMap<u64, Ask> = HashMap::new();
        let forget = |asks: &mut HashMap<u64, Ask>| asks.drain().for_each(|(_, ask)| ask.task.abort());

        loop {
            let sent: std::io::Result<()> = tokio::select! {
                frame = frames.recv() => match frame {
                    None => return (ready, "it closed the connection".into()),
                    Some(Frame::Audio(pcm)) => {
                        if let Some(live) = &mut live {
                            live.play(&pcm);
                        }
                        Ok(())
                    }
                    Some(Frame::Json(message)) => {
                        match message {
                            FromVoice::Ready => {
                                ready = true;
                                self.tell(true, None).await;
                            }
                            FromVoice::Failed { message } => return (ready, message),
                            FromVoice::Ask { id, messages } => {
                                if live.is_some() {
                                    asks.insert(id, self.ask(id, messages, answers_tx.clone()));
                                }
                            }
                            FromVoice::Cancel { id } => {
                                if let Some(ask) = asks.remove(&id) {
                                    ask.task.abort();
                                }
                            }
                            FromVoice::Said { who, text } => {
                                if let Some(live) = &live {
                                    self.note(&live.call, who, text).await;
                                }
                            }
                            FromVoice::Hangup => {
                                if let Some(live) = &live {
                                    self.hang_up(&live.call).await;
                                }
                            }
                            FromVoice::Error { message } => {
                                tracing::warn!("the call could not be spoken: {message}");
                                if let Some(live) = &live {
                                    self.hang_up(&live.call).await;
                                }
                            }
                            FromVoice::Hello { .. } | FromVoice::Stopped | FromVoice::Unknown => {}
                        }
                        Ok(())
                    }
                },
                event = started.recv() => {
                    let Some(event) = event else { return (ready, "the app is stopping".into()) };
                    let taken = serde_json::from_value::<Call>(event.payload.clone())
                        .ok()
                        .and_then(|call| Some((self.ctx.take_stream(call::STREAM_AUDIO, &call.id)?, call)));
                    match taken {
                        Some((end, call)) => {
                            let mut sent = Ok(());
                            if live.take().is_some() {
                                forget(&mut asks);
                                sent = wire::write_json(&mut w, &ToVoice::Stop).await;
                            }
                            let start = self.start_of(&call).await;
                            live = Some(Live { call, end, out: Vec::new() });
                            match sent {
                                Ok(()) => wire::write_json(&mut w, &ToVoice::Start(Box::new(start))).await,
                                failed => failed,
                            }
                        }
                        // Another voice took it, or it is already over.
                        None => Ok(()),
                    }
                }
                event = states.recv() => {
                    let Some(event) = event else { return (ready, "the app is stopping".into()) };
                    let call = serde_json::from_value::<Call>(event.payload.clone()).ok();
                    // The user took the call over: the voice leaves it, without hanging up.
                    match (&live, call) {
                        (Some(l), Some(call)) if call.taken && call.id == l.call.id => {
                            live = None;
                            forget(&mut asks);
                            wire::write_json(&mut w, &ToVoice::Stop).await
                        }
                        _ => Ok(()),
                    }
                }
                event = deltas.recv() => {
                    let Some(event) = event else { return (ready, "the app is stopping".into()) };
                    let ask = event.corr.as_deref().and_then(|corr| asks.iter_mut().find(|(_, a)| a.corr == corr));
                    match (ask, serde_json::from_value::<Delta>(event.payload.clone())) {
                        (Some((id, ask)), Ok(delta)) => {
                            ask.raw.push_str(&delta.text);
                            let text = ask.cut.feed(&delta.text);
                            if text.is_empty() {
                                Ok(())
                            } else {
                                wire::write_json(&mut w, &ToVoice::Text { id: *id, text }).await
                            }
                        }
                        _ => Ok(()),
                    }
                }
                Some((id, answer)) = answers.recv() => match (asks.remove(&id), answer) {
                    (None, _) => Ok(()),
                    (Some(_), Err(message)) => wire::write_json(&mut w, &ToVoice::Failed { id, message }).await,
                    (Some(mut ask), Ok(whole)) => {
                        // What the events have not brought (all of it, from a model that
                        // does not stream).
                        let missing = whole.strip_prefix(ask.raw.as_str()).unwrap_or("");
                        let mut text = ask.cut.feed(missing);
                        text.push_str(&ask.cut.rest());
                        let mut sent = Ok(());
                        if !text.is_empty() {
                            sent = wire::write_json(&mut w, &ToVoice::Text { id, text }).await;
                        }
                        match sent {
                            Ok(()) => wire::write_json(&mut w, &ToVoice::Done { id, hangup: ask.cut.ended }).await,
                            failed => failed,
                        }
                    }
                },
                pcm = heard(&mut live) => match pcm {
                    Some(pcm) => wire::write_audio(&mut w, &pcm).await,
                    // The line let go of the stream: the call is over.
                    None => {
                        live = None;
                        forget(&mut asks);
                        wire::write_json(&mut w, &ToVoice::Stop).await
                    }
                },
                reason = ended(&mut program) => return (ready, reason),
            };
            if let Err(e) = sent {
                return (ready, e.to_string());
            }
        }
    }

    /// Asks the model for the next words of the conversation.
    fn ask(self: &Arc<Self>, id: u64, messages: Vec<Said>, answers: mpsc::UnboundedSender<Answer>) -> Ask {
        let corr = new_id();
        let request = ChatRequest {
            role: "call".into(),
            messages: messages
                .into_iter()
                .map(|m| match m.role.as_str() {
                    "system" => Message::system(m.content),
                    "assistant" => Message::assistant(m.content),
                    _ => Message::user(m.content),
                })
                .collect(),
            tools: Vec::new(),
            max_tokens: Some(self.cfg.reply_tokens),
            temperature: None,
            stream: true,
            purpose: "call".into(),
        };
        let (this, following) = (self.clone(), corr.clone());
        let task = tokio::spawn(async move {
            let answer = async {
                let args = serde_json::to_value(&request)?;
                let reply = this.ctx.invoke_following(models::CHAT, &following, args).await?;
                Ok::<_, Error>(serde_json::from_value::<ChatResponse>(reply)?.message.content)
            };
            let _ = answers.send((id, answer.await.map_err(|e| e.to_string())));
        });
        Ask { corr, task, cut: Cut::default(), raw: String::new() }
    }

    async fn note(&self, call: &Call, who: Speaker, text: String) {
        let line = call::Line { call: call.id.clone(), who, text, ts: now_ms() };
        if let Err(e) = self.ctx.invoke(call::NOTE, serde_json::to_value(line).unwrap_or(Value::Null)).await {
            tracing::warn!("call.note: {e}");
        }
    }

    async fn hang_up(&self, call: &Call) {
        if let Err(e) = self.ctx.invoke(call::HANGUP, json!({ "call": call.id })).await {
            tracing::warn!("call.hangup: {e}");
        }
    }

    /// What the program needs to speak this call.
    async fn start_of(&self, call: &Call) -> wire::Start {
        let mut profile = Vec::new();
        if self.cfg.share_profile && self.ctx.has(memory::STATE) {
            let state = self.ctx.invoke(memory::STATE, json!({})).await;
            if let Ok(state) = state.and_then(|v| Ok(serde_json::from_value::<memory::State>(v)?)) {
                profile = state.profile.into_iter().map(|e| e.text).collect();
            }
        }
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M (%a)").to_string();
        let texts = prompt::texts(&self.ctx.i18n, &self.cfg, call, &profile, &now);
        // The call's language first; people also fall into the user's own and English.
        let mut languages = vec![call.language.clone()];
        for language in [self.ctx.i18n.locale(), "en".to_string()] {
            if !languages.contains(&language) {
                languages.push(language);
            }
        }
        wire::Start {
            call: call.id.clone(),
            system: texts.system,
            connected: texts.connected,
            quiet: texts.quiet,
            speaks_first: call.direction == Direction::In,
            first_wait: self.cfg.first_wait_seconds,
            quiet_seconds: self.cfg.quiet_seconds,
            quiet_times: self.cfg.quiet_times,
            stt: wire::Listen { key: self.listen_key.clone(), languages, url: other(&self.cfg.listen_url) },
            tts: wire::Speak {
                key: self.speak_key.clone(),
                voice: self.cfg.voice.clone(),
                model: self.cfg.voice_model.clone(),
                latency: self.cfg.latency.clone(),
                url: other(&self.cfg.speak_url),
            },
        }
    }
}

#[derive(Default)]
pub struct Voice {
    task: Mutex<Option<JoinHandle<()>>>,
}

#[async_trait]
impl Plugin for Voice {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "call-pipecat".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            // The other side's voice goes to speech recognition, the assistant's words to
            // speech synthesis.
            egress: Egress::ThirdParty,
            runtime: if cfg!(target_os = "android") { Runtime::Native } else { Runtime::Sidecar },
            config_schema: serde_json::to_value(schemars::schema_for!(VoiceConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: VoiceConfig = ctx.config_as()?;
        ctx.i18n.load(
            "voice",
            &[
                ("en", include_str!("../../../locales/en/voice.ftl")), ("en", include_str!("../../../locales/en/prompts/voice.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/voice.ftl")), ("zh-CN", include_str!("../../../locales/zh-CN/prompts/voice.ftl")),
                ("ja", include_str!("../../../locales/ja/voice.ftl")), ("ja", include_str!("../../../locales/ja/prompts/voice.ftl")),
            ],
        )?;
        let inner = Arc::new(Inner {
            listen_key: ctx.secret("listen_key")?.unwrap_or_default(),
            speak_key: ctx.secret("speak_key")?.unwrap_or_default(),
            cfg,
            ctx,
        });
        *self.task.lock().unwrap() = Some(tokio::spawn(inner.run()));
        Ok(())
    }

    /// Ends the speech program with the task that owns it.
    async fn stop(&self) -> Result<()> {
        if let Some(task) = self.task.lock().unwrap().take() {
            task.abort();
        }
        Ok(())
    }
}
