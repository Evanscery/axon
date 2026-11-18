//! Phone calls. Two kinds of plugin share the work:
//!
//! * the line (`sip`) registers the user's phone account, rings, connects and hangs up.
//!   It owns every `call.*` name, keeps the record of each call, and turns a connected
//!   call into a stream of audio frames;
//! * a voice (`call-pipecat` on Windows, `call-android`) takes the stream and does the
//!   talking: it hears, asks the model of the role `call`, and speaks. It reports what was
//!   said with `call.note` and says whether it can take calls with `call.voice`.
//!
//! The user can listen in on a connected call and take it over: the line then opens a
//! second stream, [`STREAM_MONITOR`], which a device plugin (`audio-device` on desktops,
//! `call-android`) plays and, once the call is taken, feeds with the microphone.
//!
//! A call the model asks for waits for the user's confirmation, the way a mail draft
//! does: `call.place` records it, `call.dial` makes it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The audio of a connected call, stream id = call id. Both directions carry frames of
/// [`FRAME_BYTES`] bytes: 16-bit little-endian mono PCM at [`SAMPLE_RATE`], [`FRAME_MS`]
/// long. The line's end receives what the voice says and sends what the other party said;
/// the voice takes the far end when `call.started` arrives.
pub const STREAM_AUDIO: &str = "call.audio";
/// Telephone rate: what G.711 carries, so the line never resamples.
pub const SAMPLE_RATE: u32 = 8000;
pub const FRAME_MS: u32 = 20;
pub const FRAME_BYTES: usize = 320;

/// The user listening in, stream id = call id; frames as [`STREAM_AUDIO`]. The line's end
/// sends both sides of the call mixed, one frame every [`FRAME_MS`]; the listener's end
/// sends the microphone, which reaches the other party only once the call is taken. The
/// listener takes the far end when `call.state` shows the call `listening`, and lets go
/// of it to stop.
pub const STREAM_MONITOR: &str = "call.monitor";

/// Payload `LineState`: the account registered, lost its registration or was refused.
pub const TOPIC_LINE: &str = "call.line";
/// Payload `Call`: a call was recorded or changed state.
pub const TOPIC_STATE: &str = "call.state";
/// Payload `Call`: the call is connected and its audio stream is open.
pub const TOPIC_STARTED: &str = "call.started";
/// Payload `Item` (`kind = "call"`, `text` = what was said, `meta` = `Call`): a call that
/// reached the network is over, connected or not (busy, no answer, missed). The wake flow
/// decides whether the user hears about it.
pub const TOPIC_ENDED: &str = "call.ended";

/// `{}` → `Vec<LineState>`.
pub const LINES: &str = "call.lines";
/// `Place` → `Call`; model tool. Records a call to make; it is dialled when the user
/// confirms, or at once when the user asked for it themselves or allowed that.
pub const PLACE: &str = "call.place";
/// `Ref` → `Call`. The user's confirmation of a waiting call.
pub const DIAL: &str = "call.dial";
/// `Ref` → `Call`. Answers a ringing incoming call.
pub const ANSWER: &str = "call.answer";
/// `Ref` → `Call`. Ends a call in any state: drops a waiting one, declines a ringing one,
/// hangs up a connected one.
pub const HANGUP: &str = "call.hangup";
/// `List` → `Vec<Call>`, newest first; model tool.
pub const LIST: &str = "call.list";
/// `Ref` → `Record`; model tool.
pub const READ: &str = "call.read";
/// `Listen` → `Call`. The user starts or stops hearing a connected call on this device.
pub const LISTEN: &str = "call.listen";
/// `Ref` → `Call`. The user takes over a connected call: from now on the other party hears
/// the user's microphone, and the voice lets go of the call. Starts listening if needed.
/// The call's time limit no longer applies; it ends when either side hangs up.
pub const TAKE: &str = "call.take";
/// `Line` → `{}`. From the voice: one thing that was said.
pub const NOTE: &str = "call.note";
/// `Voice` → `{}`. From the voice: whether it can take calls now.
pub const VOICE: &str = "call.voice";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Someone called the user's number.
    #[default]
    In,
    /// The assistant calls someone.
    Out,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Recorded; waits for the user's confirmation.
    #[default]
    Waiting,
    /// Sent to the network, not ringing yet.
    Dialing,
    Ringing,
    /// Connected.
    Talking,
    Ended,
}

/// How a call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It was connected and one side hung up.
    Completed,
    /// Rang out.
    NoAnswer,
    Busy,
    /// The other party refused it.
    Declined,
    /// The user dropped it before it was dialled, or it was hung up while ringing.
    Cancelled,
    /// An incoming call nobody answered.
    Missed,
    /// The network or the account failed; `error` says how.
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Call {
    pub id: String,
    /// The line (plugin instance) it runs on.
    pub line: String,
    pub direction: Direction,
    /// The other party: a phone number or a SIP address.
    pub peer: String,
    /// The other party's display name, if the network sent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_name: Option<String>,
    pub state: State,
    /// What the assistant is to achieve in the call. Empty for an incoming call: the
    /// voice then answers for the user and takes a message.
    #[serde(default)]
    pub goal: String,
    /// The language to speak (BCP 47). Not the language of the app.
    #[serde(default)]
    pub language: String,
    /// Who asked for it: `ui`, or the model run.
    #[serde(default)]
    pub by: String,
    /// Recorded, connected and ended, in milliseconds since the Unix epoch.
    pub created: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The user hears the call on this device (stream [`STREAM_MONITOR`] is open).
    #[serde(default, skip_serializing_if = "is_false")]
    pub listening: bool,
    /// The user took the call over: the voice is out of it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub taken: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Listen {
    /// The call's id.
    pub call: String,
    /// Start (`true`) or stop listening.
    #[serde(default = "yes")]
    pub on: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Place {
    /// The phone number to call, with its area or country code, or a SIP address.
    pub number: String,
    /// What to achieve in the call and everything needed to do it: who is calling on
    /// whose behalf, the request, names, dates, what to do if it cannot be done. The
    /// voice in the call knows only this and the user's profile.
    pub goal: String,
    /// The language to speak in the call (`ja`, `zh-CN`, `en`…). Leave out to use the
    /// line's own language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Ref {
    /// The call's id.
    pub call: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct List {
    /// How many, newest first. Leave out for 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Only calls in this state, e.g. `waiting` for calls the user has not confirmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    /// The voice speaking for the user.
    #[default]
    Assistant,
    /// The other party.
    Peer,
}

/// One thing said in a call.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Line {
    pub call: String,
    pub who: Speaker,
    pub text: String,
    /// Milliseconds since the Unix epoch; the line sets it when left at 0.
    #[serde(default)]
    pub ts: i64,
}

/// A call and what was said in it. Kept on this device only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Record {
    pub call: Call,
    #[serde(default)]
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Voice {
    pub ready: bool,
    /// Why not, in the user's language, when `ready` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LineState {
    pub line: String,
    /// The account as others dial it, e.g. `sip:0501234567@example.net`.
    pub address: String,
    /// `off` (no account set), `connecting`, `online`, `offline`, `auth_failed`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Whether a voice is ready to take calls.
    #[serde(default)]
    pub voice: bool,
    /// Why no voice is ready, in the voice's own words, if it gave any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_error: Option<String>,
}
