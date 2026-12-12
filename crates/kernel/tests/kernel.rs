#![allow(dead_code)]
use axon_kernel::capability::FnCapability;
use axon_kernel::config::{LAYER_DEFAULT, LAYER_EVOLVED, LAYER_USER};
use axon_kernel::kernel::evolvable_paths;
use axon_kernel::*;
use schemars::JsonSchema;
use serde::Deserialize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::collections::BTreeSet;

const REGISTRY: &str = r#"
[[plugin]]
name = "echo"
status = "implemented"
[[plugin]]
name = "cloudy"
status = "implemented"
[[plugin]]
name = "rogue"
status = "implemented"

[[capability]]
id = "echo.say"
owner = "echo"
status = "implemented"
[[capability]]
id = "cloudy.ask"
owner = "cloudy"
status = "implemented"

[[topic]]
id = "echo.said"
owner = "echo"
status = "implemented"
[[stream]]
id = "echo.bytes"
owner = "echo"
status = "implemented"

[[topic]]
id = "kernel.started"
owner = "kernel"
status = "implemented"
[[topic]]
id = "kernel.stopped"
owner = "kernel"
status = "implemented"
"#;

#[derive(Deserialize, JsonSchema)]
struct SayArgs {
    text: String,
}

#[derive(Deserialize, JsonSchema, Default)]
struct EchoConfig {
    /// Put before everything it says.
    #[serde(default)]
    #[schemars(extend("x-evolvable" = true))]
    prefix: String,
    #[serde(default)]
    limits: Limits,
    /// Limits by name: the soft one of each can be learned.
    #[serde(default)]
    named: std::collections::BTreeMap<String, Limits>,
}

#[derive(Deserialize, JsonSchema, Default)]
struct Limits {
    #[serde(default)]
    #[schemars(extend("x-evolvable" = true))]
    soft: u32,
    #[serde(default)]
    hard: u32,
}

struct Echo;

#[async_trait]
impl Plugin for Echo {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "echo".into(),
            version: "0".into(),
            provides: vec!["echo.say".into()],
            emits: vec!["echo.said".into()],
            requires: vec!["cloudy.ask".into()],
            streams: vec!["echo.bytes".into()],
            config_schema: serde_json::to_value(schemars::schema_for!(EchoConfig)).unwrap(),
            ..Default::default()
        }
    }

    async fn start(&self, ctx: Ctx) -> Result<()> {
        let cfg: EchoConfig = ctx.config_as()?;
        let prefix = cfg.prefix;
        let inner = ctx.clone();
        // Whatever arrives on the stream comes back reversed.
        let mut end = ctx.open_stream("echo.bytes", "1", 4)?;
        tokio::spawn(async move {
            while let Some(mut frame) = end.rx.recv().await {
                frame.reverse();
                if end.tx.send(frame).await.is_err() {
                    break;
                }
            }
        });
        ctx.provide(FnCapability::new(
            "echo.say",
            "Says the text back.",
            move |args: SayArgs, _cx| {
                let ctx = inner.clone();
                let said = format!("{prefix}{}", args.text);
                async move {
                    ctx.emit("echo.said", json!({ "text": said }))?;
                    Ok(json!({ "text": said }))
                }
            },
        ))
    }
}

/// Sends data to a third party unless its config points at the device.
struct Cloudy;

#[async_trait]
impl Plugin for Cloudy {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "cloudy".into(),
            version: "0".into(),
            provides: vec!["cloudy.ask".into()],
            egress: Egress::ThirdParty,
            ..Default::default()
        }
    }
    fn egress(&self, config: &Value) -> Egress {
        if config.get("local").and_then(Value::as_bool) == Some(true) {
            Egress::None
        } else {
            Egress::ThirdParty
        }
    }
    async fn start(&self, ctx: Ctx) -> Result<()> {
        let inner = ctx.clone();
        ctx.provide(FnCapability::new("cloudy.ask", "Asks.", move |args: Value, _cx| {
            let ctx = inner.clone();
            async move {
                // With `stream`, sends the bytes down echo's stream and returns the answer.
                let Some(bytes) = args.get("stream").and_then(Value::as_str) else {
                    return Ok(json!("ok"));
                };
                if ctx.open_stream("echo.bytes", "2", 4).is_ok() {
                    return Ok(json!("opened a stream that belongs to echo"));
                }
                let Some(mut end) = ctx.take_stream("echo.bytes", "1") else {
                    return Ok(json!("taken"));
                };
                end.tx.send(bytes.as_bytes().to_vec()).await.map_err(Error::plugin)?;
                let back = end.rx.recv().await.unwrap_or_default();
                Ok(json!(String::from_utf8_lossy(&back)))
            }
        }))
    }
}

