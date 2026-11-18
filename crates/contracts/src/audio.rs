//! The user's own speaker and microphone, for hearing a call and taking it over (the
//! sound itself is the stream `call.monitor`, see [`crate::call`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `{}` → `AudioState`.
pub const STATE: &str = "audio.state";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioState {
    /// This device can play a call and record the user.
    pub available: bool,
    /// What went wrong last, in the user's language: the speaker or the microphone could
    /// not be used, or this system has no sound support.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Names of the speakers and microphones there are, for the settings.
    #[serde(default)]
    pub outputs: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<String>,
}
