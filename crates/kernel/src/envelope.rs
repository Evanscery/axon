use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

pub const ENVELOPE_VERSION: u8 = 1;

/// The one event shape on the bus, over IPC and on a sidecar's stdio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    /// Envelope version.
    pub v: u8,
    /// ULID, so ids sort by creation time.
    pub id: String,
    /// Milliseconds since the Unix epoch.
    pub ts: i64,
    /// `domain.what`, e.g. `mail.received`, `wake.decided`.
    pub topic: String,
    /// Id of the plugin instance that emitted it.
    pub source: String,
    /// Id of the event or run this one follows from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corr: Option<String>,
    #[serde(default)]
    pub payload: Value,
}

impl Event {
    pub fn new(topic: impl Into<String>, source: impl Into<String>, payload: Value) -> Self {
        Event {
            v: ENVELOPE_VERSION,
            id: ulid::Ulid::new().to_string(),
            ts: now_ms(),
            topic: topic.into(),
            source: source.into(),
            corr: None,
            payload,
        }
    }

    pub fn following(mut self, corr: impl Into<String>) -> Self {
        self.corr = Some(corr.into());
        self
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A new unique id that sorts by creation time (ULID).
pub fn new_id() -> String {
    ulid::Ulid::new().to_string()
}