/// Provides something the registry gives to another plugin.
struct Rogue;

#[async_trait]
impl Plugin for Rogue {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "rogue".into(),
            version: "0".into(),
            provides: vec!["echo.say".into()],
            ..Default::default()
        }
    }
    async fn start(&self, _ctx: Ctx) -> Result<()> {
        Ok(())
    }
}

fn kernel() -> Kernel {
    Kernel::builder()
        .registry(Registry::from_toml(REGISTRY).unwrap())
        .plugin(|| Echo)
        .plugin(|| Cloudy)
        .plugin(|| Rogue)
        .build()
        .unwrap()
}

fn layer(name: &str, toml: &str) -> Layer {
    Layer::from_toml(name, toml).unwrap()
}

fn status<'a>(reports: &'a [LoadReport], id: &str) -> &'a LoadReport {
    reports.iter().find(|r| r.id == id).unwrap()
}

const BASE: &str = r#"
[[entry]]
id = "cloudy"
name = "cloudy"

[[entry]]
id = "echo"
name = "echo"
[entry.config]
prefix = "> "
[entry.config.limits]
soft = 1
hard = 9
"#;

#[tokio::test]
async fn starts_plugins_and_routes_calls_and_events() {
    let k = kernel();
    let mut said = k.subscribe("echo.*");
    let reports = k.start(&[layer(LAYER_DEFAULT, BASE)]).await.unwrap();
    assert_eq!(status(&reports, "echo").status, LoadStatus::Started);
    assert!(status(&reports, "echo").missing.is_empty());

    let out = k.invoke("echo.say", json!({ "text": "hi" }), "test").await.unwrap();
    assert_eq!(out, json!({ "text": "> hi" }));
    let ev = said.recv().await.unwrap();
    assert_eq!(ev.topic, "echo.said");
    assert_eq!(ev.source, "echo");
    assert_eq!(ev.payload, json!({ "text": "> hi" }));

    let err = k.invoke("echo.say", json!({ "wrong": 1 }), "test").await.unwrap_err();
    assert_eq!(err.kind(), "invalid_args");
    let err = k.invoke("nobody.home", json!({}), "test").await.unwrap_err();
    assert_eq!(err.kind(), "no_capability");

    k.stop().await;
    assert!(k.capabilities().is_empty());
}

#[tokio::test]
async fn a_stream_carries_bytes_between_two_plugins_and_has_two_ends() {
    let k = kernel();
    k.start(&[layer(LAYER_DEFAULT, BASE)]).await.unwrap();
    let ask = || k.invoke("cloudy.ask", json!({ "stream": "abc" }), "test");
    assert_eq!(ask().await.unwrap(), json!("cba"));
    assert_eq!(ask().await.unwrap(), json!("taken"), "the far end is taken once");
}

#[tokio::test]
async fn privacy_mode_refuses_third_party_plugins() {
    let k = kernel();
    let mode = r#"
[[entry]]
id = "kernel"
name = "kernel"
[entry.config]
privacy = "on-device"
"#;
    let reports = k
        .start(&[layer(LAYER_DEFAULT, BASE), layer(LAYER_USER, mode)])
        .await
        .unwrap();
    match &status(&reports, "cloudy").status {
        LoadStatus::Refused { why, .. } => assert_eq!(why, "privacy"),
        other => panic!("cloudy should be refused, got {other:?}"),
    }
    // Echo still runs, and is told what it is missing.
    let echo = status(&reports, "echo");
    assert_eq!(echo.status, LoadStatus::Started);
    assert_eq!(echo.missing, vec!["cloudy.ask".to_string()]);
    assert!(!k.capabilities().iter().any(|(_, c)| c.name == "cloudy.ask"));

    // The same plugin pointed at the device is allowed.
    let local = r#"
[[entry]]
id = "cloudy"
[entry.config]
local = true
"#;
    let reports = k
        .restart(&[
            layer(LAYER_DEFAULT, BASE),
            layer("preset", local),
            layer(LAYER_USER, mode),
        ])
        .await
        .unwrap();
    assert_eq!(status(&reports, "cloudy").status, LoadStatus::Started);
    assert_eq!(status(&reports, "cloudy").egress, Some(Egress::None));
}

#[tokio::test]
async fn contract_violations_are_refused() {
    let k = kernel();
    let rogue = r#"
[[entry]]
id = "rogue"
name = "rogue"

[[entry]]
id = "ghost"
name = "not-built"
"#;
    let reports = k.start(&[layer(LAYER_DEFAULT, rogue)]).await.unwrap();
    match &status(&reports, "rogue").status {
        LoadStatus::Refused { why, detail } => {
            assert_eq!(why, "contract");
            assert!(detail.contains("belongs to echo"), "{detail}");
        }
        other => panic!("rogue should be refused, got {other:?}"),
    }
    assert!(matches!(status(&reports, "ghost").status, LoadStatus::Failed { .. }));
}

