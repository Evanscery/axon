//! The speech engine built into the app: the same work as the speech program beside it
//! (sidecars/call-pipecat), in Rust, so it runs where Python does not (Android). It speaks
//! the program's messages (`wire`) over a pipe, so the plugin treats both alike.
//!
//! Who speaks when follows hotaru-call's pipeline: Soniox decides when the other side has
//! finished, the voice detector notices that they started (the fastest way to stop
//! talking over them), a failed model request is asked once more, and a quiet line is
//! spoken into a limited number of times.

pub mod listen;
pub mod sound;
pub mod speak;

use crate::wire::{self, FromVoice, Said, Start, ToVoice};
use axon_contracts::call::{Speaker, FRAME_BYTES};
use listen::{Heard, Listener};
use sound::{Noticed, Vad};
use speak::{Spoken, Voice};
use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// Before asking the model again when it failed to answer.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(1);
/// After the last words were handed to the line, before hanging up: they are still playing.
const LAST_WORDS: Duration = Duration::from_millis(600);
/// Without a word from the model for this long, the turn counts as failed.
const MODEL_QUIET: Duration = Duration::from_secs(30);
/// Silence (the detector's, and no new words) after which a turn Soniox has not ended is
/// finalized; see stt.py of the speech program for the measurements behind it.
const STALL: Duration = Duration::from_millis(1200);
/// Frames handed to the line ahead of the clock when a turn starts speaking.
const LEAD: usize = 2;

fn tls() -> Arc<rustls::ClientConfig> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
            Arc::new(
                rustls::ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .expect("the default protocol versions are supported")
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            )
        })
        .clone()
}

/// A WebSocket to a speech service (or, in tests, a stand-in on loopback).
pub async fn connect(url: &str, headers: &[(&str, String)]) -> Result<Ws, String> {
    let host = url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or(url).to_string();
    let mut request = url.into_client_request().map_err(|e| format!("{host}: {e}"))?;
    for (name, value) in headers {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|e| format!("{host}: {e}"))?;
        let value = HeaderValue::from_str(value).map_err(|e| format!("{host}: {e}"))?;
        request.headers_mut().insert(name, value);
    }
    let connector = tokio_tungstenite::Connector::Rustls(tls());
    let connecting = tokio_tungstenite::connect_async_tls_with_config(request, None, true, Some(connector));
    match tokio::time::timeout(Duration::from_secs(10), connecting).await {
        Ok(Ok((ws, _))) => Ok(ws),
        Ok(Err(e)) => Err(format!("{host}: {e}")),
        Err(_) => Err(format!("{host}: no answer in 10 s")),
    }
}

enum Out {
    Json(FromVoice),
    Sound(Vec<u8>),
}

#[derive(Clone)]
struct Link(mpsc::UnboundedSender<Out>);

impl Link {
    fn send(&self, message: FromVoice) {
        let _ = self.0.send(Out::Json(message));
    }
    fn sound(&self, pcm: Vec<u8>) {
        let _ = self.0.send(Out::Sound(pcm));
    }
}

enum Inbox {
    Heard(Vec<u8>),
    Answer(ToVoice),
}

/// Serves the plugin over `link` until it goes away; returns why it ended.
pub async fn run<S: AsyncRead + AsyncWrite + Send + 'static>(link: S) -> String {
    let (mut reader, mut writer) = tokio::io::split(link);
    let (out, mut outgoing) = mpsc::unbounded_channel::<Out>();
    let writing = tokio::spawn(async move {
        while let Some(message) = outgoing.recv().await {
            let sent = match message {
                Out::Json(json) => wire::write_json(&mut writer, &json).await,
                Out::Sound(pcm) => wire::write_audio(&mut writer, &pcm).await,
            };
            if sent.is_err() {
                break;
            }
        }
    });
    let link = Link(out);
    link.send(FromVoice::Ready);
    let mut call: Option<(mpsc::UnboundedSender<Inbox>, JoinHandle<()>)> = None;
    let reason = loop {
        let (kind, body) = match wire::read_raw(&mut reader).await {
            Ok(message) => message,
            Err(e) => break format!("the link closed: {e}"),
        };
        if kind == wire::AUDIO {
            if let Some((tx, _)) = &call {
                let _ = tx.send(Inbox::Heard(body));
            }
            continue;
        }
        let Ok(message) = serde_json::from_slice::<ToVoice>(&body) else { continue };
        match message {
            ToVoice::Start(start) => {
                if let Some((_, task)) = call.take() {
                    task.abort();
                }
                let (tx, rx) = mpsc::unbounded_channel();
                let task = tokio::spawn(Conversation::new(*start, link.clone()).run(rx));
                call = Some((tx, task));
            }
            ToVoice::Stop => {
                if let Some((_, task)) = call.take() {
                    task.abort();
                }
                link.send(FromVoice::Stopped);
            }
            answer => {
                if let Some((tx, _)) = &call {
                    let _ = tx.send(Inbox::Answer(answer));
                }
            }
        }
    };
    if let Some((_, task)) = call.take() {
        task.abort();
    }
    writing.abort();
    reason
}

