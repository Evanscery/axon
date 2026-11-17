use crate::error::{Error, Result};
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

/// What a capability looks like from outside. Field names follow MCP's tool listing, so
/// this goes to a model as a tool, or out of an MCP server, unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CapSpec {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
}

/// Who is calling, and as part of what.
#[derive(Debug, Clone, Default)]
pub struct CallCx {
    /// Plugin instance id, `ui`, or `agent:<run id>`.
    pub caller: String,
    pub corr: Option<String>,
}

impl CallCx {
    pub fn from(caller: impl Into<String>) -> Self {
        CallCx {
            caller: caller.into(),
            corr: None,
        }
    }
}

#[async_trait]
pub trait Capability: Send + Sync {
    fn spec(&self) -> CapSpec;
    async fn invoke(&self, args: Value, cx: &CallCx) -> Result<Value>;
}

type BoxFut = Pin<Box<dyn Future<Output = Result<Value>> + Send>>;

/// A capability made from a closure, with typed arguments.
pub struct FnCapability {
    spec: CapSpec,
    f: Box<dyn Fn(Value, CallCx) -> BoxFut + Send + Sync>,
}

impl FnCapability {
    /// `A` gives both the argument parsing and the input schema.
    pub fn new<A, F, Fut>(name: &str, description: &str, f: F) -> Arc<Self>
    where
        A: DeserializeOwned + JsonSchema + Send + 'static,
        F: Fn(A, CallCx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Value>> + Send + 'static,
    {
        let name_owned = name.to_string();
        let schema = serde_json::to_value(schemars::schema_for!(A)).unwrap_or(Value::Null);
        Arc::new(FnCapability {
            spec: CapSpec {
                name: name.to_string(),
                description: description.to_string(),
                input_schema: schema,
            },
            f: Box::new(move |args, cx| {
                let args = if args.is_null() {
                    Value::Object(Default::default())
                } else {
                    args
                };
                match serde_json::from_value::<A>(args) {
                    Ok(a) => Box::pin(f(a, cx)),
                    Err(e) => {
                        let err = Error::InvalidArgs {
                            capability: name_owned.clone(),
                            message: e.to_string(),
                        };
                        Box::pin(async move { Err(err) })
                    }
                }
            }),
        })
    }
}

#[async_trait]
impl Capability for FnCapability {
    fn spec(&self) -> CapSpec {
        self.spec.clone()
    }
    async fn invoke(&self, args: Value, cx: &CallCx) -> Result<Value> {
        (self.f)(args, cx.clone()).await
    }
}

struct Registered {
    owner: String,
    cap: Arc<dyn Capability>,
}

/// Every capability currently provided, by name.
#[derive(Default)]
pub struct Capabilities {
    inner: RwLock<BTreeMap<String, Registered>>,
}

impl Capabilities {
    pub fn register(&self, owner: &str, cap: Arc<dyn Capability>) -> Result<()> {
        let name = cap.spec().name;
        let mut map = self.inner.write().unwrap();
        if let Some(existing) = map.get(&name) {
            return Err(Error::Contract(format!(
                "capability {name} is already provided by {}; {owner} cannot provide it too",
                existing.owner
            )));
        }
        map.insert(
            name,
            Registered {
                owner: owner.to_string(),
                cap,
            },
        );
        Ok(())
    }

    /// Removes `name` if `owner` provides it.
    pub fn unregister(&self, owner: &str, name: &str) {
        let mut map = self.inner.write().unwrap();
        if map.get(name).is_some_and(|r| r.owner == owner) {
            map.remove(name);
        }
    }

    pub fn unregister_owner(&self, owner: &str) {
        self.inner.write().unwrap().retain(|_, r| r.owner != owner);
    }

    pub fn has(&self, name: &str) -> bool {
        self.inner.read().unwrap().contains_key(name)
    }

    pub fn owner(&self, name: &str) -> Option<String> {
        self.inner.read().unwrap().get(name).map(|r| r.owner.clone())
    }

    /// `(owner, spec)` of everything provided, sorted by name.
    pub fn list(&self) -> Vec<(String, CapSpec)> {
        self.inner
            .read()
            .unwrap()
            .values()
            .map(|r| (r.owner.clone(), r.cap.spec()))
            .collect()
    }

    pub async fn invoke(&self, name: &str, args: Value, cx: &CallCx) -> Result<Value> {
        let cap = self
            .inner
            .read()
            .unwrap()
            .get(name)
            .map(|r| r.cap.clone())
            .ok_or_else(|| Error::NoCapability(name.to_string()))?;
        cap.invoke(args, cx).await
    }
}
