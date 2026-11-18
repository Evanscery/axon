//! What the plugin needs of a sound system: a speaker it can fill and a microphone it can
//! read, each at the device's own rate. The plugin converts to and from telephone sound.

use axon_contracts::call::Call;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::{mpsc, oneshot};

/// A speaker that is playing. It takes mono samples at `rate` from `ring` as it needs
/// them, and plays silence when there are none. Dropping it stops the speaker.
pub struct Out {
    pub rate: u32,
    pub ring: Arc<Mutex<VecDeque<i16>>>,
    /// Says why, when the speaker stops by itself (unplugged, or the call ended from
    /// the system's call screen).
    pub ended: oneshot::Receiver<String>,
    pub keep: Box<dyn Send>,
}

/// A microphone that is recording: mono samples at `rate`, in pieces of any length; `rx`
/// ends when it stops by itself. Dropping it stops the microphone.
pub struct In {
    pub rate: u32,
    pub rx: mpsc::Receiver<Vec<i16>>,
    pub keep: Box<dyn Send>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The user has not allowed the app to use it; the system was asked to ask them.
    Permission,
    Other(String),
}

impl From<String> for Failure {
    fn from(s: String) -> Self {
        Failure::Other(s)
    }
}

pub trait Sound: Send + Sync + 'static {
    /// Opens the speaker of that name, or the system's default for an empty name or one
    /// that is not there any more, to play `call`. May block for a moment.
    fn output(&self, name: &str, call: &Call) -> Result<Out, Failure>;
    /// Opens the microphone, the same way.
    fn input(&self, name: &str) -> Result<In, Failure>;
    /// `(speakers, microphones)`; `Err` where there is no sound support.
    fn devices(&self) -> Result<(Vec<String>, Vec<String>), String>;
}

/// A system the app has no sound support for.
pub struct NoSound;

impl Sound for NoSound {
    fn output(&self, _: &str, _: &Call) -> Result<Out, Failure> {
        Err(Failure::Other(String::new()))
    }
    fn input(&self, _: &str) -> Result<In, Failure> {
        Err(Failure::Other(String::new()))
    }
    fn devices(&self) -> Result<(Vec<String>, Vec<String>), String> {
        Err(String::new())
    }
}

static GIVEN: OnceLock<Arc<dyn Sound>> = OnceLock::new();

/// The app shell's own sound system, where it has one (Android's comes from the shell's
/// Java side). Called once, before the plugin starts.
pub fn provide(sound: Arc<dyn Sound>) {
    let _ = GIVEN.set(sound);
}

/// The sound system of this platform.
pub fn platform() -> Arc<dyn Sound> {
    if let Some(sound) = GIVEN.get() {
        return sound.clone();
    }
    #[cfg(any(windows, target_os = "macos"))]
    return Arc::new(crate::device::Cpal);
    #[cfg(not(any(windows, target_os = "macos")))]
    return Arc::new(NoSound);
}
