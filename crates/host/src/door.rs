//! The settings door: how a plugin reads settings and changes the learned layer. It is
//! a plugin like any other on the bus, but it lives here because the layers are the
//! host's. The bounds are enforced here and again by the kernel when it starts
//! (`Kernel::dropped_evolved`), so nothing that asks, a model included, can teach the
//! assistant a privacy mode, a budget or anything else the owning plugin did not mark
//! as learnable, or override what the user set.

use crate::{write_layer, Settings};
use axon_contracts::config::{self, Change, Entry, Evolve, Get, Outcome, Verdict};
use axon_kernel::capability::FnCapability;
use axon_kernel::kernel::evolvable;
use axon_kernel::{async_trait, compose, Ctx, Egress, Error, Layer, Manifest, Plugin, Result, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) struct Door(pub(crate) Arc<Settings>);

/// The value a layer holds for `id` at `path`.
fn at<'a>(layer: &'a Layer, id: &str, path: &[String]) -> Option<&'a Value> {
    let mut node = layer.entries.iter().find(|e| e.id == id)?.config.as_ref()?;
    for key in path {
        node = node.as_object()?.get(key)?;
    }
    Some(node)
}

impl Settings {
    async fn get(&self, id: &str) -> Result<Entry> {
        let layers = self.layers.lock().await;
        let resolved = compose(&self.stack(&layers)?)?;
        let entry = resolved
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| Error::InvalidArgs { capability: config::GET.into(), message: format!("no entry {id:?}") })?;
        Ok(Entry {
            learned: at(&layers.evolved, id, &[]).cloned().unwrap_or_else(|| Value::Object(Default::default())),
            id: entry.id,
            name: entry.name,
            config: entry.config,
            origin: entry.origin,
        })
    }

    async fn evolve(&self, changes: Vec<Change>) -> Result<Vec<Outcome>> {
        let mut layers = self.layers.lock().await;
        let names: BTreeMap<String, String> =
            compose(&self.stack(&layers)?)?.into_iter().map(|r| (r.id, r.name)).collect();
        let mut evolved = layers.evolved.clone();
        let mut out = Vec::with_capacity(changes.len());
        for c in &changes {
            let path: Vec<&str> = c.path.iter().map(String::as_str).collect();
            let learnable = names
                .get(&c.id)
                .and_then(|name| self.evolvable.get()?.get(name))
                .is_some_and(|allowed| !path.is_empty() && evolvable(allowed, &path));
            if !learnable {
                out.push(Outcome { result: Verdict::Bounds, before: None });
                continue;
            }
            if at(&layers.user, &c.id, &c.path).is_some() {
                out.push(Outcome { result: Verdict::Shadowed, before: None });
                continue;
            }
            let before = at(&evolved, &c.id, &c.path).cloned();
            match &c.value {
                Some(v) => evolved.set(&c.id, &path, v.clone()),
                None => {
                    evolved.unset(&c.id, &path);
                }
            }
            out.push(Outcome { result: Verdict::Applied, before });
        }
        if evolved != layers.evolved {
            // It has to compose with the other layers, or nothing changes.
            let mut stack = self.stack(&layers)?;
            for layer in stack.iter_mut().filter(|l| l.name == evolved.name) {
                *layer = evolved.clone();
            }
            compose(&stack)?;
            write_layer(&self.dir, &evolved)?;
            layers.evolved = evolved;
            self.learned.notify_one();
        }
        Ok(out)
    }
}

#[async_trait]
impl Plugin for Door {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "config".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: vec![config::GET.into(), config::EVOLVE.into()],
            egress: Egress::None,
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let settings = self.0.clone();
        ctx.provide(FnCapability::new(config::GET, "One entry of the settings.", move |a: Get, _cx| {
            let settings = settings.clone();
            async move { Ok(serde_json::to_value(settings.get(&a.id).await?)?) }
        }))?;
        let settings = self.0.clone();
        ctx.provide(FnCapability::new(
            config::EVOLVE,
            "Change what the assistant has learned about its settings, within the bounds.",
            move |e: Evolve, _cx| {
                let settings = settings.clone();
                async move { Ok(serde_json::to_value(settings.evolve(e.changes).await?)?) }
            },
        ))
    }
}
