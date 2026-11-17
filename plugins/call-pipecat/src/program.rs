//! The speech program: unpacked next to the app's data and run with `uv`, which makes
//! its Python environment from the lock file the first time.

use crate::config::VoiceConfig;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The program's files, as they are in sidecars/call-pipecat.
const FILES: &[(&str, &str)] = &[
    ("pyproject.toml", include_str!("../../../sidecars/call-pipecat/pyproject.toml")),
    ("uv.lock", include_str!("../../../sidecars/call-pipecat/uv.lock")),
    ("axon_voice/__init__.py", include_str!("../../../sidecars/call-pipecat/axon_voice/__init__.py")),
    ("axon_voice/__main__.py", include_str!("../../../sidecars/call-pipecat/axon_voice/__main__.py")),
    ("axon_voice/call.py", include_str!("../../../sidecars/call-pipecat/axon_voice/call.py")),
    ("axon_voice/link.py", include_str!("../../../sidecars/call-pipecat/axon_voice/link.py")),
    ("axon_voice/llm.py", include_str!("../../../sidecars/call-pipecat/axon_voice/llm.py")),
    ("axon_voice/stt.py", include_str!("../../../sidecars/call-pipecat/axon_voice/stt.py")),
    ("axon_voice/transport.py", include_str!("../../../sidecars/call-pipecat/axon_voice/transport.py")),
    ("axon_voice/tts.py", include_str!("../../../sidecars/call-pipecat/axon_voice/tts.py")),
];

/// Lines of the program's log kept to explain why it stopped.
const TAIL: usize = 6;

/// Writes the program's files to `dir`; files that are already the same are left alone,
/// so the environment `uv` made there stays valid.
pub fn unpack(dir: &Path) -> std::io::Result<()> {
    for (name, text) in FILES {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).is_ok_and(|have| have == *text) {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, text)?;
    }
    Ok(())
}

/// The program and its arguments, and the folder to run it in.
pub fn command(cfg: &VoiceConfig, port: u16) -> Result<(Vec<String>, Option<String>), String> {
    let dir = Some(cfg.dir.clone()).filter(|d| !d.is_empty());
    if !cfg.command.is_empty() {
        let line = cfg.command.iter().map(|a| a.replace("{port}", &port.to_string())).collect();
        return Ok((line, dir));
    }
    let Some(dir) = dir else {
        return Err("no folder is set for the speech program".into());
    };
    let uv = if cfg.uv.is_empty() { "uv" } else { &cfg.uv };
    let line = [uv, "run", "--frozen", "--no-dev", "python", "-m", "axon_voice", "--port", &port.to_string()]
        .map(String::from)
        .to_vec();
    Ok((line, Some(dir)))
}

pub struct Program {
    #[cfg(not(target_os = "android"))]
    child: tokio::process::Child,
    tail: Arc<Mutex<VecDeque<String>>>,
}

impl Program {
    /// Starts the program; it connects back to `port` and says `token`.
    #[cfg(not(target_os = "android"))]
    pub fn start(cfg: &VoiceConfig, port: u16, token: &str) -> Result<Program, String> {
        use tokio::io::{AsyncBufReadExt, BufReader};

        let (line, dir) = command(cfg, port)?;
        if let Some(dir) = &dir {
            unpack(Path::new(dir)).map_err(|e| format!("{dir}: {e}"))?;
        }
        let mut cmd = tokio::process::Command::new(&line[0]);
        cmd.args(&line[1..])
            .env("AXON_VOICE_TOKEN", token)
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONUTF8", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if let Some(dir) = &dir {
            cmd.current_dir(dir);
        }
        // No console window beside the app.
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", line[0]))?;
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(stderr) = child.stderr.take() {
            let tail = tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "axon_voice", "{line}");
                    let mut tail = tail.lock().unwrap();
                    if tail.len() == TAIL {
                        tail.pop_front();
                    }
                    tail.push_back(line);
                }
            });
        }
        Ok(Program { child, tail })
    }

    /// A phone's calls are spoken by another plugin; nothing is started there.
    #[cfg(target_os = "android")]
    pub fn start(_: &VoiceConfig, _: u16, _: &str) -> Result<Program, String> {
        Err("the speech program does not run on this device".into())
    }

    /// Waits until the program has ended and says how.
    pub async fn ended(&mut self) -> String {
        #[cfg(not(target_os = "android"))]
        let status = match self.child.wait().await {
            Ok(status) => status.to_string(),
            Err(e) => e.to_string(),
        };
        #[cfg(target_os = "android")]
        let status = String::new();
        // Its last words, once the log reader has caught up.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let tail: Vec<String> = self.tail.lock().unwrap().iter().cloned().collect();
        match tail.last() {
            Some(last) => format!("{status}: {last}"),
            None => status,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_run_with_uv_in_its_folder_unless_a_command_is_given() {
        let mut cfg = VoiceConfig { dir: "/data/voice".into(), ..Default::default() };
        let (line, dir) = command(&cfg, 4071).unwrap();
        assert_eq!(line.join(" "), "uv run --frozen --no-dev python -m axon_voice --port 4071");
        assert_eq!(dir.as_deref(), Some("/data/voice"));
        cfg.uv = "C:/Program Files/Axon/uv.exe".into();
        assert_eq!(command(&cfg, 1).unwrap().0[0], "C:/Program Files/Axon/uv.exe");
        cfg.command = vec!["python".into(), "-m".into(), "axon_voice".into(), "--port".into(), "{port}".into()];
        assert_eq!(command(&cfg, 9).unwrap().0.join(" "), "python -m axon_voice --port 9");
        assert!(command(&VoiceConfig::default(), 1).is_err(), "nowhere to unpack it");
    }

    #[test]
    fn unpacking_writes_the_program_and_leaves_unchanged_files_alone() {
        let dir = std::env::temp_dir().join(format!("axon-voice-unpack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        unpack(&dir).unwrap();
        let main = dir.join("axon_voice/__main__.py");
        assert!(std::fs::read_to_string(&main).unwrap().contains("AXON_VOICE_TOKEN"));
        assert!(dir.join("uv.lock").exists() && dir.join("pyproject.toml").exists());
        let before = std::fs::metadata(&main).unwrap().modified().unwrap();
        std::fs::write(dir.join("axon_voice/link.py"), "old").unwrap();
        unpack(&dir).unwrap();
        assert_eq!(std::fs::metadata(&main).unwrap().modified().unwrap(), before);
        assert!(std::fs::read_to_string(dir.join("axon_voice/link.py")).unwrap().contains("class Link"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
