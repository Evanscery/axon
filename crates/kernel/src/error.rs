use thiserror::Error;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum Error {
    /// A layer file or a composed entry is malformed.
    #[error("config: {0}")]
    Config(String),
    /// The capability does not exist (no plugin provides it, or its plugin is not loaded).
    #[error("no such capability: {0}")]
    NoCapability(String),
    /// A plugin tried to register something it may not.
    #[error("contract: {0}")]
    Contract(String),
    /// The arguments of a capability call do not fit its input.
    #[error("invalid arguments for {capability}: {message}")]
    InvalidArgs { capability: String, message: String },
    /// Refused because of the privacy mode, a budget or a safety bound.
    #[error("refused: {0}")]
    Refused(String),
    #[error("store: {0}")]
    Store(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Anything a plugin reports from its own work.
    #[error("{0}")]
    Plugin(String),
}

impl Error {
    pub fn plugin(e: impl std::fmt::Display) -> Self {
        Error::Plugin(e.to_string())
    }

    /// A short machine-readable kind, sent to the UI and to sidecars next to the message.
    pub fn kind(&self) -> &'static str {
        match self {
            Error::Config(_) => "config",
            Error::NoCapability(_) => "no_capability",
            Error::Contract(_) => "contract",
            Error::InvalidArgs { .. } => "invalid_args",
            Error::Refused(_) => "refused",
            Error::Store(_) => "store",
            Error::Json(_) => "json",
            Error::Io(_) => "io",
            Error::Plugin(_) => "plugin",
        }
    }
}
