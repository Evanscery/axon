//! The plugin against a stand-in line and a stand-in sound system: a speaker and a
//! microphone at 16 kHz the test reads and speaks into. No real device is touched.

use axon_audio_device::sound::{Failure, In, Out, Sound};
use axon_audio_device::AudioDevice;
use axon_contracts::audio::{self, AudioState};
use axon_contracts::call::{self, Call, State};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{async_trait, Ctx, End, Kernel, Layer, Manifest, Plugin};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

const RATE: u32 = 16000;

/// Counts the devices open; dropping the handle closes one.
struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct Fake {
    speakers: Arc<AtomicUsize>,
    mics: Arc<AtomicUsize>,
    speakers_opened: AtomicUsize,
    played: Mutex<Option<Arc<Mutex<VecDeque<i16>>>>>,
    /// Ends the open speaker, as the system's call screen does.
    hang_up: Mutex<Option<oneshot::Sender<String>>>,
    mic: Mutex<Option<mpsc::Sender<Vec<i16>>>>,
    broken: AtomicBool,
}

impl Sound for Fake {
    fn output(&self, name: &str, call: &Call) -> Result<Out, Failure> {
        assert_eq!((name, call.id.as_str()), ("Headset", "c1"));
        if self.broken.load(Ordering::SeqCst) {
            return Err(Failure::Other("device in use".into()));
        }
        let (hang_up, ended) = oneshot::channel();
        *self.hang_up.lock().unwrap() = Some(hang_up);
        self.speakers.fetch_add(1, Ordering::SeqCst);
        self.speakers_opened.fetch_add(1, Ordering::SeqCst);
        let ring = Arc::new(Mutex::new(VecDeque::new()));
        *self.played.lock().unwrap() = Some(ring.clone());
        Ok(Out { rate: RATE, ring, ended, keep: Box::new(Open(self.speakers.clone())) })
    }

    fn input(&self, _: &str) -> Result<In, Failure> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(Failure::Permission);
        }
        self.mics.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel(64);
        *self.mic.lock().unwrap() = Some(tx);
        Ok(In { rate: RATE, rx, keep: Box::new(Open(self.mics.clone())) })
    }

    fn devices(&self) -> Result<(Vec<String>, Vec<String>), String> {
        Ok((vec!["Headset".into(), "Speakers".into()], vec!["Headset".into()]))
    }
}

impl Fake {
    /// Takes what the speaker has to play.
    fn played(&self) -> Vec<i16> {
        let ring = self.played.lock().unwrap().clone();
        ring.map(|r| r.lock().unwrap().drain(..).collect()).unwrap_or_default()
    }
}

/// The line: opens a call's sound for the listener and shows the call's state.
#[derive(Clone, Default)]
struct Line {
    ctx: Arc<Mutex<Option<Ctx>>>,
}

#[async_trait]
impl Plugin for Line {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "sip".into(),
            version: "0".into(),
            emits: vec![call::TOPIC_STATE.into()],
            streams: vec![call::STREAM_MONITOR.into()],
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> axon_kernel::Result<()> {
        *self.ctx.lock().unwrap() = Some(ctx);
        Ok(())
    }
}

fn a_call(listening: bool, taken: bool) -> Call {
    Call { id: "c1".into(), line: "sip".into(), state: State::Talking, listening, taken, ..Default::default() }
}

impl Line {
    fn ctx(&self) -> Ctx {
        self.ctx.lock().unwrap().clone().unwrap()
    }

    fn show(&self, call: Call) {
        self.ctx().emit(call::TOPIC_STATE, serde_json::to_value(call).unwrap()).unwrap();
    }

    fn listen(&self) -> End {
        let end = self.ctx().open_stream(call::STREAM_MONITOR, "c1", 64).unwrap();
        self.show(a_call(true, false));
        end
    }
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    for _ in 0..300 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

fn frame(sample: i16) -> Vec<u8> {
    (0..call::FRAME_BYTES / 2).flat_map(|_| sample.to_le_bytes()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_is_played_and_the_microphone_is_opened_only_once_it_is_taken() {
    let fake = Arc::new(Fake::default());
    let line = Line::default();
    let (f, l) = (fake.clone(), line.clone());
    let k = Kernel::builder()
        .plugin(move || l.clone())
        .plugin(move || AudioDevice::with(f.clone()))
        .build()
        .unwrap();
    let text = "[[entry]]\nid = \"sip\"\nname = \"sip\"\n\n[[entry]]\nid = \"audio\"\nname = \"audio-device\"\n[entry.config]\noutput = \"Headset\"\ninput = \"Headset\"\n";
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, text).unwrap()]).await.unwrap();
    for r in &reports {
        assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
    }
    let state: AudioState = serde_json::from_value(k.invoke(audio::STATE, serde_json::json!({}), "ui").await.unwrap()).unwrap();
    assert!(state.available && state.error.is_none());
    assert_eq!(state.outputs, ["Headset", "Speakers"]);