/// A question to the model and what came of it.
struct Asking {
    id: u64,
    /// Words not yet handed to the voice: the start of a sentence.
    pending: String,
    /// Words handed to the voice.
    said: String,
    done: bool,
    /// When the model last said something.
    heard_at: Instant,
    /// The voice speaking this turn's words.
    turn: speak::Turn,
    /// The voice has spoken all of them.
    spoken: bool,
}

/// One phone call, from `start` to its end.
struct Conversation {
    start: Start,
    link: Link,
    messages: Vec<Said>,
    listener: Listener,
    voice: Voice,
    vad: Vad,
    asked: u64,
    asking: Option<Asking>,
    /// The voice's sound not yet handed to the line.
    sound: VecDeque<u8>,
    /// Some of this turn's sound has reached the line.
    played: bool,
    /// The other side is in a turn of theirs.
    their_turn: bool,
    /// They have said something since the call connected.
    spoke: bool,
    /// Their words in the open turn, and when they last changed.
    words: String,
    words_at: Instant,
    /// When the detector last heard them stop, in the open turn.
    stopped_at: Option<Instant>,
    /// Times in a row the assistant spoke into a quiet line.
    quiet: u32,
    /// The model said goodbye, or the line went quiet for good.
    ending: bool,
    /// The message count at the last retry: one retry per unanswered turn.
    asked_again_at: Option<usize>,
    // Deadlines.
    opening: Option<Instant>,
    idle: Option<Instant>,
    ask_again: Option<Instant>,
    hang_up: Option<Instant>,
}

/// Takes the first finished sentence (or clause long enough to speak) off `text`.
fn sentence(text: &mut String) -> Option<String> {
    let mut end = None;
    for (i, c) in text.char_indices() {
        let next = text[i + c.len_utf8()..].chars().next();
        let closes = match c {
            '。' | '！' | '？' | '\n' => true,
            '.' | '!' | '?' => next.is_some_and(char::is_whitespace),
            _ => false,
        };
        if closes {
            end = Some(i + c.len_utf8());
            break;
        }
    }
    let end = end?;
    let rest = text.split_off(end);
    let taken = std::mem::replace(text, rest);
    Some(taken)
}

async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn next_heard(listener: &mut Listener) -> Heard {
    match listener.heard.recv().await {
        Some(heard) => heard,
        None => std::future::pending().await,
    }
}

async fn next_spoken(asking: &mut Option<Asking>) -> Spoken {
    match asking {
        Some(a) if !a.spoken => match a.turn.spoken.recv().await {
            Some(spoken) => spoken,
            None => Spoken::Failed("the voice stopped".into()),
        },
        _ => std::future::pending().await,
    }
}

impl Conversation {
    fn new(start: Start, link: Link) -> Conversation {
        let listener = Listener::open(start.stt.clone());
        let voice = Voice::new(start.tts.clone());
        let messages = vec![Said { role: "system".into(), content: start.system.clone() }];
        Conversation {
            listener,
            voice,
            link,
            messages,
            vad: Vad::default(),
            asked: 0,
            asking: None,
            sound: VecDeque::new(),
            played: false,
            their_turn: false,
            spoke: false,
            words: String::new(),
            words_at: Instant::now(),
            stopped_at: None,
            quiet: 0,
            ending: false,
            asked_again_at: None,
            opening: None,
            idle: None,
            ask_again: None,
            hang_up: None,
            start,
        }
    }

