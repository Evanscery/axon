//! What the plugin and the speech program say to each other, over one loopback TCP
//! connection the program opens. Every message is one byte of kind, four bytes of length
//! (big endian) and the body: sound in the format of the `call.audio` stream, or one JSON
//! object with a `type`. The program's end is sidecars/call-pipecat/axon_voice/link.py;
//! the engine built into the app (`native`) speaks the same messages over a pipe.

use axon_contracts::call::Speaker;
use serde::{Deserialize, Serialize};
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const AUDIO: u8 = 1;
pub const JSON: u8 = 2;
pub const MAX_BODY: usize = 1 << 20;
/// Of these messages. A program that says another number is not let in.
pub const VERSION: u32 = 1;

pub enum Frame {
    Audio(Vec<u8>),
    Json(FromVoice),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Said {
    pub role: String,
    pub content: String,
}

/// From the speech program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromVoice {
    /// First message: who it is.
    Hello { token: String, version: u32 },
    /// The pipeline is loaded: calls can start.
    Ready,
    /// The pipeline did not load: there will be no `ready`.
    Failed { message: String },
    /// The model's next words for this conversation, please.
    Ask { id: u64, messages: Vec<Said> },
    /// The answer to `id` is not wanted any more (the other side cut in).
    Cancel { id: u64 },
    /// A line of the call, as heard or as spoken.
    Said { who: Speaker, text: String },
    /// The conversation is over: end the call.
    Hangup,
    /// The call's pipeline broke.
    Error { message: String },
    /// Answer to `stop`.
    Stopped,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listen {
    pub key: String,
    pub languages: Vec<String>,
    /// Another address than the service's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Speak {
    pub key: String,
    pub voice: String,
    pub model: String,
    pub latency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub call: String,
    /// What the model is told about the call.
    pub system: String,
    /// What the model is shown when the call opens with nobody having spoken.
    pub connected: String,
    /// ... and when the line has been quiet for a while.
    pub quiet: String,
    /// A call we answered is ours to open.
    pub speaks_first: bool,
    pub first_wait: f32,
    pub quiet_seconds: u32,
    pub quiet_times: u32,
    pub stt: Listen,
    pub tts: Speak,
}

/// To the speech program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToVoice {
    Start(Box<Start>),
    /// More of the answer to `id`.
    Text { id: u64, text: String },
    /// The answer to `id` is complete; with `hangup`, the model ended the conversation.
    Done { id: u64, hangup: bool },
    Failed { id: u64, message: String },
    /// The call is over.
    Stop,
}

/// One message: its kind and body.
pub async fn read_raw<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<(u8, Vec<u8>)> {
    let kind = r.read_u8().await?;
    let length = r.read_u32().await? as usize;
    if length > MAX_BODY {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a message of {length} bytes")));
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body).await?;
    Ok((kind, body))
}

/// One message from the speech program.
pub async fn read<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Frame> {
    let (kind, body) = read_raw(r).await?;
    match kind {
        AUDIO => Ok(Frame::Audio(body)),
        JSON => serde_json::from_slice(&body)
            .map(Frame::Json)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        other => Err(io::Error::new(io::ErrorKind::InvalidData, format!("message kind {other}"))),
    }
}

async fn write<W: AsyncWrite + Unpin>(w: &mut W, kind: u8, body: &[u8]) -> io::Result<()> {
    let mut message = Vec::with_capacity(5 + body.len());
    message.push(kind);
    message.extend_from_slice(&(body.len() as u32).to_be_bytes());
    message.extend_from_slice(body);
    w.write_all(&message).await
}

pub async fn write_audio<W: AsyncWrite + Unpin>(w: &mut W, pcm: &[u8]) -> io::Result<()> {
    write(w, AUDIO, pcm).await
}

pub async fn write_json<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, message: &T) -> io::Result<()> {
    let body = serde_json::to_vec(message).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write(w, JSON, &body).await
}
