//! The user's memory and skills on all their devices, without a server. NKNote's sync
//! (crates/core/src/sync.rs) with its storage and encryption, carrying keyed records
//! instead of documents.
//!
//! Layout of the vault (all but `vault.json` sealed with the vault's key):
//!
//! ```text
//! vault.json                     key slots
//! devices/<dev>/head.bin         {seq, snap, name, ts}
//! devices/<dev>/log/<seq>.bin    records this device changed (written once)
//! devices/<dev>/snap/<seq>.bin   every record this device knew at seq
//! ```
//!
//! A device writes only inside its own folder, so the storage never sees two writers of
//! one file. A record is `{collection, key, value or none for removed, time, device}`;
//! the later (time, device) wins, which settles every key the same way on every device
//! whatever order the logs are read in.
//!
//! Participants (`<ns>.sync_state`, `<ns>.sync_apply`, see `axon_contracts::sync`) keep no
//! clocks: each round compares what they hold with what this plugin last saw and stamps
//! the differences. A device that joins takes the vault's versions first, then adds what
//! only it has.

mod crypto;
pub mod remote;

use axon_contracts::sync::{self, Apply, Connect, Connected, Device, Item, Problem, Round, Status};
use axon_kernel::capability::FnCapability;
use axon_kernel::envelope::now_ms;
use axon_kernel::{async_trait, Ctx, Egress, Error, Manifest, Plugin, Result, Secret, Value};
use remote::Remote;
use rusqlite::{params, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// A full snapshot after this many logs of one device; older logs then go.
const SNAP_EVERY: u64 = 48;
/// A round this long after a participant's change, so a burst of changes goes as one.
const SETTLE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Storage {
    /// Not synced.
    #[default]
    None,
    /// A folder a sync client keeps in step (OneDrive, Dropbox, Syncthing) or a drive.
    Folder,
    /// A WebDAV server (Nextcloud, 坚果云, a NAS).
    Webdav,
}

fn minutes_default() -> u32 {
    10
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SyncConfig {
    /// Where the vault is.
    #[schemars(extend("x-level" = "internal"))]
    pub storage: Storage,
    /// The folder, for folder storage.
    #[schemars(extend("x-level" = "internal"))]
    pub folder: String,
    /// The WebDAV folder's address, for WebDAV storage.
    #[schemars(extend("x-level" = "internal"))]
    pub webdav_url: String,
    #[schemars(extend("x-level" = "internal"))]
    pub webdav_user: String,
    /// Kept in the secret store.
    #[schemars(extend("x-level" = "internal"))]
    pub webdav_password: Secret,
    /// How this device is called on the others.
    #[schemars(extend("x-level" = "advanced"))]
    pub device_name: String,
    /// Minutes between rounds; a change starts one sooner. 0: only when asked.
    #[schemars(extend("x-level" = "advanced"))]
    pub minutes: u32,
    /// What not to carry: `memory`, `skills`.
    #[schemars(extend("x-level" = "advanced"))]
    pub skip: Vec<String>,
}

impl Default for SyncConfig {
    fn default() -> Self {
        SyncConfig {
            storage: Storage::None,
            folder: String::new(),
            webdav_url: String::new(),
            webdav_user: String::new(),
            webdav_password: Secret::default(),
            device_name: String::new(),
            minutes: minutes_default(),
            skip: Vec::new(),
        }
    }
}

/// One change of one key, as the logs carry it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Record {
    c: String,
    k: String,
    /// None: removed.
    #[serde(default)]
    v: Option<Value>,
    t: i64,
    d: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Head {
    seq: u64,
    snap: u64,
    name: String,
    ts: i64,
}

fn head_path(dev: &str) -> String {
    format!("devices/{dev}/head.bin")
}
fn log_path(dev: &str, seq: u64) -> String {
    format!("devices/{dev}/log/{seq:010}.bin")
}
fn snap_path(dev: &str, seq: u64) -> String {
    format!("devices/{dev}/snap/{seq:010}.bin")
}
const VAULT: &str = "vault.json";
/// The secret field holding the vault's master key.
const KEY_FIELD: &str = "vault_key";

fn hash(v: &Value) -> String {
    data_encoding::HEXLOWER.encode(&Sha256::digest(v.to_string().as_bytes())[..16])
}

fn new_device() -> String {
    ulid::Ulid::new().to_string().to_lowercase()
}

/// What this plugin last saw of one key.
#[derive(Debug, Clone)]
struct Known {
    /// JSON text; None: removed.
    value: Option<String>,
    /// Of what the participant holds for it; None: it holds nothing.
    hash: Option<String>,
    t: i64,
    d: String,
    /// The participant would not take it: neither sent again nor counted as removed.
    held: bool,
    /// Came from another device and is not with the participant yet.
    pending: bool,
}

struct Session {
    remote: Box<dyn Remote>,
    key: crypto::Key,
    device: String,
    seq: u64,
    snap: u64,
}

fn store_err(e: Error) -> String {
    e.to_string()
}

struct Engine {
    ctx: Ctx,
    cfg: SyncConfig,
    /// One round at a time, and none during a connect.
    busy: tokio::sync::Mutex<()>,
    collections: Mutex<Vec<String>>,
}

impl Engine {
    fn kv(&self, k: &str) -> std::result::Result<Option<String>, String> {
        self.ctx
            .store
            .with(|db| Ok(db.query_row("SELECT v FROM sync_kv WHERE k = ?1", [k], |r| r.get(0)).optional()?))
            .map_err(store_err)
    }

    fn set_kv(&self, k: &str, v: Option<&str>) -> std::result::Result<(), String> {
        self.ctx
            .store
            .with(|db| {
                match v {
                    Some(v) => db.execute("INSERT OR REPLACE INTO sync_kv (k, v) VALUES (?1, ?2)", params![k, v])?,
                    None => db.execute("DELETE FROM sync_kv WHERE k = ?1", [k])?,
                };
                Ok(())
            })
            .map_err(store_err)
    }

    fn open_remote(&self) -> std::result::Result<Box<dyn Remote>, String> {
        match self.cfg.storage {
            Storage::None => Err("no storage is set".into()),
            Storage::Folder => Ok(Box::new(remote::Folder::new(&self.cfg.folder)?)),
            Storage::Webdav => {
                let password = self.ctx.secret("webdav_password").map_err(store_err)?.unwrap_or_default();
                Ok(Box::new(remote::WebDav::new(&self.cfg.webdav_url, &self.cfg.webdav_user, &password)?))
            }
        }
    }

    fn device_name(&self) -> String {
        let n = self.cfg.device_name.trim();
        if !n.is_empty() {
            return n.to_string();
        }
        match std::env::consts::OS {
            "windows" => "Windows",
            "android" => "Android",
            "macos" => "Mac",
            "linux" => "Linux",
            other => other,
        }
        .to_string()
    }

    fn session(&self) -> std::result::Result<Option<Session>, String> {
        let Some(key) = self.ctx.secret(KEY_FIELD).map_err(store_err)? else { return Ok(None) };
        let master: crypto::Key = crypto::unb64(&key)?.try_into().map_err(|_| "the vault's key is damaged")?;
        let Some(device) = self.kv("device")? else { return Ok(None) };
        let num = |k: &str| -> std::result::Result<u64, String> { Ok(self.kv(k)?.and_then(|s| s.parse().ok()).unwrap_or(0)) };
        Ok(Some(Session { remote: self.open_remote()?, key: crypto::log_key(&master), device, seq: num("seq")?, snap: num("snap")? }))
    }

    fn save_cursor(&self, s: &Session) -> std::result::Result<(), String> {
        self.set_kv("device", Some(&s.device))?;
        self.set_kv("seq", Some(&s.seq.to_string()))?;
        self.set_kv("snap", Some(&s.snap.to_string()))
    }

    fn connected(&self) -> bool {
        matches!(self.ctx.secret(KEY_FIELD), Ok(Some(_))) && matches!(self.kv("device"), Ok(Some(_)))
    }

    /// The participants, less what the settings skip.
    fn discover(&self) -> Vec<String> {
        let names: BTreeSet<String> = self.ctx.capabilities().into_iter().map(|(_, s)| s.name).collect();
        let found: Vec<String> = names
            .iter()
            .filter_map(|n| n.strip_suffix(sync::STATE_SUFFIX))
            .filter(|ns| names.contains(&format!("{ns}{}", sync::APPLY_SUFFIX)))
            .filter(|ns| !self.cfg.skip.iter().any(|s| s == ns))
            .map(String::from)
            .collect();
        *self.collections.lock().unwrap() = found.clone();
        found
    }

    fn seal_json<T: Serialize>(&self, s: &Session, path: &str, v: &T) -> std::result::Result<Vec<u8>, String> {
        Ok(crypto::seal(&s.key, &serde_json::to_vec(v).map_err(|e| e.to_string())?, path.as_bytes()))
    }

    fn open_json<T: for<'a> Deserialize<'a>>(&self, s: &Session, path: &str, raw: &[u8]) -> std::result::Result<T, String> {
        serde_json::from_slice(&crypto::open(&s.key, raw, path.as_bytes())?).map_err(|e| format!("{path}: {e}"))
    }

    // ---- what this plugin last saw ----

    fn known(&self, c: &str) -> std::result::Result<BTreeMap<String, Known>, String> {
        self.ctx
            .store
            .with(|db| {
                let mut stmt = db.prepare("SELECT key, value, hash, t, d, held, pending FROM sync_known WHERE collection = ?1")?;
                let rows = stmt.query_map([c], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        Known { value: r.get(1)?, hash: r.get(2)?, t: r.get(3)?, d: r.get(4)?, held: r.get(5)?, pending: r.get(6)? },
                    ))
                })?;
                Ok(rows.collect::<std::result::Result<BTreeMap<_, _>, _>>()?)
            })
            .map_err(store_err)
    }

    fn keep(&self, c: &str, k: &str, n: &Known) -> std::result::Result<(), String> {
        self.ctx
            .store
            .with(|db| {
                db.execute(
                    "INSERT OR REPLACE INTO sync_known (collection, key, value, hash, t, d, held, pending)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![c, k, n.value, n.hash, n.t, n.d, n.held, n.pending],
                )?;
                Ok(())
            })
            .map_err(store_err)
    }

    fn peer(&self, dev: &str) -> std::result::Result<u64, String> {
        self.ctx
            .store
            .with(|db| Ok(db.query_row("SELECT seq FROM sync_peers WHERE device = ?1", [dev], |r| r.get::<_, i64>(0)).optional()?))
            .map(|v| v.unwrap_or(0) as u64)
            .map_err(store_err)
    }

    fn set_peer(&self, dev: &str, seq: u64, head: &Head) -> std::result::Result<(), String> {
        self.ctx
            .store
            .with(|db| {
                db.execute(
                    "INSERT OR REPLACE INTO sync_peers (device, seq, name, seen) VALUES (?1, ?2, ?3, ?4)",
                    params![dev, seq as i64, head.name, head.ts],
                )?;
                Ok(())
            })
            .map_err(store_err)
    }

    // ---- participants ----

    async fn state(&self, c: &str) -> std::result::Result<BTreeMap<String, Value>, String> {
        let v = self.ctx.invoke(&format!("{c}{}", sync::STATE_SUFFIX), serde_json::json!({})).await.map_err(|e| e.to_string())?;
        let items: Vec<Item> = serde_json::from_value(v).map_err(|e| format!("{c}: {e}"))?;
        Ok(items.into_iter().map(|i| (i.key, i.value)).collect())
    }

    /// Gives the participant what is pending for it, then notes what it now holds.
    async fn deliver(&self, c: &str) -> std::result::Result<(), String> {
        let pending: Vec<(String, Known)> = self.known(c)?.into_iter().filter(|(_, k)| k.pending).collect();
        if pending.is_empty() {
            return Ok(());
        }
        let mut apply = Apply::default();
        for (key, k) in &pending {
            match k.value.as_deref().map(serde_json::from_str::<Value>) {
                Some(Ok(value)) => apply.put.push(Item { key: key.clone(), value }),
                _ => apply.delete.push(key.clone()),
            }
        }
        self.ctx
            .invoke(&format!("{c}{}", sync::APPLY_SUFFIX), serde_json::to_value(&apply).map_err(|e| e.to_string())?)
            .await
            .map_err(|e| format!("{c}: {e}"))?;
        let now = self.state(c).await?;
        for (key, mut k) in pending {
            k.pending = false;
            match (&k.value, now.get(&key)) {
                (Some(_), Some(v)) => {
                    k.hash = Some(hash(v));
                    k.held = false;
                }
                (Some(_), None) => {
                    k.hash = None;
                    k.held = true;
                }
                // Still there after a removal: the next round sends it again.
                (None, Some(_)) => k.hash = None,
                (None, None) => k.hash = None,
            }
            self.keep(c, &key, &k)?;
        }
        Ok(())
    }

    // ---- a round ----

    async fn round(&self) -> std::result::Result<Round, String> {
        let _busy = self.busy.lock().await;
        let mut s = self.session()?.ok_or("this device has not joined a vault")?;
        // The storage must still be the vault this device joined.
        let id = match s.remote.get(VAULT).await? {
            Some(raw) => serde_json::from_slice::<crypto::VaultHeader>(&raw).map_err(|e| format!("{VAULT}: {e}"))?.vault_id,
            None => String::new(),
        };
        if Some(&id) != self.kv("vault")?.as_ref() {
            self.forget()?;
            return Err(if id.is_empty() { VAULT_GONE.into() } else { OTHER_VAULT.into() });
        }
        // A copy of this device (restored from a backup) wrote on: carry on as a new one.
        let hp = head_path(&s.device);
        if let Some(raw) = s.remote.get(&hp).await? {
            let h: Head = self.open_json(&s, &hp, &raw)?;
            if h.seq > s.seq {
                s.device = new_device();
                s.seq = 0;
                s.snap = 0;
                self.save_cursor(&s)?;
            }
        }
        let collections = self.discover();
        let joining = self.ctx.store.with(|db| Ok(db.query_row("SELECT COUNT(*) FROM sync_known", [], |r| r.get::<_, i64>(0))?)).map_err(store_err)? == 0;
        let mut round = Round::default();
        if joining {
            round.pulled = self.pull(&s, &collections).await?;
        }
        round.pushed = self.push(&mut s, &collections).await?;
        if !joining {
            round.pulled = self.pull(&s, &collections).await?;
        }
        if s.seq >= s.snap + SNAP_EVERY {
            self.compact(&mut s).await?;
        }
        Ok(round)
    }

    /// Writes what changed here since the last round.
    async fn push(&self, s: &mut Session, collections: &[String]) -> std::result::Result<usize, String> {
        let now = now_ms();
        let mut out = Vec::new();
        for c in collections {
            if let Err(e) = self.deliver(c).await {
                tracing::warn!("sync: {e}");
            }
            let items = match self.state(c).await {
                Ok(i) => i,
                Err(e) => {
                    tracing::warn!("sync: {c}: {e}");
                    continue;
                }
            };
            let known = self.known(c)?;
            for (key, value) in &items {
                let k = known.get(key);
                if k.is_some_and(|k| k.hash.as_deref() == Some(hash(value).as_str())) {
                    continue;
                }
                let t = k.map_or(now, |k| now.max(k.t + 1));
                out.push(Record { c: c.clone(), k: key.clone(), v: Some(value.clone()), t, d: s.device.clone() });
            }
            for (key, k) in &known {
                if k.value.is_some() && k.hash.is_some() && !k.held && !k.pending && !items.contains_key(key) {
                    out.push(Record { c: c.clone(), k: key.clone(), v: None, t: now.max(k.t + 1), d: s.device.clone() });
                }
            }
        }
        if out.is_empty() {
            return Ok(0);
        }
        let seq = s.seq + 1;
        let path = log_path(&s.device, seq);
        s.remote.put(&path, &self.seal_json(s, &path, &out)?).await?;
        for r in &out {
            let value = r.v.as_ref().map(|v| v.to_string());
            let k = Known { hash: r.v.as_ref().map(hash), value, t: r.t, d: r.d.clone(), held: false, pending: false };
            self.keep(&r.c, &r.k, &k)?;
        }
        s.seq = seq;
        self.save_cursor(s)?;
        self.write_head(s).await?;
        Ok(out.len())
    }

    async fn write_head(&self, s: &Session) -> std::result::Result<(), String> {
        let head = Head { seq: s.seq, snap: s.snap, name: self.device_name(), ts: now_ms() };
        let hp = head_path(&s.device);
        s.remote.put(&hp, &self.seal_json(s, &hp, &head)?).await
    }

    /// Takes what the other devices wrote since they were last read.
    async fn pull(&self, s: &Session, collections: &[String]) -> std::result::Result<usize, String> {
        let mut touched: BTreeSet<String> = BTreeSet::new();
        let mut taken = 0;
        for dev in s.remote.list("devices/").await?.into_iter().filter(|e| e.is_dir && e.name != s.device) {
            let hp = head_path(&dev.name);
            let Some(raw) = s.remote.get(&hp).await? else { continue };
            let head: Head = self.open_json(s, &hp, &raw)?;
            let mut last = self.peer(&dev.name)?;
            while last < head.seq {
                let next = last + 1;
                let lp = log_path(&dev.name, next);
                let (records, upto): (Vec<Record>, u64) = match s.remote.get(&lp).await? {
                    Some(raw) => (self.open_json(s, &lp, &raw)?, next),
                    None => {
                        // Gone with a snapshot: the newest one that covers it.
                        let best = s
                            .remote
                            .list(&format!("devices/{}/snap/", dev.name))
                            .await?
                            .iter()
                            .filter_map(|e| e.name.strip_suffix(".bin")?.parse::<u64>().ok())
                            .filter(|n| *n >= next)
                            .max();
                        let Some(n) = best else { break };
                        let sp = snap_path(&dev.name, n);
                        let Some(raw) = s.remote.get(&sp).await? else { break };
                        (self.open_json(s, &sp, &raw)?, n)
                    }
                };
                for r in records {
                    if self.merge(&r)? {
                        taken += 1;
                        touched.insert(r.c);
                    }
                }
                last = upto;
                self.set_peer(&dev.name, last, &head)?;
            }
            self.set_peer(&dev.name, last, &head)?;
        }
        for c in touched.iter().filter(|c| collections.contains(c)) {
            if let Err(e) = self.deliver(c).await {
                tracing::warn!("sync: {e}");
            }
        }
        Ok(taken)
    }

    /// Notes `r` when it is later than what was seen of its key.
    fn merge(&self, r: &Record) -> std::result::Result<bool, String> {
        let current = self.known(&r.c)?.remove(&r.k);
        if current.as_ref().is_some_and(|k| (k.t, k.d.as_str()) >= (r.t, r.d.as_str())) {
            return Ok(false);
        }
        let k = Known {
            value: r.v.as_ref().map(|v| v.to_string()),
            hash: current.and_then(|k| k.hash),
            t: r.t,
            d: r.d.clone(),
            held: false,
            pending: true,
        };
        self.keep(&r.c, &r.k, &k)?;
        Ok(true)
    }

    /// Everything known in one file, so this device's old logs can go.
    async fn compact(&self, s: &mut Session) -> std::result::Result<(), String> {
        let all: Vec<Record> = self
            .ctx
            .store
            .with(|db| {
                let mut stmt = db.prepare("SELECT collection, key, value, t, d FROM sync_known")?;
                let rows = stmt.query_map([], |r| {
                    let v: Option<String> = r.get(2)?;
                    Ok(Record { c: r.get(0)?, k: r.get(1)?, v: v.and_then(|v| serde_json::from_str(&v).ok()), t: r.get(3)?, d: r.get(4)? })
                })?;
                Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
            })
            .map_err(store_err)?;
        let sp = snap_path(&s.device, s.seq);
        s.remote.put(&sp, &self.seal_json(s, &sp, &all)?).await?;
        let old = s.snap;
        s.snap = s.seq;
        self.save_cursor(s)?;
        self.write_head(s).await?;
        let dir = format!("devices/{}", s.device);
        let num = |name: &str| name.strip_suffix(".bin").and_then(|n| n.parse::<u64>().ok());
        for e in s.remote.list(&format!("{dir}/snap/")).await? {
            if num(&e.name).is_some_and(|n| n < s.snap) {
                s.remote.delete(&format!("{dir}/snap/{}", e.name)).await?;
            }
        }
        // Up to the snapshot before: another device may still be reading the newer ones.
        for e in s.remote.list(&format!("{dir}/log/")).await? {
            if num(&e.name).is_some_and(|n| n <= old) {
                s.remote.delete(&format!("{dir}/log/{}", e.name)).await?;
            }
        }
        Ok(())
    }

    // ---- joining ----

    async fn connect(&self, c: Connect) -> std::result::Result<Connected, String> {
        let _busy = self.busy.lock().await;
        let remote = self.open_remote()?;
        let (header, master, recovery, created) = match remote.get(VAULT).await? {
            None => {
                if remote.list("").await?.iter().any(|e| e.name == "devices") {
                    return Err(NOT_EMPTY.into());
                }
                let (password, id, now) = (c.password.clone(), new_device(), now_ms());
                let (h, mk, code) = tokio::task::spawn_blocking(move || crypto::create(&password, id, now))
                    .await
                    .map_err(|e| e.to_string())??;
                remote.put(VAULT, serde_json::to_string_pretty(&h).map_err(|e| e.to_string())?.as_bytes()).await?;
                (h, mk, Some(code), true)
            }
            Some(raw) => {
                let mut h: crypto::VaultHeader = serde_json::from_slice(&raw).map_err(|e| format!("{VAULT}: {e}"))?;
                let (password, recovery) = (c.password.clone(), c.recovery.clone().filter(|r| !r.trim().is_empty()));
                let (h, mk, rewrapped) = tokio::task::spawn_blocking(move || -> std::result::Result<_, String> {
                    match recovery {
                        Some(code) => {
                            let mk = crypto::unlock_with_recovery(&h, &code)?;
                            crypto::rewrap_password(&mut h, &mk, &password)?;
                            Ok((h, mk, true))
                        }
                        None => {
                            let mk = crypto::unlock_with_password(&h, &password)?;
                            Ok((h, mk, false))
                        }
                    }
                })
                .await
                .map_err(|e| e.to_string())??;
                if rewrapped {
                    remote.put(VAULT, serde_json::to_string_pretty(&h).map_err(|e| e.to_string())?.as_bytes()).await?;
                }
                (h, mk, None, false)
            }
        };
        self.ctx.set_secret(KEY_FIELD, &crypto::b64(&master)).map_err(store_err)?;
        self.set_kv("vault", Some(&header.vault_id))?;
        // A new device id for every joining: never a cursor from another vault or a backup.
        self.set_kv("device", Some(&new_device()))?;
        self.set_kv("seq", Some("0"))?;
        self.set_kv("snap", Some("0"))?;
        self.set_kv("last", None)?;
        self.set_kv("error", None)?;
        self.ctx
            .store
            .with(|db| {
                db.execute_batch("DELETE FROM sync_known; DELETE FROM sync_peers;")?;
                Ok(())
            })
            .map_err(store_err)?;
        Ok(Connected { created, recovery })
    }

    async fn disconnect(&self) -> std::result::Result<(), String> {
        let _busy = self.busy.lock().await;
        self.forget()?;
        self.set_kv("error", None)
    }

    /// This device out of the vault; what it holds stays.
    fn forget(&self) -> std::result::Result<(), String> {
        self.ctx.set_secret(KEY_FIELD, "").map_err(store_err)?;
        for k in ["vault", "device", "seq", "snap", "last"] {
            self.set_kv(k, None)?;
        }
        self.ctx
            .store
            .with(|db| {
                db.execute_batch("DELETE FROM sync_known; DELETE FROM sync_peers;")?;
                Ok(())
            })
            .map_err(store_err)
    }

    fn status(&self) -> std::result::Result<Status, String> {
        let devices = self
            .ctx
            .store
            .with(|db| {
                let mut stmt = db.prepare("SELECT name, seen FROM sync_peers ORDER BY seen DESC")?;
                let rows = stmt.query_map([], |r| Ok(Device { name: r.get(0)?, seen: r.get(1)? }))?;
                Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
            })
            .map_err(store_err)?;
        Ok(Status {
            configured: self.cfg.storage != Storage::None,
            connected: self.connected(),
            last: self.kv("last")?.and_then(|s| s.parse().ok()),
            problem: self.kv("error")?.map(|e| problem(&e)),
            error: self.kv("error")?,
            collections: self.collections.lock().unwrap().clone(),
            devices,
        })
    }

    /// A round, its outcome kept and told.
    async fn run(&self) -> std::result::Result<Round, String> {
        let result = self.round().await;
        match &result {
            Ok(_) => {
                self.set_kv("last", Some(&now_ms().to_string()))?;
                self.set_kv("error", None)?;
            }
            Err(e) => {
                tracing::warn!("sync: {e}");
                self.set_kv("error", Some(e))?;
            }
        }
        if let Ok(st) = self.status() {
            let _ = self.ctx.emit(sync::TOPIC_ROUND, serde_json::to_value(st).unwrap_or_default());
        }
        result
    }
}

