//! Scripts against stand-in plugins: tools, events, what a script may call, and the
//! memory and time limits. Plain JavaScript; nothing leaves the process.

use axon_contracts::notify::{self, Notification, Send, Urgency};
use axon_contracts::script::{self, Script, State};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{async_trait, Ctx, Kernel, Layer, Manifest, MemorySecrets, Plugin};
use axon_script_host::ScriptHost;
use axon_testkit::Stub;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Stands in for the notify plugin: emits what the assistant wrote.
#[derive(Clone, Default)]
struct Writer {
    ctx: Arc<Mutex<Option<Ctx>>>,
}

#[async_trait]
impl Plugin for Writer {
    fn manifest(&self) -> Manifest {
        Manifest { name: "notify".into(), version: "0".into(), emits: vec![notify::TOPIC_SENT.into()], ..Default::default() }
    }
    async fn start(&self, ctx: Ctx) -> axon_kernel::Result<()> {
        *self.ctx.lock().unwrap() = Some(ctx);
        Ok(())
    }
}

impl Writer {
    fn write(&self, title: &str) {
        let n = Notification {
            id: "n1".into(),
            content: Send { urgency: Urgency::Urgent, title: title.into(), ..Default::default() },
            ..Default::default()
        };
        let ctx = self.ctx.lock().unwrap().clone().unwrap();
        ctx.emit(notify::TOPIC_SENT, serde_json::to_value(n).unwrap()).unwrap();
    }
}

const HELPER: &str = r#"
let counted = 0;
axon.tool("add", {
  description: "Adds two numbers",
  input: { type: "object", properties: { a: { type: "number" }, b: { type: "number" } } },
}, async ({ a, b }) => ({ sum: a + b, unit: axon.config.unit }));

axon.tool("remember", { description: "Keeps a fact" }, async ({ fact }) => {
  const kept = await axon.call("memory.remember", { text: fact });
  return { kept, counted };
});

axon.tool("forbidden", { description: "Calls what it may not" }, async () => {
  try { await axon.call("mail.send", {}); return "sent"; } catch (e) { return "refused: " + e.message; }
});

axon.tool("spin", { description: "Never ends" }, () => { for (;;) {} });
axon.tool("hog", { description: "Eats memory" }, () => { const a = []; for (;;) a.push(new Array(100000).fill(1)); });

axon.on("notify.*", async (event) => {
  counted++;
  await axon.call("memory.remember", { text: "seen: " + event.payload.title });
});
axon.log("helper loaded");
"#;

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..500 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what}");
}

fn layer(scripts: &[(&str, &str, &str)]) -> Layer {
    let mut text = String::from(
        "[[entry]]\nid = \"notify\"\nname = \"notify\"\n[[entry]]\nid = \"memory\"\nname = \"memory\"\n[[entry]]\nid = \"scripts\"\nname = \"script-host\"\n[entry.config]\nseconds = 1\nmemory_mb = 8\n",
    );
    for (id, source, extra) in scripts {
        text.push_str(&format!("[entry.config.scripts.{id}]\nsource = '''{source}'''\n{extra}\n"));
    }
    Layer::from_toml(LAYER_DEFAULT, &text).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_script_offers_tools_follows_events_and_calls_only_what_it_may() {
    let memory = Stub::new("memory").on("memory.remember", |args, _| Ok(json!({ "id": format!("m-{}", args["text"].as_str().unwrap().len()) })));
    let writer = Writer::default();
    let (m, w) = (memory.clone(), writer.clone());
    let k = Kernel::builder()
        .secrets(Arc::new(MemorySecrets::default()))
        .plugin(move || w.clone())
        .plugin(move || m.clone())
        .plugin(ScriptHost::default)
        .build()
        .unwrap();
    let reports = k
        .start(&[layer(&[
            ("helper", HELPER, "allow = [\"memory.*\"]\nconfig = { unit = \"kg\" }"),
            ("broken", "axon.tool(", ""),
            ("resting", "throw new Error('never run')", "enabled = false"),
        ])])
        .await
        .unwrap();
    for r in &reports {
        assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
    }

    let list: Vec<Script> = serde_json::from_value(k.invoke(script::LIST, json!({}), "ui").await.unwrap()).unwrap();
    let helper = list.iter().find(|s| s.script == "helper").unwrap();
    assert_eq!(helper.state, State::Ready, "{helper:?}");
    assert_eq!(helper.events, ["notify.*"]);
    assert!(helper.tools.contains(&"script.helper.add".to_string()), "{helper:?}");
    let broken = list.iter().find(|s| s.script == "broken").unwrap();
    assert_eq!(broken.state, State::Failed);
    assert!(broken.error.as_deref().unwrap().contains("broken.js:1"), "{broken:?}");
    assert_eq!(list.iter().find(|s| s.script == "resting").unwrap().state, State::Off);

    // The assistant sees the tool with its description and input.
    let spec = k.capabilities().into_iter().find(|(_, s)| s.name == "script.helper.add").unwrap().1;
    assert_eq!(spec.description, "Adds two numbers");
    assert_eq!(spec.input_schema["properties"]["a"]["type"], "number");

    let sum = k.invoke("script.helper.add", json!({ "a": 2, "b": 3.5 }), "agent:chat:1").await.unwrap();
    assert_eq!(sum, json!({ "sum": 5.5, "unit": "kg" }));

    // A capability it is allowed: the callee sees the script as the caller.
    let kept = k.invoke("script.helper.remember", json!({ "fact": "tea" }), "agent:chat:1").await.unwrap();
    assert_eq!(kept, json!({ "kept": { "id": "m-3" }, "counted": 0 }));
    assert_eq!(memory.callers("memory.remember"), ["scripts:helper"]);

    let refused = k.invoke("script.helper.forbidden", json!({}), "agent:chat:1").await.unwrap();
    assert!(refused.as_str().unwrap().starts_with("refused: mail.send is not allowed"), "{refused}");

    // An event: the handler runs and calls out.
    writer.write("合同到期");
    until("the handler ran", || memory.calls("memory.remember").len() == 2).await;
    assert_eq!(memory.calls("memory.remember")[1], json!({ "text": "seen: 合同到期" }));
    let kept = k.invoke("script.helper.remember", json!({ "fact": "x" }), "ui").await.unwrap();
    assert_eq!(kept["counted"], 1);

    // Past the time limit, and past the memory limit: stopped, and the script still works.
    let started = Instant::now();
    let err = k.invoke("script.helper.spin", json!({}), "ui").await.unwrap_err().to_string();
    assert!(err.contains("ran too long"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(5));
    let err = k.invoke("script.helper.hog", json!({}), "ui").await.unwrap_err().to_string();
    assert!(err.to_lowercase().contains("memory"), "{err}");
    let sum = k.invoke("script.helper.add", json!({ "a": 1, "b": 1 }), "ui").await.unwrap();
    assert_eq!(sum["sum"], 2);
    k.stop().await;
}