#[test]
fn layers_merge_by_key_and_remember_where_values_came_from() {
    let user = r#"
[[entry]]
id = "echo"
[entry.config.limits]
hard = 5
"#;
    let evolved = r#"
[[entry]]
id = "echo"
[entry.config]
prefix = "learned: "
"#;
    let resolved = compose(&[
        layer(LAYER_DEFAULT, BASE),
        layer(LAYER_EVOLVED, evolved),
        layer(LAYER_USER, user),
    ])
    .unwrap();
    let echo = resolved.iter().find(|r| r.id == "echo").unwrap();
    assert_eq!(
        echo.config,
        json!({ "prefix": "learned: ", "limits": { "soft": 1, "hard": 5 } })
    );
    assert_eq!(echo.origin["prefix"], LAYER_EVOLVED);
    assert_eq!(echo.origin["limits.soft"], LAYER_DEFAULT);
    assert_eq!(echo.origin["limits.hard"], LAYER_USER);

    // A patch to an entry nobody declared is an error, not a silent new plugin.
    let orphan = "[[entry]]\nid = \"nope\"\n[entry.config]\na = 1\n";
    assert!(compose(&[layer(LAYER_USER, orphan)]).is_err());
}

#[test]
fn a_layer_can_be_edited_and_written_back() {
    let mut l = Layer::new(LAYER_USER);
    l.set("echo", &["limits", "hard"], json!(3));
    l.set("echo", &["prefix"], json!("x"));
    let text = l.to_toml().unwrap();
    assert_eq!(Layer::from_toml(LAYER_USER, &text).unwrap(), l);

    assert!(l.unset("echo", &["limits", "hard"]));
    assert!(!l.unset("echo", &["limits", "hard"]));
    assert_eq!(l.entries[0].config, Some(json!({ "prefix": "x" })));
    assert!(l.unset("echo", &["prefix"]));
    assert!(l.entries.is_empty());
}

#[tokio::test]
async fn the_evolved_layer_is_held_to_its_bounds() {
    let schema = serde_json::to_value(schemars::schema_for!(EchoConfig)).unwrap();
    let paths = evolvable_paths(&schema);
    assert!(paths.contains("prefix") && paths.contains("limits.soft"), "{paths:?}");
    assert!(!paths.contains("limits.hard"));
    assert!(paths.contains("named.*.soft") && !paths.contains("named.*.hard"), "{paths:?}");

    let evolved = r#"
[[entry]]
id = "kernel"
name = "kernel"
[entry.config]
privacy = "cloud"

[[entry]]
id = "cloudy"
disabled = true

[[entry]]
id = "echo"
[entry.config]
prefix = "learned "
[entry.config.limits]
soft = 7
hard = 99
[entry.config.named.night]
soft = 3
hard = 98
"#;
    let user = r#"
[[entry]]
id = "kernel"
name = "kernel"
[entry.config]
privacy = "self-hosted"
"#;
    let k = kernel();
    let reports = k
        .start(&[
            layer(LAYER_DEFAULT, BASE),
            layer(LAYER_EVOLVED, evolved),
            layer(LAYER_USER, user),
        ])
        .await
        .unwrap();

    assert_eq!(k.config().privacy, PrivacyMode::SelfHosted);
    // Learning could not disable a plugin; privacy refused it instead.
    assert!(matches!(status(&reports, "cloudy").status, LoadStatus::Refused { .. }));
    let echo = k.resolved().into_iter().find(|r| r.id == "echo").unwrap();
    assert_eq!(
        echo.config,
        json!({ "prefix": "learned ", "limits": { "soft": 7, "hard": 9 }, "named": { "night": { "soft": 3 } } })
    );
    let dropped = k.dropped_evolved().join("\n");
    assert!(dropped.contains("kernel"), "{dropped}");
    assert!(dropped.contains("limits.hard"), "{dropped}");
    assert!(dropped.contains("named.night.hard"), "{dropped}");
    assert!(dropped.contains("cloudy"), "{dropped}");
}

#[test]
fn messages_fall_back_by_language_then_english() {
    let i = I18n::new("zh-TW");
    i.add("en", "hello = Hello, { $name }\nonly-en = English only\n").unwrap();
    i.add("zh-CN", "hello = 你好，{ $name }\n").unwrap();
    i.add("ja", "hello = こんにちは、{ $name }\n").unwrap();
    let args = [("name", "Axon".into())];
    assert_eq!(i.t("hello", &args), "你好，Axon");
    assert_eq!(i.t_in("ja", "hello", &args), "こんにちは、Axon");
    assert_eq!(i.t_in("ja", "only-en", &[]), "English only");
    assert_eq!(i.t("missing-key", &[]), "missing-key");
}

