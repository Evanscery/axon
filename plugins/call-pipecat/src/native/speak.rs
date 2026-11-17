//! Fish Audio's live speech: the assistant's words in, its voice out at the line's rate.
//! One connection speaks one turn: `stop` asks Fish for the rest of the sound, and its
//! `finish` says the turn has all been spoken. A cut-off turn just drops its connection.
//! The next turn's connection is opened ahead (Fish takes ~0.25 s to connect). The
//! protocol is the one of Pipecat's Fish service (pipecat 1.13, services/fish/tts.py).

use super::sound::{Down, VOICE_RATE};
use super::{connect, Ws};
use crate::wire::Speak as Settings;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

pub const URL: &str = "wss://api.fish.audio/v1/tts/live";
/// A connection opened ahead is not trusted to still be open after this long.
const SPARE_FOR: Duration = Duration::from_secs(45);

#[derive(Debug)]
pub enum Spoken {
    /// Sound at the line's rate.
    Sound(Vec<u8>),
    /// Everything asked for has been spoken.
    Finished,
    Failed(String),
}

enum Order {
    Say(String),
    End,
}

/// One turn's connection.
pub struct Turn {
    orders: mpsc::UnboundedSender<Order>,
    pub spoken: mpsc::UnboundedReceiver<Spoken>,
    task: JoinHandle<()>,
    opened: Instant,
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Turn {
    fn open(settings: Settings) -> Turn {
        let (orders, rx) = mpsc::unbounded_channel();
        let (tx, spoken) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            if let Err(e) = speak(settings, rx, tx.clone()).await {
                let _ = tx.send(Spoken::Failed(e));
            }
        });
        Turn { orders, spoken, task, opened: Instant::now() }
    }

    pub fn say(&self, text: &str) {
        let _ = self.orders.send(Order::Say(text.to_string()));
    }

    /// No more words in this turn.
    pub fn end(&self) {
        let _ = self.orders.send(Order::End);
    }
}

/// Hands out turns, keeping the next one's connection open.
pub struct Voice {
    settings: Settings,
    spare: Option<Turn>,
}

impl Voice {
    pub fn new(settings: Settings) -> Voice {
        let spare = Some(Turn::open(settings.clone()));
        Voice { settings, spare }
    }

    pub fn turn(&mut self) -> Turn {
        let turn = match self.spare.take() {
            Some(turn) if turn.opened.elapsed() < SPARE_FOR && !turn.task.is_finished() => turn,
            _ => Turn::open(self.settings.clone()),
        };
        self.spare = Some(Turn::open(self.settings.clone()));
        turn
    }
}

#[derive(Serialize)]
struct Prosody {
    speed: f32,
    volume: i32,
}

#[derive(Serialize)]
struct Request<'a> {
    text: &'a str,
    sample_rate: u32,
    latency: &'a str,
    format: &'a str,
    normalize: bool,
    prosody: Prosody,
    reference_id: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event<'a> {
    Start { request: Request<'a> },
    Text { text: &'a str },
    Flush,
    Stop,
}

#[derive(Deserialize)]
struct Received {
    event: String,
    #[serde(default)]
    audio: Option<serde_bytes::ByteBuf>,
    #[serde(default)]
    reason: Option<String>,
}

fn pack(event: &Event) -> Message {
    Message::binary(rmp_serde::to_vec_named(event).unwrap_or_default())
}

async fn open(settings: &Settings) -> Result<Ws, String> {
    let url = settings.url.clone().unwrap_or_else(|| URL.into());
    let mut headers = vec![("Authorization", format!("Bearer {}", settings.key))];
    if !settings.model.is_empty() {
        headers.push(("model", settings.model.clone()));
    }
    let mut ws = connect(&url, &headers).await?;
    let latency = if settings.latency.is_empty() { "balanced" } else { &settings.latency };
    let start = Event::Start {
        request: Request {
            text: "",
            sample_rate: VOICE_RATE as u32,
            latency,
            format: "pcm",
            normalize: true,
            prosody: Prosody { speed: 1.0, volume: 0 },
            reference_id: Some(settings.voice.as_str()).filter(|v| !v.is_empty()),
        },
    };
    ws.send(pack(&start)).await.map_err(|e| format!("Fish Audio: {e}"))?;
    Ok(ws)
}

async fn speak(
    settings: Settings,
    mut orders: mpsc::UnboundedReceiver<Order>,
    spoken: mpsc::UnboundedSender<Spoken>,
) -> Result<(), String> {
    let mut ws = open(&settings).await?;
    let mut down = Down::default();
    // Nothing asked yet: a connection that closed while it waited is opened again.
    let mut fresh = true;
    let mut ended = false;
    loop {
        tokio::select! {
            order = orders.recv() => {
                let events = match order {
                    None => {
                        let _ = ws.close(None).await;
                        return Ok(());
                    }
                    Some(Order::Say(text)) => vec![Event::Text { text: &text }, Event::Flush].into_iter().map(|e| pack(&e)).collect::<Vec<_>>(),
                    Some(Order::End) => {
                        ended = true;
                        vec![pack(&Event::Stop)]
                    }
                };
                for message in events {
                    if let Err(e) = ws.send(message.clone()).await {
                        if !fresh {
                            return Err(format!("Fish Audio: {e}"));
                        }
                        ws = open(&settings).await?;
                        ws.send(message).await.map_err(|e| format!("Fish Audio: {e}"))?;
                    }
                }
                fresh = false;
            }
            message = ws.next() => {
                let bytes = match message {
                    Some(Ok(Message::Binary(bytes))) => bytes,
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) if fresh => {
                        ws = open(&settings).await?;
                        continue;
                    }
                    Some(Ok(Message::Close(_))) | None if ended => {
                        let _ = spoken.send(Spoken::Finished);
                        return Ok(());
                    }
                    Some(Ok(Message::Close(frame))) => {
                        return Err(format!("Fish Audio closed the connection: {}", frame.map(|f| f.reason.to_string()).unwrap_or_default()));
                    }
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => return Err(format!("Fish Audio: {e}")),
                    None => return Err("Fish Audio closed the connection".into()),
                };
                let Ok(received) = rmp_serde::from_slice::<Received>(&bytes) else { continue };
                match received.event.as_str() {
                    "audio" => {
                        if let Some(audio) = received.audio {
                            let pcm = down.push(&audio);
                            if !pcm.is_empty() {
                                let _ = spoken.send(Spoken::Sound(pcm));
                            }
                        }
                    }
                    "finish" => {
                        if received.reason.as_deref() == Some("error") {
                            return Err("Fish Audio could not speak the words".into());
                        }
                        let _ = spoken.send(Spoken::Finished);
                        let _ = ws.close(None).await;
                        return Ok(());
                    }
                    _ => {}
                }
            }
        }
    }
}
