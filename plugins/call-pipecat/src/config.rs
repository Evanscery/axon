use axon_kernel::Secret;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct VoiceConfig {
    /// Soniox key: turns what the other side says into text.
    #[schemars(extend("x-level" = "basic"))]
    pub listen_key: Secret,
    /// Fish Audio key: speaks the assistant's words.
    #[schemars(extend("x-level" = "basic"))]
    pub speak_key: Secret,
    /// The voice to speak with: a Fish Audio voice id. Empty: Fish Audio's own default.
    #[schemars(extend("x-level" = "basic"))]
    pub voice: String,
    /// Whose assistant this is, the way it is said on the phone ("Mio Tanaka").
    #[schemars(extend("x-level" = "basic"))]
    pub on_behalf_of: String,
    /// Say at the start of every call that an AI assistant is speaking.
    #[schemars(extend("x-level" = "basic"))]
    pub announce: bool,
    /// Anything else the assistant should keep to on the phone.
    #[schemars(extend("x-level" = "advanced"))]
    pub instructions: String,
    /// Let the assistant use what it remembers about the user in calls.
    #[schemars(extend("x-level" = "advanced"))]
    pub share_profile: bool,
    /// Fish Audio model.
    #[schemars(extend("x-level" = "advanced"))]
    pub voice_model: String,
    /// Fish Audio latency mode: `balanced` starts speaking sooner than `normal`.
    #[schemars(extend("x-level" = "advanced"))]
    pub latency: String,
    /// Another address for Soniox's real-time service (a relay of your own).
    #[schemars(extend("x-level" = "advanced"))]
    pub listen_url: String,
    /// Another address for Fish Audio's live speech service.
    #[schemars(extend("x-level" = "advanced"))]
    pub speak_url: String,
    /// Longest answer in one turn, in tokens.
    #[schemars(extend("x-level" = "advanced"))]
    pub reply_tokens: u32,
    /// After picking up a call it placed, how long the assistant waits for the other
    /// side to speak first, in seconds.
    #[schemars(extend("x-level" = "advanced"))]
    pub first_wait_seconds: f32,
    /// Seconds of nobody speaking before the assistant speaks into the quiet.
    #[schemars(extend("x-level" = "advanced"))]
    pub quiet_seconds: u32,
    /// How often it does that in a row before it ends the call.
    #[schemars(extend("x-level" = "advanced"))]
    pub quiet_times: u32,
    /// What does the speaking: `program`, the speech program beside the app (Pipecat;
    /// desktops), or `native`, the engine built into the app (the only one on phones).
    #[schemars(extend("x-level" = "advanced"))]
    pub engine: String,
    /// Start the speech program. Off when it is started by hand, for development.
    #[schemars(extend("x-level" = "advanced"))]
    pub start: bool,
    /// Folder the speech program is unpacked to and keeps its environment in. Set by
    /// the app.
    #[schemars(extend("x-level" = "advanced"))]
    pub dir: String,
    /// The `uv` program that runs it. Empty: the one on the path.
    #[schemars(extend("x-level" = "advanced"))]
    pub uv: String,
    /// Another command to start the speech program with, run in `dir`; `{port}` is
    /// replaced.
    #[schemars(extend("x-level" = "advanced"))]
    pub command: Vec<String>,
    /// Loopback port the speech program connects to. 0: any free one.
    #[schemars(extend("x-level" = "advanced"))]
    pub port: u16,
    /// What the speech program has to say to be let in. Empty: new at every start.
    #[schemars(extend("x-level" = "advanced"))]
    pub token: String,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        VoiceConfig {
            listen_key: Secret,
            speak_key: Secret,
            voice: String::new(),
            on_behalf_of: String::new(),
            announce: true,
            instructions: String::new(),
            share_profile: true,
            voice_model: "s2.1-pro".into(),
            latency: "balanced".into(),
            listen_url: String::new(),
            speak_url: String::new(),
            reply_tokens: 300,
            first_wait_seconds: 3.0,
            quiet_seconds: 8,
            quiet_times: 2,
            engine: if cfg!(target_os = "android") { "native" } else { "program" }.into(),
            start: true,
            dir: String::new(),
            uv: String::new(),
            command: Vec::new(),
            port: 0,
            token: String::new(),
        }
    }
}
