//! Plugins written as scripts: JavaScript the user adds in the settings, run in an
//! embedded QuickJS. No rebuilding the app, on every platform it runs on.
//!
//! A script talks to the app through one global, `axon`:
//!
//! ```js
//! axon.tool("weather", {
//!   description: "Tomorrow's weather for a city",
//!   input: { type: "object", properties: { city: { type: "string" } }, required: ["city"] },
//! }, async ({ city }) => { ... return { rain: true }; });
//!
//! axon.on("mail.received", async (event) => {
//!   if (event.payload.from.includes("bank")) await axon.call("notify.send", { ... });
//! });
//!
//! axon.log("loaded"); axon.config  // the script's own settings
//! ```
//!
//! A tool becomes the capability `script.<script>.<tool>`, which the assistant calls like
//! any other. `axon.call` reaches only the capabilities the script's settings allow (names,
//! or families like `mail.*`), and the callee sees the caller `<entry>:<script>`. There is
//! no file, network or process access of its own: QuickJS without its standard library.
//!
//! Each script has its own runtime with a memory limit, and each tool call or event a time
//! limit; JavaScript that runs past it is interrupted, so a loop never holds a thread.

use axon_contracts::script::{self, Script, State};
use axon_kernel::capability::{CallCx, CapSpec, Capability, FnCapability};
use axon_kernel::plugin::{covers, Runtime};
use axon_kernel::{async_trait, Ctx, Error, Manifest, Plugin, Result, Value};
use rquickjs::prelude::Async;
use rquickjs::{AsyncContext, AsyncRuntime, CatchResultExt, Function, Promise};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