    async fn run(mut self, mut inbox: mpsc::UnboundedReceiver<Inbox>) {
        // A call we answered is ours to open. One we placed is opened by whoever picked up
        // ("Hello, ... speaking"); if they stay quiet, we start.
        if self.start.speaks_first {
            self.open_the_call();
        } else {
            self.opening = Some(Instant::now() + Duration::from_secs_f32(self.start.first_wait.max(0.0)));
        }
        let mut clock = tokio::time::interval(Duration::from_millis(20));
        clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            let stall = self.stopped_at.filter(|_| self.their_turn).map(|at| at.max(self.words_at) + STALL);
            let model_quiet = self.asking.as_ref().filter(|a| !a.done).map(|a| a.heard_at + MODEL_QUIET);
            tokio::select! {
                message = inbox.recv() => match message {
                    None => return,
                    Some(Inbox::Heard(pcm)) => self.heard(&pcm),
                    Some(Inbox::Answer(answer)) => self.answer(answer),
                },
                heard = next_heard(&mut self.listener) => match heard {
                    Heard::Words(words) => {
                        self.words_at = Instant::now();
                        self.words = words;
                        self.they_started();
                    }
                    Heard::Turn(said) => self.their_turn_ended(said),
                    Heard::Failed(e) => return self.broke(e),
                },
                spoken = next_spoken(&mut self.asking) => match spoken {
                    Spoken::Sound(pcm) => self.sound.extend(pcm),
                    Spoken::Finished => {
                        if let Some(a) = &mut self.asking {
                            a.spoken = true;
                        }
                    }
                    Spoken::Failed(e) => return self.broke(e),
                },
                _ = clock.tick() => self.play(),
                _ = until(self.opening) => {
                    self.opening = None;
                    if !self.spoke {
                        self.open_the_call();
                    }
                }
                _ = until(self.idle) => {
                    self.idle = None;
                    self.line_is_quiet();
                }
                _ = until(self.ask_again) => {
                    self.ask_again = None;
                    if self.asking.is_none() && !self.their_turn && Some(self.messages.len()) == self.asked_again_at {
                        tracing::warn!("the model failed; asking again");
                        self.ask();
                    }
                }
                _ = until(self.hang_up) => {
                    self.hang_up = None;
                    self.link.send(FromVoice::Hangup);
                }
                _ = until(stall) => {
                    self.stopped_at = None;
                    if self.words.trim().is_empty() {
                        // Only noise: their turn is over without words.
                        self.their_turn = false;
                        self.wait_for_them();
                    } else {
                        tracing::info!("no end of turn {:.2} s after the detector stopped, finalizing", STALL.as_secs_f32());
                        self.listener.finalize();
                    }
                }
                _ = until(model_quiet) => self.model_failed("the model did not answer in time".into()),
            }
        }
    }

    fn broke(&mut self, error: String) {
        tracing::warn!("the call cannot be spoken: {error}");
        self.link.send(FromVoice::Error { message: error });
    }

    fn heard(&mut self, pcm: &[u8]) {
        self.listener.sound(pcm);
        match self.vad.feed(pcm) {
            Some(Noticed::Started) => {
                self.stopped_at = None;
                self.they_started();
            }
            Some(Noticed::Stopped) => self.stopped_at = Some(Instant::now()),
            None => {}
        }
    }

    /// The other side started speaking: the assistant stops talking over them.
    fn they_started(&mut self) {
        if !self.their_turn {
            self.their_turn = true;
            self.spoke = true;
            self.opening = None;
            self.idle = None;
            self.ask_again = None;
            if !self.vad_speaking() {
                // Words before the detector: there may be no "stopped" for this turn.
                self.stopped_at = Some(Instant::now());
            }
        }
        if self.asking.is_some() && !self.ending {
            self.cut_off();
        }
    }

    fn vad_speaking(&self) -> bool {
        self.vad.speaking()
    }

    /// Stops the assistant's turn where it is.
    fn cut_off(&mut self) {
        let Some(a) = self.asking.take() else { return };
        if !a.done {
            self.link.send(FromVoice::Cancel { id: a.id });
        }
        if self.played && !a.said.trim().is_empty() {
            self.assistant_said(a.said);
        }
        self.sound.clear();
        self.played = false;
    }

    fn their_turn_ended(&mut self, said: String) {
        self.their_turn = false;
        self.stopped_at = None;
        self.words.clear();
        if said.is_empty() {
            self.wait_for_them();
            return;
        }
        self.quiet = 0;
        // Words that came all at once, with no sign before that they were speaking.
        if !self.ending {
            self.cut_off();
        }
        self.link.send(FromVoice::Said { who: Speaker::Peer, text: said.clone() });
        match self.messages.last_mut() {
            // They went on after a pause: one turn of theirs.
            Some(last) if last.role == "user" => {
                last.content.push(' ');
                last.content.push_str(&said);
            }
            _ => self.messages.push(Said { role: "user".into(), content: said }),
        }
        if !self.ending {
            self.ask();
        }
    }

    fn open_the_call(&mut self) {
        self.messages.push(Said { role: "user".into(), content: self.start.connected.clone() });
        self.ask();
    }

    /// Asks the model for the next words.
    fn ask(&mut self) {
        self.asked += 1;
        let id = self.asked;
        self.link.send(FromVoice::Ask { id, messages: self.messages.clone() });
        self.idle = None;
        self.asking = Some(Asking {
            id,
            pending: String::new(),
            said: String::new(),
            done: false,
            heard_at: Instant::now(),
            turn: self.voice.turn(),
            spoken: false,
        });
    }

    fn answer(&mut self, answer: ToVoice) {
        let Some(a) = &mut self.asking else { return };
        match answer {
            ToVoice::Text { id, text } if id == a.id => {
                a.heard_at = Instant::now();
                a.pending.push_str(&text);
                while let Some(words) = sentence(&mut a.pending) {
                    if !words.trim().is_empty() {
                        a.turn.say(&words);
                    }
                    a.said.push_str(&words);
                }
            }
            ToVoice::Done { id, hangup } if id == a.id => {
                a.done = true;
                let rest = std::mem::take(&mut a.pending);
                if !rest.trim().is_empty() {
                    a.turn.say(&rest);
                }
                a.said.push_str(&rest);
                if hangup {
                    self.ending = true;
                }
                if a.said.trim().is_empty() {
                    // Nothing to say.
                    self.asking = None;
                    self.turn_over();
                } else {
                    a.turn.end();
                }
            }
            ToVoice::Failed { id, message } if id == a.id => self.model_failed(message),
            _ => {}
        }
    }

    /// The model failed before saying anything: we would stay silent, and the other side
    /// cannot tell whether to speak again. Ask once more, unless they already did.
    fn model_failed(&mut self, message: String) {
        let Some(a) = self.asking.take() else { return };
        tracing::warn!("the model failed: {message}");
        if !a.done {
            self.link.send(FromVoice::Cancel { id: a.id });
        }
        if !a.said.trim().is_empty() {
            // Some of it was said: that is the turn.
            self.asking = Some(Asking { done: true, ..a });
            if let Some(a) = &self.asking {
                a.turn.end();
            }
            return;
        }
        let at = self.messages.len();
        let answered = self.messages.last().is_some_and(|m| m.role == "assistant");
        if self.asked_again_at == Some(at) || answered || self.ending {
            self.wait_for_them();
            return;
        }
        self.asked_again_at = Some(at);
        self.ask_again = Some(Instant::now() + ASK_AGAIN_AFTER);
    }

    /// Hands the line its next frame of the assistant's voice.
    fn play(&mut self) {
        let Some(a) = &self.asking else { return };
        let frames = if self.played { 1 } else { LEAD };
        for _ in 0..frames {
            if self.sound.len() < FRAME_BYTES && !(a.spoken && !self.sound.is_empty()) {
                break;
            }
            let mut frame: Vec<u8> = self.sound.drain(..FRAME_BYTES.min(self.sound.len())).collect();
            frame.resize(FRAME_BYTES, 0);
            self.link.sound(frame);
            self.played = true;
        }
        if a.done && a.spoken && self.sound.is_empty() {
            let a = self.asking.take().expect("asking");
            self.played = false;
            self.assistant_said(a.said);
            self.turn_over();
        }
    }

    fn assistant_said(&mut self, said: String) {
        let said = said.trim().to_string();
        if said.is_empty() {
            return;
        }
        self.link.send(FromVoice::Said { who: Speaker::Assistant, text: said.clone() });
        self.messages.push(Said { role: "assistant".into(), content: said });
    }

    /// The assistant's turn is over: the line is theirs.
    fn turn_over(&mut self) {
        if self.ending {
            self.hang_up = Some(Instant::now() + LAST_WORDS);
        } else {
            self.wait_for_them();
        }
    }

    fn wait_for_them(&mut self) {
        if !self.ending && self.asking.is_none() && !self.their_turn {
            self.idle = Some(Instant::now() + Duration::from_secs(self.start.quiet_seconds.max(1) as u64));
        }
    }

    /// Nobody has spoken for a while after the assistant's last words.
    fn line_is_quiet(&mut self) {
        if self.ending || self.asking.is_some() || self.their_turn {
            return;
        }
        if self.quiet >= self.start.quiet_times {
            self.ending = true;
            self.link.send(FromVoice::Hangup);
            return;
        }
        self.quiet += 1;
        self.messages.push(Said { role: "user".into(), content: self.start.quiet.clone() });
        self.ask();
    }
}

#[cfg(test)]
mod tests {
    use super::sentence;

    fn split(text: &str) -> Vec<String> {
        let mut text = text.to_string();
        let mut out = Vec::new();
        while let Some(s) = sentence(&mut text) {
            out.push(s);
        }
        out.push(text);
        out
    }

    #[test]
    fn words_go_to_the_voice_a_sentence_at_a_time() {
        assert_eq!(split("Hello. How are you? Fine"), ["Hello.", " How are you?", " Fine"]);
        assert_eq!(split("はい。金曜の19時ですね！少々"), ["はい。", "金曜の19時ですね！", "少々"]);
        // A full stop that may not end anything yet is kept until the next word comes.
        assert_eq!(split("It costs 3.5 dollars."), ["It costs 3.5 dollars."]);
        assert_eq!(split("Dr. Sato"), ["Dr.", " Sato"]);
    }
}
