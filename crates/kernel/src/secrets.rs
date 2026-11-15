//! Secrets (API keys, mail passwords) never live in config layers. A config field whose
//! schema says `"x-secret": true` is stored here instead, under `<entry id>/<field>`;
//! the plugin reads it with `ctx.secret("<field>")`.
//!
//! The shell supplies the platform store (Windows Credential Manager, Android Keystore).

use crate::error::Result;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
    fn delete(&self, key: &str) -> Result<()>;
    /// Keys that hold a value. Values are never listed.
    fn keys(&self) -> Result<Vec<String>>;
}

pub fn secret_key(entry: &str, field: &str) -> String {
    format!("{entry}/{field}")
}

/// Kept in memory only. Tests, and the default when the shell supplies nothing.
#[derive(Default)]
pub struct MemorySecrets(Mutex<BTreeMap<String, String>>);

impl SecretStore for MemorySecrets {
    fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
    fn keys(&self) -> Result<Vec<String>> {
        Ok(self.0.lock().unwrap().keys().cloned().collect())
    }
}

/// A JSON file readable by its owner only. For the dev server and for platforms where no
/// keystore is wired up yet.
pub struct FileSecrets {
    path: PathBuf,
    lock: Mutex<()>,
}

impl FileSecrets {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        FileSecrets {
            path: path.into(),
            lock: Mutex::new(()),
        }
    }

    fn load(&self) -> Result<BTreeMap<String, String>> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => Ok(serde_json::from_str(&text)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, map: &BTreeMap<String, String>) -> Result<()> {
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(map)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

impl SecretStore for FileSecrets {
    fn get(&self, key: &str) -> Result<Option<String>> {
        let _g = self.lock.lock().unwrap();
        Ok(self.load()?.remove(key))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        let _g = self.lock.lock().unwrap();
        let mut map = self.load()?;
        map.insert(key.into(), value.into());
        self.save(&map)
    }
    fn delete(&self, key: &str) -> Result<()> {
        let _g = self.lock.lock().unwrap();
        let mut map = self.load()?;
        map.remove(key);
        self.save(&map)
    }
    fn keys(&self) -> Result<Vec<String>> {
        let _g = self.lock.lock().unwrap();
        Ok(self.load()?.into_keys().collect())
    }
}

/// Marks where a secret belongs in a config struct. It holds nothing: the settings page
/// sees `"x-secret": true` in the schema, stores what the user types under
/// `<entry id>/<path of this field>` in the secret store, and the config layer never
/// contains the value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Secret;

impl serde::Serialize for Secret {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_none()
    }
}

impl<'de> serde::Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        // Whatever a layer says here is dropped, so a secret pasted into a config file
        // by mistake at least never reaches a plugin or a dump.
        serde::de::IgnoredAny::deserialize(d).map(|_| Secret)
    }
}

impl schemars::JsonSchema for Secret {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Secret".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "string", "x-secret": true })
    }
}