fn yes() -> bool {
    true
}
fn memory_default() -> u32 {
    32
}
fn seconds_default() -> u32 {
    60
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ScriptHostConfig {
    /// The scripts, by a short name of letters, digits and `_`.
    #[schemars(extend("x-level" = "advanced"))]
    pub scripts: BTreeMap<String, ScriptConfig>,
    /// Memory one script may use, in MB.
    #[schemars(extend("x-level" = "advanced"))]
    pub memory_mb: u32,
    /// Longest one tool call or event may take, in seconds.
    #[schemars(extend("x-level" = "advanced"))]
    pub seconds: u32,
}

impl Default for ScriptHostConfig {
    fn default() -> Self {
        ScriptHostConfig { scripts: BTreeMap::new(), memory_mb: memory_default(), seconds: seconds_default() }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ScriptConfig {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The JavaScript.
    #[serde(default)]
    pub source: String,
    /// Capabilities the script may call: names, or families like `mail.*`.
    #[serde(default)]
    pub allow: Vec<String>,
    /// The script's own settings, as `axon.config`.
    #[serde(default)]
    pub config: Value,
}

/// What the script's code reaches: everything goes through the few functions below.
const PRELUDE: &str = r#"
(() => {
  const tools = {}, handlers = {};
  const call = globalThis.__call, declare = globalThis.__declare, listen = globalThis.__listen, log = globalThis.__log;
  delete globalThis.__call; delete globalThis.__declare; delete globalThis.__listen; delete globalThis.__log;
  const text = (x) => (typeof x === "string" ? x : JSON.stringify(x));
  globalThis.axon = Object.freeze({
    config: JSON.parse(globalThis.__config),
    tool(name, spec, run) {
      if (typeof run !== "function") throw new TypeError("axon.tool(name, spec, run): run must be a function");
      declare(String(name), JSON.stringify(spec ?? {}));
      tools[name] = run;
    },
    on(topic, handler) {
      if (typeof handler !== "function") throw new TypeError("axon.on(topic, handler): handler must be a function");
      listen(String(topic));
      (handlers[topic] ??= []).push(handler);
    },
    async call(capability, args) {
      const r = JSON.parse(await call(String(capability), JSON.stringify(args ?? {})));
      if ("err" in r) throw new Error(r.err);
      return r.ok;
    },
    log(...parts) { log(parts.map(text).join(" ")); },
  });
  delete globalThis.__config;
  const host = {
    async run(name, args) { return JSON.stringify((await tools[name](JSON.parse(args))) ?? null); },
    async event(pattern, event) { for (const h of handlers[pattern] ?? []) await h(JSON.parse(event)); },
  };
  Object.defineProperty(globalThis, "__host", { value: host });
})();
"#;

/// A tool or a topic the script declared while loading.
#[derive(Default)]
struct Declared {
    tools: Vec<(String, String, Value)>,
    events: BTreeSet<String>,
    error: Option<String>,
}

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// One script's runtime.
struct Engine {
    id: String,
    cx: AsyncContext,
    /// Milliseconds after `epoch` past which running JavaScript is interrupted.
    until: Arc<AtomicU64>,
    /// Calls under way.
    active: AtomicU32,
    epoch: Instant,
    limit: Duration,
    // Kept alive with the context.
    _rt: AsyncRuntime,
}

fn caught(e: rquickjs::CaughtError<'_>) -> String {
    let s = e.to_string();
    if s.contains("interrupted") {
        "the script ran too long and was stopped".into()
    } else {
        s
    }
}

impl Engine {
    async fn load(
        ctx: &Ctx,
        id: &str,
        sc: &ScriptConfig,
        config: &ScriptHostConfig,
    ) -> std::result::Result<(Arc<Engine>, Declared), String> {
        let rt = AsyncRuntime::new().map_err(|e| e.to_string())?;
        rt.set_memory_limit(config.memory_mb.max(4) as usize * 1024 * 1024).await;
        rt.set_max_stack_size(512 * 1024).await;
        let epoch = Instant::now();
        let until = Arc::new(AtomicU64::new(0));
        {
            let until = until.clone();
            rt.set_interrupt_handler(Some(Box::new(move || epoch.elapsed().as_millis() as u64 > until.load(Ordering::Relaxed))))
                .await;
        }
        let cx = AsyncContext::full(&rt).await.map_err(|e| e.to_string())?;
        let engine = Arc::new(Engine {
            id: id.to_string(),
            cx,
            until,
            active: AtomicU32::new(0),
            epoch,
            limit: Duration::from_secs(config.seconds.max(1) as u64),
            _rt: rt,
        });
        let declared = Arc::new(Mutex::new(Declared::default()));
        let (calls, d1, d2) = (ctx.clone(), declared.clone(), declared.clone());
        let (allow, script_id, log_id) = (sc.allow.clone(), id.to_string(), id.to_string());
        let config_text = serde_json::to_string(&sc.config).unwrap_or_else(|_| "null".into());
        let (source, file) = (sc.source.clone(), format!("{id}.js"));
        engine.arm();
        let loaded = engine
            .cx
            .with(move |js| -> std::result::Result<(), String> {
                let g = js.globals();
                fn put<'js>(g: &rquickjs::Object<'js>, name: &str, f: rquickjs::Result<Function<'js>>) -> std::result::Result<(), String> {
                    g.set(name, f.map_err(|e| e.to_string())?).map_err(|e| e.to_string())
                }
                let set = |name: &str, f| put(&g, name, f);
                set(
                    "__call",
                    Function::new(
                        js.clone(),
                        Async(move |capability: String, args: String| {
                            let (ctx, allow, script_id) = (calls.clone(), allow.clone(), script_id.clone());
                            async move { Ok::<_, rquickjs::Error>(call(&ctx, &allow, &script_id, &capability, &args).await) }
                        }),
                    ),
                )?;
                set(
                    "__declare",
                    Function::new(js.clone(), move |name: String, spec: String| {
                        let mut d = d1.lock().unwrap();
                        if !valid_name(&name) {
                            d.error.get_or_insert(format!("tool name {name:?}: use letters, digits, _ and -"));
                            return;
                        }
                        let spec: Value = serde_json::from_str(&spec).unwrap_or_default();
                        let description = spec["description"].as_str().unwrap_or(&name).to_string();
                        let mut input = spec.get("input").cloned().unwrap_or_else(|| json!({ "type": "object" }));
                        if input.get("type").is_none() {
                            input["type"] = json!("object");
                        }
                        d.tools.retain(|t| t.0 != name);
                        d.tools.push((name, description, input));
                    }),
                )?;
                set(
                    "__listen",
                    Function::new(js.clone(), move |topic: String| {
                        d2.lock().unwrap().events.insert(topic);
                    }),
                )?;
                set(
                    "__log",
                    Function::new(js.clone(), move |line: String| tracing::info!(script = %log_id, "{line}")),
                )?;
                g.set("__config", config_text).map_err(|e| e.to_string())?;
                js.eval::<(), _>(PRELUDE).catch(&js).map_err(caught)?;
                let mut options = rquickjs::context::EvalOptions::default();
                options.strict = false;
                options.filename = Some(file);
                js.eval_with_options::<(), _>(source, options).catch(&js).map_err(caught)
            })
            .await;
        engine.disarm();
        loaded?;
        // The globals the script got hold of keep the closures, which hold `declared`.
        let d = std::mem::take(&mut *declared.lock().unwrap());
        if let Some(e) = d.error {
            return Err(e);
        }
        Ok((engine, d))
    }

    fn arm(&self) {
        self.active.fetch_add(1, Ordering::SeqCst);
        let at = self.epoch.elapsed() + self.limit;
        self.until.fetch_max(at.as_millis() as u64, Ordering::SeqCst);
    }

    /// Another call may still be running: the end stays until the last one is done.
    fn disarm(&self) {
        if self.active.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.until.store(0, Ordering::SeqCst);
        }
    }

    /// Runs `__host[method](a, b)` to its end, within the time limit.
    async fn host(&self, method: &'static str, a: String, b: String) -> std::result::Result<String, String> {
        self.arm();
        let run = self.cx.async_with(async move |js| -> std::result::Result<String, String> {
            let host: rquickjs::Object = js.globals().get("__host").catch(&js).map_err(caught)?;
            let f: Function = host.get(method).catch(&js).map_err(caught)?;
            let p: Promise = f.call((a, b)).catch(&js).map_err(caught)?;
            p.into_future::<Option<String>>().await.catch(&js).map_err(caught).map(Option::unwrap_or_default)
        });
        let out = match tokio::time::timeout(self.limit, run).await {
            Ok(r) => r,
            Err(_) => Err(format!("{}: took longer than {} s", self.id, self.limit.as_secs())),
        };
        self.disarm();
        out
    }
}

/// `axon.call`: `{"ok": value}` or `{"err": message}`, which the prelude throws.
async fn call(ctx: &Ctx, allow: &[String], script: &str, capability: &str, args: &str) -> String {
    let result = async {
        // Its own tools would wait for the runtime the call itself holds.
        if capability.starts_with(&format!("{}{script}.", script::PREFIX)) {
            return Err(format!("{capability} is this script's own tool: call the function directly"));
        }
        if !allow.iter().any(|a| covers(a, capability)) {
            return Err(format!("{capability} is not allowed for this script (its settings list what it may call)"));
        }
        let args: Value = serde_json::from_str(args).map_err(|e| e.to_string())?;
        ctx.invoke_as(capability, args, script, None).await.map_err(|e| e.to_string())
    }
    .await;
    match result {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e }),
    }
    .to_string()
}

