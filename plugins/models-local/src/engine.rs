//! What runs a model. The plugin knows only this; `llama.rs` is the one real engine,
//! and tests bring a scripted one.

use axon_contracts::local::{Chat, Choose, Chosen, Reply};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub struct Load {
    /// Context window in tokens.
    pub window: u32,
    pub threads: u32,
}

/// Errors are for the log and the settings page: plain text, in English.
pub trait Engine: Send + Sync + 'static {
    /// Reads a model file into memory. Slow: called on a blocking thread.
    fn load(&self, file: &Path, load: &Load) -> Result<Arc<dyn Loaded>, String>;
}

pub trait Loaded: Send + Sync + 'static {
    /// Answers. `said` gets the text as it is written; `stop` turns true when nobody
    /// waits for the answer any more. Called on a blocking thread, one call at a time.
    fn chat(&self, req: &Chat, limit: u32, said: &mut dyn FnMut(&str), stop: &AtomicBool) -> Result<Reply, String>;
    /// How likely each option is to be what the model says next.
    fn choose(&self, req: &Choose) -> Result<Chosen, String>;
}

/// The engine this build has, if any.
pub fn built_in() -> Option<Arc<dyn Engine>> {
    #[cfg(feature = "llama")]
    {
        Some(Arc::new(crate::llama::Llama))
    }
    #[cfg(not(feature = "llama"))]
    {
        None
    }
}
