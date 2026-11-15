//! Layered configuration, after dsh's profiles: a config is an ordered stack of patch
//! layers, each a list of entries, later layers overriding earlier ones by entry id.
//!
//! Axon's stack is `default → preset → evolved → user`: what ships, what the setup wizard
//! chose, what the assistant learned, what the user set by hand. The user layer is last,
//! so an explicit setting always wins over anything learned.
//!
//! Unlike dsh, an entry's `config` is merged key by key (JSON merge patch), not replaced
//! whole: the evolved layer can move one threshold without owning the rest of the entry.

use crate::error::{Error, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const LAYER_DEFAULT: &str = "default";
pub const LAYER_PRESET: &str = "preset";
pub const LAYER_EVOLVED: &str = "evolved";
pub const LAYER_USER: &str = "user";

/// One plugin instance, or a patch to one declared in an earlier layer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    /// Instance id. Several entries may run the same plugin (`mail-imap#work`).
    pub id: String,
    /// Plugin name. Needed where the entry first appears; later layers leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layer {
    pub name: String,
    pub entries: Vec<Entry>,
}

#[derive(Default, Serialize, Deserialize)]
struct LayerFile {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    entry: Vec<Entry>,
}

impl Layer {
    pub fn new(name: &str) -> Self {
        Layer {
            name: name.to_string(),
            entries: Vec::new(),
        }
    }

    /// Reads `[[entry]]` tables.
    pub fn from_toml(name: &str, text: &str) -> Result<Self> {
        let file: LayerFile =
            toml::from_str(text).map_err(|e| Error::Config(format!("layer {name}: {e}")))?;
        let mut seen = std::collections::BTreeSet::new();
        for e in &file.entry {
            if e.id.is_empty() {
                return Err(Error::Config(format!("layer {name}: an entry has no id")));
            }
            if !seen.insert(&e.id) {
                return Err(Error::Config(format!(
                    "layer {name}: entry {} appears twice",
                    e.id
                )));
            }
        }
        Ok(Layer {
            name: name.to_string(),
            entries: file.entry,
        })
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(&LayerFile {
            entry: self.entries.clone(),
        })
        .map_err(|e| Error::Config(format!("layer {}: {e}", self.name)))
    }

    fn entry_mut(&mut self, id: &str) -> &mut Entry {
        if let Some(i) = self.entries.iter().position(|e| e.id == id) {
            return &mut self.entries[i];
        }
        self.entries.push(Entry {
            id: id.to_string(),
            ..Default::default()
        });
        self.entries.last_mut().unwrap()
    }

    /// Sets one config value in this layer (`path` = keys from the config root).
    pub fn set(&mut self, id: &str, path: &[&str], value: Value) {
        let entry = self.entry_mut(id);
        let mut node = entry.config.get_or_insert_with(|| Value::Object(Map::new()));
        for key in path {
            if !node.is_object() {
                *node = Value::Object(Map::new());
            }
            node = node
                .as_object_mut()
                .unwrap()
                .entry(key.to_string())
                .or_insert(Value::Null);
        }
        *node = value;
    }

    /// Takes one config value out of this layer, so lower layers show through again.
    /// Returns whether it was there.
    pub fn unset(&mut self, id: &str, path: &[&str]) -> bool {
        let Some(i) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        let entry = &mut self.entries[i];
        let removed = match (&mut entry.config, path) {
            (Some(_), []) => {
                entry.config = None;
                true
            }
            (Some(cfg), path) => remove_path(cfg, path),
            (None, _) => false,
        };
        if entry.config.as_ref().is_some_and(is_empty_object) {
            entry.config = None;
        }
        if entry.config.is_none() && entry.name.is_none() && entry.disabled.is_none() {
            self.entries.remove(i);
        }
        removed
    }

    pub fn set_disabled(&mut self, id: &str, disabled: Option<bool>) {
        self.entry_mut(id).disabled = disabled;
    }
}