    // A call shown without listening is left alone.
    line.show(a_call(false, false));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(fake.speakers.load(Ordering::SeqCst), 0);

    // Listening: telephone sound is played at the speaker's rate.
    let mut end = line.listen();
    until("the speaker is open", || fake.speakers.load(Ordering::SeqCst) == 1).await;
    // A real speaker takes sound as it comes; this one is drained after each frame.
    let mut played = Vec::new();
    for n in 1..=20 {
        end.tx.send(frame(1000)).await.unwrap();
        until("the sound is played", || {
            played.extend(fake.played());
            played.len() >= n * 320
        })
        .await;
    }
    assert!(played.len() < 20 * 320 + 100, "16 kHz from 8 kHz: {} samples", played.len());
    let steady = &played[200..];
    assert!(steady.iter().all(|s| (*s - 1000).abs() < 60), "the tone comes through");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(fake.mics.load(Ordering::SeqCst), 0, "no microphone while only listening");

    // Taken over: the microphone's sound reaches the line in telephone frames.
    line.show(a_call(true, true));
    until("the microphone is open", || fake.mics.load(Ordering::SeqCst) == 1).await;
    let mic = fake.mic.lock().unwrap().clone().unwrap();
    for _ in 0..30 {
        mic.send(vec![-2000; 333]).await.unwrap();
    }
    let mut got = Vec::new();
    while got.len() < 20 {
        let f = tokio::time::timeout(Duration::from_secs(5), end.rx.recv()).await.unwrap().unwrap();
        assert_eq!(f.len(), call::FRAME_BYTES);
        got.push(f);
    }
    let late: Vec<i16> = got[5..].iter().flat_map(|f| f.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]))).collect();
    assert!(late.iter().all(|s| (*s + 2000).abs() < 60), "the user's voice comes through");

    // The line lets go: both devices close. Listening again opens the speaker again.
    drop(end);
    until("the devices close", || fake.speakers.load(Ordering::SeqCst) == 0 && fake.mics.load(Ordering::SeqCst) == 0).await;
    let mut end = line.listen();
    until("the speaker is open again", || fake.speakers_opened.load(Ordering::SeqCst) == 2).await;

    // The speaker ends by itself (the call screen's red button): the plugin lets go.
    let _ = fake.hang_up.lock().unwrap().take().unwrap().send("ended on the call screen".into());
    let gone = tokio::time::timeout(Duration::from_secs(5), async { while end.rx.recv().await.is_some() {} }).await;
    assert!(gone.is_ok(), "the line sees nobody listening");
    until("the speaker closes", || fake.speakers.load(Ordering::SeqCst) == 0).await;

    // A speaker that cannot be opened: the plugin lets go of the sound and says why.
    fake.broken.store(true, Ordering::SeqCst);
    let mut end = line.listen();
    let gone = tokio::time::timeout(Duration::from_secs(5), async { while end.rx.recv().await.is_some() {} }).await;
    assert!(gone.is_ok(), "the line sees nobody listening");
    let state: AudioState = serde_json::from_value(k.invoke(audio::STATE, serde_json::json!({}), "ui").await.unwrap()).unwrap();
    assert_eq!(state.error.as_deref(), Some("The speaker could not be used: device in use"));

    // A microphone the user has not allowed: they are told to allow it.
    fake.broken.store(false, Ordering::SeqCst);
    let _end = line.listen();
    until("the speaker is open", || fake.speakers.load(Ordering::SeqCst) == 1).await;
    fake.broken.store(true, Ordering::SeqCst);
    line.show(a_call(true, true));
    // The speaker counts as open a moment before the last call's error is cleared: wait
    // for the microphone's.
    let mut said = None;
    for _ in 0..300 {
        let state: AudioState = serde_json::from_value(k.invoke(audio::STATE, serde_json::json!({}), "ui").await.unwrap()).unwrap();
        said = state.error;
        if said.as_deref().is_some_and(|s| !s.starts_with("The speaker")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(said.as_deref(), Some("Allow Axon to use the microphone, then take the call over again."));
    k.stop().await;
}
