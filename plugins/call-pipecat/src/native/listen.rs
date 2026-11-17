//! Soniox's real-time speech recognition: the other side's sound in, their words out,
//! and the end of each of their turns (Soniox's endpoint detection). The protocol is the
//! one of Pipecat's Soniox service (pipecat 1.13, services/soniox/stt.py).

use super::{connect, Ws};
use crate::wire::Listen as Settings;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use std::collections::VecDeque;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

pub const URL: &str = "wss://stt-rt.soniox.com/transcribe-websocket";
pub const MODEL: &str = "stt-rt-v5";
/// Soniox ends a turn at most this long after the speech.
const MAX_ENDPOINT_DELAY_MS: u32 = 1000;
/// Of the other side's sound, kept while Soniox connects.
const EARLY_FRAMES: usize = 150;

#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// Words of a turn still going on: all of them so far.
    Words(String),
    /// The turn is over; what was said in it.
    Turn(String),
    /// Soniox cannot be used.
    Failed(String),
}

enum Order {
    Sound(Vec<u8>),
    Finalize,
}

pub struct Listener {
    orders: mpsc::UnboundedSender<Order>,
    pub heard: mpsc::UnboundedReceiver<Heard>,
    task: JoinHandle<()>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Listener {
    /// Connects in the background; sound given meanwhile is kept (the last 3 s).
    pub fn open(settings: Settings) -> Listener {
        let (orders, rx) = mpsc::unbounded_channel();
        let (tx, heard) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            if let Err(e) = listen(settings, rx, tx.clone()).await {
                let _ = tx.send(Heard::Failed(e));
            }
        });
        Listener { orders, heard, task }
    }

    pub fn sound(&self, pcm: &[u8]) {
        let _ = self.orders.send(Order::Sound(pcm.to_vec()));
    }

    /// Asks Soniox to end the turn now (it answers with the turn's last words).
    pub fn finalize(&self) {
        let _ = self.orders.send(Order::Finalize);
    }
}

/// Soniox takes plain language codes: `zh-CN` is `zh`.
fn hints(languages: &[String]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for code in languages {
        let plain = code.split('-').next().unwrap_or(code).to_ascii_lowercase();
        if !plain.is_empty() && !found.contains(&plain) {
            found.push(plain);
        }
    }
    found
}

#[derive(Deserialize)]
struct Token {
    text: String,
    #[serde(default)]
    is_final: bool,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    tokens: Vec<Token>,
    #[serde(default)]
    error_code: Option<serde_json::Value>,
    #[serde(default)]
    error_message: Option<String>,
    #[serde(default)]
    finished: bool,
}

/// `<end>` is Soniox's end of a turn; `<fin>` its answer to a finalize.
fn ends(token: &Token) -> bool {
    token.text == "<end>" || token.text == "<fin>"
}

async fn listen(
    settings: Settings,
    mut orders: mpsc::UnboundedReceiver<Order>,
    heard: mpsc::UnboundedSender<Heard>,
) -> Result<(), String> {
    let url = settings.url.clone().unwrap_or_else(|| URL.into());
    let headers = [("Authorization", format!("Bearer {}", settings.key))];
    let connecting = connect(&url, &headers);
    tokio::pin!(connecting);
    // The other side's sound while connecting, and orders given meanwhile.
    let mut early: VecDeque<Vec<u8>> = VecDeque::new();
    let mut finalize = false;
    let mut ws: Ws = loop {
        tokio::select! {
            ws = &mut connecting => break ws?,
            order = orders.recv() => match order {
                None => return Ok(()),
                Some(Order::Sound(pcm)) => {
                    early.push_back(pcm);
                    if early.len() > EARLY_FRAMES {
                        early.pop_front();
                    }
                }
                Some(Order::Finalize) => finalize = true,
            },
        }
    };
    let config = json!({
        "api_key": settings.key,
        "model": MODEL,
        "audio_format": "pcm_s16le",
        "sample_rate": super::sound::LINE_RATE,
        "num_channels": 1,
        "language_hints": hints(&settings.languages),
        "enable_endpoint_detection": true,
        "max_endpoint_delay_ms": MAX_ENDPOINT_DELAY_MS,
    });
    let send = |e: tokio_tungstenite::tungstenite::Error| format!("Soniox: {e}");
    ws.send(Message::text(config.to_string())).await.map_err(send)?;
    for pcm in early {
        ws.send(Message::binary(pcm)).await.map_err(send)?;
    }
    if finalize {
        ws.send(Message::text(r#"{"type": "finalize"}"#)).await.map_err(send)?;
    }

    // The turn's final words (sent at its end), and what was last reported.
    let mut done = String::new();
    let mut reported = String::new();
    loop {
        tokio::select! {
            order = orders.recv() => match order {
                None => {
                    let _ = ws.close(None).await;
                    return Ok(());
                }
                Some(Order::Sound(pcm)) => ws.send(Message::binary(pcm)).await.map_err(send)?,
                Some(Order::Finalize) => ws.send(Message::text(r#"{"type": "finalize"}"#)).await.map_err(send)?,
            },
            message = ws.next() => {
                let text = match message {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Close(frame))) => {
                        return Err(format!("Soniox closed the connection: {}", frame.map(|f| f.reason.to_string()).unwrap_or_default()));
                    }
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => return Err(format!("Soniox: {e}")),
                    None => return Err("Soniox closed the connection".into()),
                };
                let Ok(answer) = serde_json::from_str::<Answer>(&text) else { continue };
                let mut pending = String::new();
                for token in &answer.tokens {
                    if ends(token) {
                        if token.is_final {
                            let said = std::mem::take(&mut done);
                            reported.clear();
                            let _ = heard.send(Heard::Turn(said.trim().to_string()));
                        }
                    } else if token.is_final {
                        done.push_str(&token.text);
                    } else {
                        pending.push_str(&token.text);
                    }
                }
                let words = format!("{done}{pending}");
                if !words.trim().is_empty() && words != reported {
                    reported = words.clone();
                    let _ = heard.send(Heard::Words(words));
                }
                if answer.error_code.is_some() || answer.error_message.is_some() {
                    let code = answer.error_code.map(|c| c.to_string()).unwrap_or_default();
                    return Err(format!("Soniox: {code} {}", answer.error_message.unwrap_or_default()).trim().to_string());
                }
                if answer.finished {
                    if !done.trim().is_empty() {
                        let _ = heard.send(Heard::Turn(done.trim().to_string()));
                    }
                    return Err("Soniox ended the session".into());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_given_as_plain_codes_once() {
        let given = ["zh-CN", "ja", "en", "zh-TW", "EN-us"].map(String::from);
        assert_eq!(hints(&given), ["zh", "ja", "en"]);
    }
}
