//! The model files on this device, and getting them here.
//!
//! A download writes to `<id>.gguf.part` and becomes `<id>.gguf` only once the whole
//! file is here and matches its checksum, so a file with the final name is always
//! complete. A stopped download continues from what arrived.

use crate::config::Entry;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone)]
pub struct Files {
    pub dir: PathBuf,
}

/// Why a download did not finish.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The server answered with this status.
    Http(u16),
    /// The connection or the disk failed.
    Io(String),
    /// The file arrived but is not the one that was announced. It was deleted.
    Damaged,
}

impl Files {
    pub fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.gguf"))
    }

    pub fn part(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.gguf.part"))
    }

    pub fn ready(&self, id: &str) -> Option<u64> {
        size(&self.file(id))
    }

    pub fn partial(&self, id: &str) -> u64 {
        size(&self.part(id)).unwrap_or(0)
    }

    /// Model files in the folder that the catalog does not know: the user's own.
    pub fn others(&self, known: &[&str]) -> Vec<(String, u64)> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut found: Vec<(String, u64)> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let id = path.file_name()?.to_str()?.strip_suffix(".gguf")?.to_string();
                (crate::config::safe(&id) && !known.contains(&id.as_str())).then(|| (id, size(&path).unwrap_or(0)))
            })
            .collect();
        found.sort();
        found
    }

    pub fn remove(&self, id: &str) -> std::io::Result<()> {
        for path in [self.file(id), self.part(id)] {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// Downloads `entry`'s file, continuing a part that is already here. `moved` hears
    /// how many bytes are here, about once a second.
    pub async fn fetch(&self, http: &reqwest::Client, entry: &Entry, moved: impl Fn(u64)) -> Result<(), Failure> {
        let io = |e: std::io::Error| Failure::Io(e.to_string());
        tokio::fs::create_dir_all(&self.dir).await.map_err(io)?;
        let part = self.part(&entry.id);
        let mut have = self.partial(&entry.id);
        if entry.size > 0 && have > entry.size {
            have = 0;
        }
        if entry.size == 0 || have < entry.size {
            let mut request = http.get(&entry.url);
            if have > 0 {
                request = request.header("Range", format!("bytes={have}-"));
            }
            let mut response = request.send().await.map_err(|e| Failure::Io(e.to_string()))?;
            let status = response.status().as_u16();
            let mut out = match status {
                206 => tokio::fs::OpenOptions::new().append(true).open(&part).await.map_err(io)?,
                // The server sent the whole file, whatever was asked for.
                200 => {
                    have = 0;
                    tokio::fs::File::create(&part).await.map_err(io)?
                }
                other => return Err(Failure::Http(other)),
            };
            let mut told = Instant::now();
            loop {
                let chunk = match response.chunk().await {
                    Ok(Some(chunk)) => chunk,
                    Ok(None) => break,
                    Err(e) => {
                        // What came is on disk before anyone looks: the state shows it and
                        // the next try asks for the rest from there. (tokio's file writes
                        // finish in the background until flushed.)
                        let _ = out.flush().await;
                        return Err(Failure::Io(e.to_string()));
                    }
                };
                out.write_all(&chunk).await.map_err(io)?;
                have += chunk.len() as u64;
                if told.elapsed() >= Duration::from_secs(1) {
                    told = Instant::now();
                    moved(have);
                }
            }
            out.flush().await.map_err(io)?;
            moved(have);
        }

        let (path, want, size) = (part.clone(), entry.sha256.trim().to_ascii_lowercase(), entry.size);
        let sound = tokio::task::spawn_blocking(move || -> std::io::Result<bool> {
            if size > 0 && std::fs::metadata(&path)?.len() != size {
                return Ok(false);
            }
            Ok(want.is_empty() || sha256(&path)? == want)
        })
        .await
        .map_err(|e| Failure::Io(e.to_string()))?
        .map_err(io)?;
        if !sound {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(Failure::Damaged);
        }
        tokio::fs::rename(&part, self.file(&entry.id)).await.map_err(io)
    }
}

fn size(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len())
}

fn sha256(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
