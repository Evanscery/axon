//! `contracts/registry.toml`: everything that exists or has a place kept for it.
//!
//! Before building anything, look here (`tools/have <keyword>`): if the capability is
//! listed, it exists or its place is reserved, and the new code goes there.

use crate::error::{Error, Result};
use crate::plugin::Manifest;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Implemented,
    /// Decided and scheduled, not written yet.
    Planned,
    /// A place kept so nobody builds it somewhere else.
    Reserved,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PluginRow {
    pub name: String,
    pub status: Status,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Row {
    pub id: String,
    /// Plugin name; `kernel` for the kernel's own.
    pub owner: String,
    pub status: Status,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub plugin: Vec<PluginRow>,
    #[serde(default)]
    pub capability: Vec<Row>,
    #[serde(default)]
    pub topic: Vec<Row>,
    #[serde(default)]
    pub stream: Vec<Row>,
}

impl Registry {
    /// The registry this build was compiled with.
    pub fn builtin() -> Self {
        Registry::from_toml(include_str!("../../../contracts/registry.toml"))
            .expect("contracts/registry.toml must parse")
    }

    pub fn from_toml(text: &str) -> Result<Self> {
        let reg: Registry =
            toml::from_str(text).map_err(|e| Error::Config(format!("registry: {e}")))?;
        let problems = reg.self_check();
        if problems.is_empty() {
            Ok(reg)
        } else {
            Err(Error::Config(format!("registry: {}", problems.join("; "))))
        }
    }

    /// Duplicate ids, and rows owned by a plugin the registry does not list.
    pub fn self_check(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let mut names = std::collections::BTreeSet::new();
        for p in &self.plugin {
            if !names.insert(p.name.as_str()) {
                problems.push(format!("plugin {} is listed twice", p.name));
            }
        }
        for (kind, rows) in [
            ("capability", &self.capability),
            ("topic", &self.topic),
            ("stream", &self.stream),
        ] {
            let mut ids = std::collections::BTreeSet::new();
            for r in rows {
                if !ids.insert(r.id.as_str()) {
                    problems.push(format!("{kind} {} is listed twice", r.id));
                }
                if r.owner != "kernel" && !names.contains(r.owner.as_str()) {
                    problems.push(format!(
                        "{kind} {} belongs to {}, which is not a listed plugin",
                        r.id, r.owner
                    ));
                }
            }
        }
        problems
    }

    /// What is wrong with a manifest, if anything.
    pub fn check_manifest(&self, m: &Manifest) -> Vec<String> {
        let mut problems = Vec::new();
        if !self.plugin.iter().any(|p| p.name == m.name) {
            problems.push(format!("plugin {} is not in the registry", m.name));
        }
        for (kind, declared, rows) in [
            ("capability", &m.provides, &self.capability),
            ("topic", &m.emits, &self.topic),
            ("stream", &m.streams, &self.stream),
        ] {
            for id in declared {
                match rows.iter().find(|r| &r.id == id) {
                    None => problems.push(format!("{kind} {id} is not in the registry")),
                    Some(r) if r.owner != m.name => problems.push(format!(
                        "{kind} {id} belongs to {}, not {}",
                        r.owner, m.name
                    )),
                    Some(_) => {}
                }
            }
        }
        problems
    }

    pub fn capability(&self, id: &str) -> Option<&Row> {
        self.capability.iter().find(|r| r.id == id)
    }
}
