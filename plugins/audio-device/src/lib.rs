//! The user's speaker and microphone, for phone calls they listen in on.
//!
//! When `call.state` shows a call `listening`, the plugin takes the far end of its
//! `call.monitor` stream and plays it; when the call is `taken`, it opens the microphone
//! and sends the user's voice into the stream. Letting go of the stream stops listening:
//! a device that fails does that, and the line sees it.
//!
//! The sound system is behind [`Sound`]: cpal on desktops, the phone's own on Android
//! (given by the app shell, see [`sound::provide`]), a stand-in in tests.

#[cfg(any(windows, target_os = "macos"))]
mod device;
pub mod sound;

use audio_codec::BoxedResampler;
use axon_contracts::audio::{self, AudioState};
use axon_contracts::call::{self, Call, State, FRAME_BYTES, SAMPLE_RATE};
use axon_kernel::capability::FnCapability;
use axon_kernel::{async_trait, Ctx, End, Manifest, Plugin, Result, Value};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sound::{Failure, In, Out, Sound};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use tokio::task::JoinHandle;

const FRAME_SAMPLES: usize = FRAME_BYTES / 2;

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AudioConfig {
    /// The speaker calls are played on. Empty: the system's default.
    pub output: String,
    /// The microphone used when you take a call over. Empty: the system's default.
    pub input: String,
}

struct Inner {
    ctx: Ctx,
    cfg: AudioConfig,
    sound: Arc<dyn Sound>,
    /// What went wrong last, for `audio.state`.
    error: Mutex<Option<String>>,
}

impl Inner {
    fn failed(&self, key: &str, failure: Failure) {
        let text = match failure {
            Failure::Permission => self.ctx.i18n.t("audio-permission", &[]),
            Failure::Other(error) => self.ctx.i18n.t(key, &[("error", error.into())]),
        };
        tracing::warn!("{key}: {text}");
        *self.error.lock().unwrap() = Some(text);
    }

    fn state(&self) -> AudioState {
        match self.sound.devices() {
            Ok((outputs, inputs)) => AudioState {
                available: !outputs.is_empty(),
                error: self.error.lock().unwrap().clone(),
                outputs,
                inputs,
            },
            Err(_) => AudioState {
                available: false,
                error: Some(self.ctx.i18n.t("audio-none", &[])),
                ..Default::default()
            },
        }
    }

    async fn open<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&dyn Sound, &AudioConfig) -> std::result::Result<T, Failure> + Send + 'static,
    ) -> std::result::Result<T, Failure> {
        let me = self.clone();
        tokio::task::spawn_blocking(move || f(me.sound.as_ref(), &me.cfg))
            .await
            .map_err(|e| Failure::Other(e.to_string()))?
    }

    /// Plays one call, and sends the microphone once it is taken.
    async fn session(self: Arc<Self>, call: Call, mut end: End, mut taken: watch::Receiver<bool>) {
        let out = match self.open(move |s, c| s.output(&c.output, &call)).await {
            Ok(out) => out,
            // Letting go of the stream tells the line nobody is listening.
            Err(e) => return self.failed("audio-no-speaker", e),
        };
        *self.error.lock().unwrap() = None;
        let mut speaker = Speaker::new(out);
        let mut mic: Option<Mic> = None;
        let mut want_mic = *taken.borrow_and_update();
        loop {
            if want_mic && mic.is_none() {
                want_mic = false;
                match self.open(|s, c| s.input(&c.input)).await {
                    Ok(input) => mic = Some(Mic::new(input)),
                    // The user still hears the call, and can hang up.
                    Err(e) => self.failed("audio-no-microphone", e),
                }
            }
            tokio::select! {
                frame = end.rx.recv() => match frame {
                    Some(frame) => speaker.play(&frame),
                    None => break,
                },
                // Letting go of the stream tells the line nobody is listening any more.
                why = &mut speaker.out.ended => {
                    if let Ok(why) = why {
                        self.failed("audio-no-speaker", Failure::Other(why));
                    }
                    break;
                },
                changed = taken.changed() => match changed {
                    Ok(()) => want_mic = *taken.borrow_and_update(),
                    // The plugin is stopping.
                    Err(_) => break,
                },
                frames = heard(&mut mic) => match frames {
                    Some(frames) => {
                        for frame in frames {
                            // The line is behind: this frame is lost.
                            let _ = end.tx.try_send(frame);
                        }
                    }
                    None => {
                        mic = None;
                        self.failed("audio-no-microphone", Failure::Other("it stopped".into()));
                    }
                },
            }
        }
    }
}

/// A speaker fed with telephone sound.
struct Speaker {
    out: Out,
    up: Option<BoxedResampler>,
}

impl Speaker {
    fn new(out: Out) -> Speaker {
        let up = (out.rate != SAMPLE_RATE)
            .then(|| BoxedResampler::new(SAMPLE_RATE as usize, out.rate as usize).ok())
            .flatten();
        Speaker { out, up }
    }