const VAULT_GONE: &str = "the vault is gone from the storage: join again";
const OTHER_VAULT: &str = "the storage holds another vault: join it";
const NOT_EMPTY: &str = "this storage has a vault's devices but no vault.json: choose an empty folder";

/// What kind of trouble an error of this plugin is.
fn problem(error: &str) -> Problem {
    match error {
        VAULT_GONE => Problem::VaultGone,
        OTHER_VAULT => Problem::OtherVault,
        NOT_EMPTY => Problem::NotEmpty,
        "wrong password" => Problem::WrongPassword,
        "wrong recovery code" | "that is not a recovery code" => Problem::WrongRecovery,
        e if e.starts_with("the password needs") => Problem::ShortPassword,
        e if e.starts_with("WebDAV") || e.contains("the folder") || e.starts_with("no folder") => Problem::Storage,
        e if e.contains("does not open") || e.contains("damaged") || e.contains("not a file of this vault") => Problem::Damaged,
        _ => Problem::Other,
    }
}

#[derive(Default)]
pub struct Sync {
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

#[async_trait]
impl Plugin for Sync {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "sync".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: [sync::STATUS, sync::CONNECT, sync::DISCONNECT, sync::NOW].map(String::from).to_vec(),
            emits: vec![sync::TOPIC_ROUND.into()],
            egress: Egress::ThirdParty,
            config_schema: serde_json::to_value(schemars::schema_for!(SyncConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    /// Only sealed files leave, but they do leave: to the user's WebDAV server. A folder
    /// stays on the device as far as this app goes.
    fn egress(&self, config: &Value) -> Egress {
        let cfg: SyncConfig = serde_json::from_value(config.clone()).unwrap_or_default();
        match cfg.storage {
            Storage::None | Storage::Folder => Egress::None,
            Storage::Webdav => Egress::of_url(&cfg.webdav_url),
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: SyncConfig = ctx.config_as()?;
        ctx.store.migrate(
            "sync",
            &["CREATE TABLE sync_kv (k TEXT PRIMARY KEY, v TEXT NOT NULL);
               CREATE TABLE sync_known (
                   collection TEXT NOT NULL, key TEXT NOT NULL, value TEXT, hash TEXT,
                   t INTEGER NOT NULL, d TEXT NOT NULL, held INTEGER NOT NULL DEFAULT 0,
                   pending INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (collection, key)
               );
               CREATE TABLE sync_peers (device TEXT PRIMARY KEY, seq INTEGER NOT NULL, name TEXT NOT NULL, seen INTEGER NOT NULL);"],
        )?;
        let minutes = cfg.minutes;
        let engine = Arc::new(Engine { ctx: ctx.clone(), cfg, busy: Default::default(), collections: Default::default() });
        let wake = Arc::new(Notify::new());

        let e = engine.clone();
        ctx.provide(FnCapability::new(sync::STATUS, "Whether this device syncs, and how it went", move |_: Value, _cx| {
            let e = e.clone();
            async move { Ok(serde_json::to_value(e.status().map_err(Error::Plugin)?)?) }
        }))?;
        let (e, w) = (engine.clone(), wake.clone());
        ctx.provide(FnCapability::new(sync::CONNECT, "Join this device to the storage's vault", move |c: Connect, _cx| {
            let (e, w) = (e.clone(), w.clone());
            async move {
                // Kept like a round's error, so the status says what to do about it.
                let done = match e.connect(c).await {
                    Ok(done) => done,
                    Err(why) => {
                        let _ = e.set_kv("error", Some(&why));
                        return Err(Error::Plugin(why));
                    }
                };
                w.notify_one();
                Ok(serde_json::to_value(done)?)
            }
        }))?;
        let e = engine.clone();
        ctx.provide(FnCapability::new(sync::DISCONNECT, "Leave the vault on this device", move |_: Value, _cx| {
            let e = e.clone();
            async move {
                e.disconnect().await.map_err(Error::Plugin)?;
                Ok(serde_json::json!({}))
            }
        }))?;
        let e = engine.clone();
        ctx.provide(FnCapability::new(sync::NOW, "Sync now", move |_: Value, _cx| {
            let e = e.clone();
            async move { Ok(serde_json::to_value(e.run().await.map_err(Error::Plugin)?)?) }
        }))?;

        // A participant's own change: a round shortly after.
        let mut events = ctx.subscribe("*");
        let (e, w) = (engine.clone(), wake.clone());
        let listen = tokio::spawn(async move {
            while let Some(ev) = events.recv().await {
                let Some(ns) = ev.topic.strip_suffix(".changed") else { continue };
                if ev.payload.get("by").and_then(Value::as_str) == Some(sync::BY) {
                    continue;
                }
                if e.collections.lock().unwrap().iter().any(|c| c == ns) {
                    w.notify_one();
                }
            }
        });
        if minutes == 0 {
            self.tasks.lock().unwrap().push(listen);
            return Ok(());
        }
        let e = engine.clone();
        let rounds = tokio::spawn(async move {
            // The participants start after this plugin, maybe.
            tokio::time::sleep(SETTLE).await;
            e.discover();
            loop {
                if e.connected() {
                    let _ = e.run().await;
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(minutes as u64 * 60)) => {}
                    _ = wake.notified() => tokio::time::sleep(SETTLE).await,
                }
            }
        });
        self.tasks.lock().unwrap().extend([listen, rounds]);
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        for t in self.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        Ok(())
    }
}
