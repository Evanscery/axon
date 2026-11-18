//! What the plugin needs of a sound system: a speaker it can fill and a microphone it can
//! read, each at the device's own rate. The plugin converts to and from telephone sound.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// A speaker that is playing. It takes mono samples at `rate` from `ring` as it needs
/// them, and plays silence when there are none. Dropping it stops the speaker.
pub struct Out {
    pub rate: u32,
    pub ring: Arc<Mutex<VecDeque<i16>>>,
    pub keep: Box<dyn Send>,
}

/// A microphone that is recording: mono samples at `rate`, in pieces of any length.
/// Dropping it stops the microphone.
pub struct In {
    pub rate: u32,
    pub rx: mpsc::Receiver<Vec<i16>>,
    pub keep: Box<dyn Send>,
}

pub trait Sound: Send + Sync + 'static {
    /// Opens the speaker of that name, or the system's default for an empty name or one
    /// that is not there any more. May block for a moment.
    fn output(&self, name: &str) -> Result<Out, String>;
    /// Opens the microphone, the same way.
    fn input(&self, name: &str) -> Result<In, String>;
    /// `(speakers, microphones)`.
    fn devices(&self) -> Result<(Vec<String>, Vec<String>), String>;
}

/// A system the app has no sound support for.
pub struct NoSound;

impl Sound for NoSound {
    fn output(&self, _: &str) -> Result<Out, String> {
        Err(String::new())
    }
    fn input(&self, _: &str) -> Result<In, String> {
        Err(String::new())
    }
    fn devices(&self) -> Result<(Vec<String>, Vec<String>), String> {
        Err(String::new())
    }
}

/// The sound system of this platform.
pub fn platform() -> Arc<dyn Sound> {
    #[cfg(any(windows, target_os = "macos"))]
    return Arc::new(crate::device::Cpal);
    #[cfg(not(any(windows, target_os = "macos")))]
    return Arc::new(NoSound);
}