fn is_empty_object(v: &Value) -> bool {
    v.as_object().is_some_and(|m| m.is_empty())
}

fn remove_path(node: &mut Value, path: &[&str]) -> bool {
    let Some(map) = node.as_object_mut() else {
        return false;
    };
    match path {
        [] => false,
        [last] => map.remove(*last).is_some(),
        [head, rest @ ..] => {
            let Some(child) = map.get_mut(*head) else {
                return false;
            };
            let removed = remove_path(child, rest);
            if removed && is_empty_object(child) {
                map.remove(*head);
            }
            removed
        }
    }
}

/// An entry after all layers are applied.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Resolved {
    pub id: String,
    pub name: String,
    pub disabled: bool,
    pub config: Value,
    /// Which layer each leaf of `config` came from, keyed by dotted path. `@disabled`
    /// and `@name` cover the entry's own fields. The settings page shows this ("learned",
    /// "set by you"), and undoing a learned change needs it.
    pub origin: BTreeMap<String, String>,
}

/// Applies the layers in order. Entries keep the order in which they first appear.
pub fn compose(layers: &[Layer]) -> Result<Vec<Resolved>> {
    let mut out: Vec<Resolved> = Vec::new();
    for layer in layers {
        for entry in &layer.entries {
            let idx = match out.iter().position(|r| r.id == entry.id) {
                Some(i) => i,
                None => {
                    let Some(name) = &entry.name else {
                        return Err(Error::Config(format!(
                            "layer {}: entry {} patches a plugin no earlier layer declares \
                             (it needs a name)",
                            layer.name, entry.id
                        )));
                    };
                    out.push(Resolved {
                        id: entry.id.clone(),
                        name: name.clone(),
                        disabled: false,
                        config: Value::Object(Map::new()),
                        origin: BTreeMap::new(),
                    });
                    out.len() - 1
                }
            };
            let r = &mut out[idx];
            if let Some(name) = &entry.name {
                r.name = name.clone();
                r.origin.insert("@name".into(), layer.name.clone());
            }
            if let Some(d) = entry.disabled {
                r.disabled = d;
                r.origin.insert("@disabled".into(), layer.name.clone());
            }
            if let Some(patch) = &entry.config {
                if !patch.is_object() {
                    return Err(Error::Config(format!(
                        "layer {}: entry {}: config must be a table",
                        layer.name, entry.id
                    )));
                }
                merge(&mut r.config, patch, "", &layer.name, &mut r.origin);
            }
        }
    }
    Ok(out)
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn forget(origin: &mut BTreeMap<String, String>, path: &str) {
    let prefix = format!("{path}.");
    origin.retain(|k, _| k != path && !k.starts_with(&prefix));
}

fn record(origin: &mut BTreeMap<String, String>, value: &Value, path: &str, layer: &str) {
    match value.as_object() {
        Some(map) if !map.is_empty() => {
            for (k, v) in map {
                record(origin, v, &join(path, k), layer);
            }
        }
        _ => {
            origin.insert(path.to_string(), layer.to_string());
        }
    }
}

fn merge(
    base: &mut Value,
    patch: &Value,
    path: &str,
    layer: &str,
    origin: &mut BTreeMap<String, String>,
) {
    match (base.as_object_mut(), patch.as_object()) {
        (Some(base_map), Some(patch_map)) => {
            for (k, v) in patch_map {
                let child = join(path, k);
                if v.is_null() {
                    base_map.remove(k);
                    forget(origin, &child);
                } else if v.is_object() && base_map.get(k).is_some_and(Value::is_object) {
                    merge(base_map.get_mut(k).unwrap(), v, &child, layer, origin);
                } else {
                    forget(origin, &child);
                    record(origin, v, &child, layer);
                    base_map.insert(k.clone(), v.clone());
                }
            }
        }
        _ => {
            forget(origin, path);
            record(origin, patch, path, layer);
            *base = patch.clone();
        }
    }
}