/// One tool of a script.
struct Tool {
    spec: CapSpec,
    tool: String,
    engine: Arc<Engine>,
}

#[async_trait]
impl Capability for Tool {
    fn spec(&self) -> CapSpec {
        self.spec.clone()
    }

    async fn invoke(&self, args: Value, _cx: &CallCx) -> Result<Value> {
        let out = self.engine.host("run", self.tool.clone(), args.to_string()).await.map_err(Error::Plugin)?;
        Ok(serde_json::from_str(&out).unwrap_or(Value::String(out)))
    }
}

#[derive(Default)]
struct Inner {
    states: Mutex<Vec<Script>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

#[derive(Default)]
pub struct ScriptHost {
    inner: Arc<Inner>,
}

#[async_trait]
impl Plugin for ScriptHost {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "script-host".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            provides: vec![script::FAMILY.into(), script::LIST.into()],
            runtime: Runtime::Script,
            config_schema: serde_json::to_value(schemars::schema_for!(ScriptHostConfig)).unwrap_or(Value::Null),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let config: ScriptHostConfig = ctx.config_as()?;
        let inner = self.inner.clone();
        ctx.provide(FnCapability::new(script::LIST, "Scripts, their state, tools and events", move |_: Value, _cx| {
            let states = inner.states.lock().unwrap().clone();
            async move { Ok(serde_json::to_value(states)?) }
        }))?;
        let mut states = Vec::new();
        for (id, sc) in &config.scripts {
            let mut state = Script { script: id.clone(), ..Default::default() };
            if !sc.enabled {
                state.state = State::Off;
            } else if !valid_name(id) {
                state.state = State::Failed;
                state.error = Some("the name may have letters, digits, _ and - only".into());
            } else {
                match Engine::load(&ctx, id, sc, &config).await {
                    Ok((engine, declared)) => self.run(&ctx, &engine, declared, &mut state),
                    Err(e) => {
                        tracing::warn!(script = %id, "did not load: {e}");
                        state.state = State::Failed;
                        state.error = Some(e);
                    }
                }
            }
            states.push(state);
        }
        *self.inner.states.lock().unwrap() = states;
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        for t in self.inner.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
        Ok(())
    }
}

impl ScriptHost {
    /// Offers the script's tools and follows its topics.
    fn run(&self, ctx: &Ctx, engine: &Arc<Engine>, declared: Declared, state: &mut Script) {
        for (tool, description, input) in declared.tools {
            let name = format!("{}{}.{tool}", script::PREFIX, engine.id);
            let cap = Arc::new(Tool {
                spec: CapSpec { name: name.clone(), description, input_schema: input },
                tool,
                engine: engine.clone(),
            });
            match ctx.provide(cap) {
                Ok(()) => state.tools.push(name),
                Err(e) => state.error = Some(e.to_string()),
            }
        }
        for pattern in declared.events {
            let mut sub = ctx.subscribe(&pattern);
            let (engine, inner, p) = (engine.clone(), self.inner.clone(), pattern.clone());
            let task = tokio::spawn(async move {
                while let Some(event) = sub.recv().await {
                    let text = serde_json::to_string(&*event).unwrap_or_default();
                    if let Err(e) = engine.host("event", p.clone(), text).await {
                        tracing::warn!(script = %engine.id, topic = %event.topic, "{e}");
                        let mut states = inner.states.lock().unwrap();
                        if let Some(s) = states.iter_mut().find(|s| s.script == engine.id) {
                            s.error = Some(format!("{}: {e}", event.topic));
                        }
                    }
                }
            });
            self.inner.tasks.lock().unwrap().push(task);
            state.events.push(pattern);
        }
    }
}
