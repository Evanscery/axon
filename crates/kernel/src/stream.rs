//! Byte streams between two plugins, for what does not fit in a JSON event: the audio of
//! a call. The plugin that owns a stream name opens a stream under an id and keeps one
//! end; one other plugin takes the far end. Frames are opaque to the kernel: the contract
//! module that names the stream says what a frame holds.

use crate::error::{Error, Result};
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::mpsc;

/// One end of a stream. `tx` sends to the other end, `rx` receives from it; either side
/// dropping its end closes the stream for both.
pub struct End {
    pub tx: mpsc::Sender<Vec<u8>>,
    pub rx: mpsc::Receiver<Vec<u8>>,
}

/// Far ends that nobody has taken yet, by `<name>:<id>`.
#[derive(Default)]
pub struct Streams(Mutex<HashMap<String, End>>);

fn key(name: &str, id: &str) -> String {
    format!("{name}:{id}")
}

impl Streams {
    /// `capacity` frames may wait in each direction; a sender that must not block uses
    /// `try_send` and drops the frame when the other end is behind.
    pub(crate) fn open(&self, name: &str, id: &str, capacity: usize) -> Result<End> {
        let mut waiting = self.0.lock().unwrap();
        // Ends whose owner is gone and that nobody took.
        waiting.retain(|_, end| !end.tx.is_closed());
        let key = key(name, id);
        if waiting.contains_key(&key) {
            return Err(Error::Contract(format!("stream {key} is already open")));
        }
        let capacity = capacity.max(1);
        let (to_far, from_near) = mpsc::channel(capacity);
        let (to_near, from_far) = mpsc::channel(capacity);
        waiting.insert(
            key,
            End {
                tx: to_near,
                rx: from_near,
            },
        );
        Ok(End {
            tx: to_far,
            rx: from_far,
        })
    }

    pub(crate) fn take(&self, name: &str, id: &str) -> Option<End> {
        self.0.lock().unwrap().remove(&key(name, id))
    }
}