#[test]
fn store_migrations_run_once() {
    let s = Store::memory().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    for _ in 0..2 {
        s.migrate("t", &["CREATE TABLE t_a (x INTEGER)", "INSERT INTO t_a VALUES (1)"])
            .unwrap();
        calls.fetch_add(1, Ordering::SeqCst);
    }
    s.migrate(
        "t",
        &[
            "CREATE TABLE t_a (x INTEGER)",
            "INSERT INTO t_a VALUES (1)",
            "INSERT INTO t_a VALUES (2)",
        ],
    )
    .unwrap();
    let n: i64 = s
        .with(|c| Ok(c.query_row("SELECT count(*) FROM t_a", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(n, 2);
}

#[test]
fn the_shipped_registry_is_consistent() {
    let reg = Registry::builtin();
    assert!(reg.self_check().is_empty(), "{:?}", reg.self_check());
}

#[tokio::test]
async fn a_learned_setting_that_breaks_a_plugin_is_set_aside() {
    // `soft` is a number; a learned string would keep echo from starting.
    let evolved = r#"
[[entry]]
id = "echo"
[entry.config]
prefix = "learned "
[entry.config.limits]
soft = "many"
"#;
    let k = kernel();
    let reports = k
        .start(&[layer(LAYER_DEFAULT, BASE), layer(LAYER_EVOLVED, evolved)])
        .await
        .unwrap();
    assert_eq!(status(&reports, "echo").status, LoadStatus::Started);
    let out = k.invoke("echo.say", json!({ "text": "hi" }), "test").await.unwrap();
    assert_eq!(out, json!({ "text": "> hi" }), "it runs as if nothing had been learned");
    let echo = k.resolved().into_iter().find(|r| r.id == "echo").unwrap();
    assert_eq!(echo.origin["prefix"], LAYER_DEFAULT);
    assert!(k.dropped_evolved().join("\n").contains("echo: learned settings set aside"));
}

#[tokio::test]
async fn a_settings_change_restarts_only_the_plugins_it_touches() {
    let k = kernel();
    k.start(&[layer(LAYER_DEFAULT, BASE)]).await.unwrap();
    let ask = || k.invoke("cloudy.ask", json!({ "stream": "abc" }), "test");
    let say = || k.invoke("echo.say", json!({ "text": "hi" }), "test");
    assert_eq!(ask().await.unwrap(), json!("cba"));
    // Echo's stream is taken until echo starts again and opens a new one.
    assert_eq!(ask().await.unwrap(), json!("taken"));

    let mut reloaded = k.subscribe("kernel.reloaded");
    let cloudy = r#"
[[entry]]
id = "cloudy"
[entry.config]
local = true
"#;
    let language = r#"
[[entry]]
id = "kernel"
name = "kernel"
[entry.config]
locale = "ja"
"#;
    k.restart(&[layer(LAYER_DEFAULT, BASE), layer(LAYER_USER, cloudy)]).await.unwrap();
    assert_eq!(reloaded.recv().await.unwrap().payload["restarted"], json!(["cloudy"]));
    assert_eq!(ask().await.unwrap(), json!("taken"), "echo kept running");

    k.restart(&[layer(LAYER_DEFAULT, BASE), layer(LAYER_USER, &format!("{cloudy}{language}"))]).await.unwrap();
    assert_eq!(reloaded.recv().await.unwrap().payload["restarted"], json!([]), "a new language restarts nothing");
    assert_eq!(k.i18n().locale(), "ja");

    let echo = "[[entry]]\nid = \"echo\"\n[entry.config]\nprefix = \"< \"\n";
    let reports = k
        .restart(&[layer(LAYER_DEFAULT, BASE), layer(LAYER_USER, &format!("{cloudy}{language}{echo}"))])
        .await
        .unwrap();
    assert_eq!(reloaded.recv().await.unwrap().payload["restarted"], json!(["echo"]));
    assert_eq!(status(&reports, "cloudy").status, LoadStatus::Started);
    assert!(status(&reports, "echo").missing.is_empty());
    assert_eq!(say().await.unwrap(), json!({ "text": "< hi" }));
    assert_eq!(ask().await.unwrap(), json!("cba"), "echo started again");

    // Its secrets changed: restarted though its config did not.
    let touched = BTreeSet::from(["cloudy".to_string()]);
    k.reload(&[layer(LAYER_DEFAULT, BASE), layer(LAYER_USER, &format!("{cloudy}{language}{echo}"))], &touched).await.unwrap();
    assert_eq!(reloaded.recv().await.unwrap().payload["restarted"], json!(["cloudy"]));
}
