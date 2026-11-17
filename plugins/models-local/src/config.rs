use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct LocalConfig {
    /// Folder the model files are kept in. The app sets it; any other `.gguf` file put
    /// there is offered too.
    #[schemars(extend("x-level" = "advanced"))]
    pub dir: String,
    /// Context window models are run with, in tokens. A larger one remembers more of a
    /// conversation and needs more memory.
    #[schemars(extend("x-level" = "advanced"))]
    pub window: u32,
    /// Threads used while answering. 0: half the device's cores.
    #[schemars(extend("x-level" = "advanced"))]
    pub threads: u32,
    /// Minutes a model stays in memory after it was last used.
    #[schemars(extend("x-level" = "advanced"))]
    pub keep_minutes: u32,
    /// Longest answer, in tokens, when the caller sets no limit.
    #[schemars(extend("x-level" = "advanced"))]
    pub max_tokens: u32,
    /// The models on offer. Each is one GGUF file at an address, with its checksum.
    #[schemars(extend("x-level" = "advanced"))]
    pub catalog: Vec<Entry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Entry {
    /// Short name used in settings; also the file's name on this device.
    pub id: String,
    pub name: String,
    /// Where the GGUF file is downloaded from.
    pub url: String,
    /// SHA-256 of the file, in hex. Empty: not checked.
    pub sha256: String,
    /// Size of the file in bytes.
    pub size: u64,
    /// Memory needed while it runs, in megabytes.
    pub memory_mb: u32,
    /// Largest context window to run it with. 0: the plugin's `window`.
    pub window: u32,
    /// Whether tool calling can be relied on.
    pub tools: bool,
}

fn entry(id: &str, name: &str, repo: &str, file: &str, sha256: &str, size: u64, memory_mb: u32) -> Entry {
    Entry {
        id: id.into(),
        name: name.into(),
        url: format!("https://huggingface.co/{repo}/resolve/main/{file}"),
        sha256: sha256.into(),
        size,
        memory_mb,
        window: 0,
        tools: true,
    }
}

impl Default for LocalConfig {
    fn default() -> Self {
        LocalConfig {
            dir: String::new(),
            window: 8192,
            threads: 0,
            keep_minutes: 10,
            max_tokens: 1024,
            // Files, sizes and checksums as listed by Hugging Face on 2026-11-17. All
            // Apache-2.0. Smallest first: the first that fits the device is the one to
            // suggest.
            catalog: vec![
                entry(
                    "qwen3.5-0.8b",
                    "Qwen3.5 0.8B",
                    "unsloth/Qwen3.5-0.8B-GGUF",
                    "Qwen3.5-0.8B-Q4_K_M.gguf",
                    "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517",
                    532_517_120,
                    1_200,
                ),
                entry(
                    "qwen3.5-2b",
                    "Qwen3.5 2B",
                    "unsloth/Qwen3.5-2B-GGUF",
                    "Qwen3.5-2B-Q4_K_M.gguf",
                    "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
                    1_280_835_840,
                    2_200,
                ),
                entry(
                    "qwen3.5-4b",
                    "Qwen3.5 4B",
                    "unsloth/Qwen3.5-4B-GGUF",
                    "Qwen3.5-4B-Q4_K_M.gguf",
                    "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
                    2_740_937_888,
                    4_000,
                ),
                entry(
                    "gemma-4-e2b",
                    "Gemma 4 E2B",
                    "ggml-org/gemma-4-E2B-it-GGUF",
                    "gemma-4-E2B-it-Q4_0.gguf",
                    "8e30dff3ac4c8434c49a7036fa15564bdbb6044e42bf04550bf1a096ad7e6a52",
                    2_841_481_184,
                    4_200,
                ),
            ],
        }
    }
}

impl LocalConfig {
    pub fn threads(&self) -> u32 {
        if self.threads > 0 {
            return self.threads;
        }
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        (cores / 2).clamp(1, 8) as u32
    }
}

/// An id is also a file name: letters, digits, dots, hyphens and underscores only.
pub fn safe(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && id.len() <= 80
        && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}