    fn play(&mut self, frame: &[u8]) {
        let samples: Vec<i16> = frame.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let samples = match &mut self.up {
            Some(up) => up.resample(&samples),
            None => samples,
        };
        let rate = self.out.rate as usize;
        let mut ring = self.out.ring.lock().unwrap();
        ring.extend(samples);
        // More than 200 ms waiting: the speaker fell behind; catch up to 60 ms.
        if ring.len() > rate / 5 {
            let extra = ring.len() - rate * 3 / 50;
            ring.drain(..extra);
        }
    }
}

/// A microphone giving telephone frames.
struct Mic {
    input: In,
    down: Option<BoxedResampler>,
    waiting: Vec<i16>,
}

impl Mic {
    fn new(input: In) -> Mic {
        let down = (input.rate != SAMPLE_RATE)
            .then(|| BoxedResampler::new(input.rate as usize, SAMPLE_RATE as usize).ok())
            .flatten();
        Mic { input, down, waiting: Vec::new() }
    }

    /// The frames in a piece of recorded sound.
    fn frames(&mut self, piece: Vec<i16>) -> Vec<Vec<u8>> {
        let piece = match &mut self.down {
            Some(down) => down.resample(&piece),
            None => piece,
        };
        self.waiting.extend(piece);
        let whole = self.waiting.len() / FRAME_SAMPLES * FRAME_SAMPLES;
        self.waiting
            .drain(..whole)
            .collect::<Vec<_>>()
            .chunks(FRAME_SAMPLES)
            .map(|f| f.iter().flat_map(|s| s.to_le_bytes()).collect())
            .collect()
    }
}

/// The next frames from the microphone; never, without one; `None` when it stopped.
async fn heard(mic: &mut Option<Mic>) -> Option<Vec<Vec<u8>>> {
    match mic {
        Some(mic) => {
            let piece = mic.input.rx.recv().await?;
            Some(mic.frames(piece))
        }
        None => std::future::pending().await,
    }
}

/// Follows the calls: a session for each one the user listens to.
async fn follow(inner: Arc<Inner>) {
    let mut states = inner.ctx.subscribe(call::TOPIC_STATE);
    let mut sessions: HashMap<String, watch::Sender<bool>> = HashMap::new();
    while let Some(event) = states.recv().await {
        let Ok(call) = serde_json::from_value::<Call>(event.payload.clone()) else { continue };
        sessions.retain(|_, taken| !taken.is_closed());
        // A fresh stream (listening started, or started again) gets a session of its own.
        let fresh = (call.listening && call.state == State::Talking)
            .then(|| inner.ctx.take_stream(call::STREAM_MONITOR, &call.id))
            .flatten();
        if let Some(end) = fresh {
            let (taken, taken_rx) = watch::channel(call.taken);
            sessions.insert(call.id.clone(), taken);
            tokio::spawn(inner.clone().session(call.clone(), end, taken_rx));
        } else if let Some(taken) = sessions.get(&call.id) {
            taken.send_replace(call.taken);
        }
    }
}

#[derive(Clone)]
pub struct AudioDevice {
    sound: Arc<dyn Sound>,
    task: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl Default for AudioDevice {
    fn default() -> Self {
        AudioDevice::with(sound::platform())
    }
}

impl AudioDevice {
    pub fn with(sound: Arc<dyn Sound>) -> Self {
        AudioDevice { sound, task: Default::default() }
    }
}

#[async_trait]
impl Plugin for AudioDevice {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "audio-device".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: vec![audio::STATE.into()],
            config_schema: serde_json::to_value(schemars::schema_for!(AudioConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        ctx.i18n.load(
            "audio",
            &[
                ("en", include_str!("../../../locales/en/audio.ftl")),
                ("zh-CN", include_str!("../../../locales/zh-CN/audio.ftl")),
                ("ja", include_str!("../../../locales/ja/audio.ftl")),
            ],
        )?;
        let inner = Arc::new(Inner { cfg: ctx.config_as()?, ctx: ctx.clone(), sound: self.sound.clone(), error: Mutex::new(None) });
        let i = inner.clone();
        ctx.provide(FnCapability::new(
            audio::STATE,
            "Whether this device can play a call to the user, and its speakers and microphones.",
            move |_: Value, _cx| {
                let i = i.clone();
                async move {
                    let state = tokio::task::spawn_blocking(move || i.state()).await.map_err(axon_kernel::Error::plugin)?;
                    Ok(serde_json::to_value(state)?)
                }
            },
        ))?;
        *self.task.lock().unwrap() = Some(tokio::spawn(follow(inner)));
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        if let Some(task) = self.task.lock().unwrap().take() {
            task.abort();
        }
        Ok(())
    }
}
