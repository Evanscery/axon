use axon_host::{Host, Options};
use axon_kernel::{json, Value};
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("axon-host-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn plugin<'a>(state: &'a Value, id: &str) -> &'a Value {
    state["plugins"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap_or_else(|| panic!("no {id} in {state}"))
}

#[tokio::test]
async fn a_fresh_install_starts_every_plugin_and_waits_for_the_wizard() {
    let d = dir("fresh");
    let host = Host::open(Options { locale: Some("ja".into()), ..Options::new(&d) }).await.unwrap();
    let state = host.call("state", Value::Null).await.unwrap();
    assert_eq!((state["ready"].as_bool(), state["locale"].as_str(), state["privacy"].as_str()), (Some(false), Some("ja"), Some("cloud")));
    for id in ["models", "local", "judge", "context", "memory", "notify", "agent", "scheduler", "wake", "mail"] {
        let p = plugin(&state, id);
        assert_eq!(p["state"], "started", "{p}");
        assert!(p["schema"].is_object(), "{id} has a settings schema");
    }
    for id in ["config", "skills", "reflect", "sip", "voice", "mcp"] {
        assert_eq!(plugin(&state, id)["state"], "started", "{id}");
    }
    let presets = host.call("presets", Value::Null).await.unwrap();
    assert!(presets.as_array().unwrap().iter().any(|p| p["id"] == "deepseek"));
    host.close().await;
    let _ = std::fs::remove_dir_all(d);
}

#[tokio::test]
async fn the_wizard_picks_the_models_and_keys_never_show_or_land_in_a_layer() {
    let d = dir("setup");
    let host = Host::open(Options::new(&d)).await.unwrap();
    let state = host.call("setup", json!({ "provider": "openrouter", "api_key": " sk-test-123 " })).await.unwrap();
    assert_eq!(state["ready"], true);
    let models = plugin(&state, "models");
    assert_eq!(models["config"]["models"]["chat"]["provider"], "openrouter");
    assert_eq!(models["origin"]["models.chat.model"], "preset");
    assert_eq!(models["secrets"], json!(["providers.openrouter.api_key"]));
    // OpenRouter also serves the judge model, with the same key.
    let judge = plugin(&state, "judge");
    assert_eq!((judge["config"]["backend"].as_str(), judge["secrets"][0].as_str()), (Some("jev"), Some("api_key")));
    assert!(!state.to_string().contains("sk-test-123"));
    for layer in ["preset.toml", "user.toml"] {
        let text = std::fs::read_to_string(d.join(layer)).unwrap_or_default();
        assert!(!text.contains("sk-test-123"), "{layer}");
    }

    // The user's own server: address and model come from the wizard.
    let state = host
        .call("setup", json!({ "provider": "own", "base_url": "http://192.168.1.5:8080/v1", "main": "qwen3.5:4b" }))
        .await
        .unwrap();
    let models = plugin(&state, "models");
    assert_eq!(models["config"]["providers"]["own"]["base_url"], "http://192.168.1.5:8080/v1");
    assert_eq!(models["config"]["models"]["compact"], json!({ "provider": "own", "model": "qwen3.5:4b" }));
    assert_eq!(plugin(&state, "judge")["config"]["backend"], "model");
    assert!(host.call("setup", json!({ "provider": "own" })).await.is_err());

    // Inside the app: one model for every role, judging by itself, no key; the files
    // go to the app's folder.
    let state = host.call("setup", json!({ "provider": "device", "main": "qwen3.5-0.8b" })).await.unwrap();
    let models = plugin(&state, "models");
    for role in ["chat", "compact", "judge"] {
        assert_eq!(models["config"]["models"][role], json!({ "provider": "device", "model": "qwen3.5-0.8b" }), "{role}");
    }
    let judge = plugin(&state, "judge");
    assert_eq!((judge["config"]["backend"].as_str(), judge["config"]["model"].as_str()), (Some("local"), Some("qwen3.5-0.8b")));
    let local = plugin(&state, "local");
    assert_eq!(local["state"], "started", "{local}");
    assert_eq!(local["config"]["dir"].as_str(), Some(d.join("models").to_string_lossy().as_ref()));
    let offered = host.call("invoke", json!({ "capability": "local.models", "arguments": {} })).await.unwrap();
    assert_eq!(offered[0]["id"], "qwen3.5-0.8b");
    assert_eq!((offered[0]["state"].as_str(), offered[0]["runnable"].as_bool()), (Some("absent"), Some(true)));
    assert!(host.call("setup", json!({ "provider": "nope" })).await.is_err());
    host.close().await;
    let _ = std::fs::remove_dir_all(d);
}

#[tokio::test]
async fn settings_are_the_users_layer_and_survive_a_restart() {
    let d = dir("apply");
    let host = Host::open(Options::new(&d)).await.unwrap();
    let state = host
        .call(
            "apply",
            json!({
                "changes": [
                    { "id": "kernel", "path": ["locale"], "value": "zh-CN" },
                    { "id": "memory", "path": ["profile_chars"], "value": 900 },
                    { "id": "mail", "disabled": true }
                ],
                "secrets": [{ "id": "mail", "field": "accounts.home.password", "value": "app-password" }]
            }),
        )
        .await
        .unwrap();
    assert_eq!(state["locale"], "zh-CN");
    assert_eq!(plugin(&state, "memory")["origin"]["profile_chars"], "user");
    assert_eq!(plugin(&state, "mail")["state"], "disabled");
    assert_eq!(plugin(&state, "mail")["secrets"], json!(["accounts.home.password"]));
    host.close().await;

    let host = Host::open(Options::new(&d)).await.unwrap();
    let state = host.call("state", Value::Null).await.unwrap();
    assert_eq!((state["locale"].as_str(), plugin(&state, "memory")["config"]["profile_chars"].as_i64()), (Some("zh-CN"), Some(900)));

    // Back to the default; the plugin on again; the secret deleted.
    let state = host
        .call(
            "apply",
            json!({
                "changes": [{ "id": "memory", "path": ["profile_chars"] }, { "id": "mail", "disabled": null }],
                "secrets": [{ "id": "mail", "field": "accounts.home.password", "value": "" }]
            }),
        )
        .await
        .unwrap();
    assert!(plugin(&state, "memory")["config"].get("profile_chars").is_none());
    assert_eq!(plugin(&state, "mail")["state"], "started");
    assert_eq!(plugin(&state, "mail")["secrets"], json!([]));
    host.close().await;
    let _ = std::fs::remove_dir_all(d);
}

#[tokio::test]
async fn the_interface_acts_as_the_user_not_as_the_model() {
    let d = dir("invoke");
    let host = Host::open(Options::new(&d)).await.unwrap();
    let call = |capability: &str, arguments: Value| host.call("invoke", json!({ "capability": capability, "arguments": arguments }));
    let state = call("memory.remember", json!({ "text": "Prefers short replies." })).await.unwrap();
    assert_eq!(state["profile"][0]["by"], "ui");
    let task = call("schedule.add", json!({ "title": "Inbox", "when": { "cron": "0 8 * * 1-5" }, "prompt": "Summarise." })).await.unwrap();
    assert_eq!(task["by"], "user");
    // Nothing but a model run writes a notification.
    let err = call("notify.send", json!({ "urgency": "normal", "title": "t", "body": "b" })).await.unwrap_err();
    assert!(err.to_string().contains("only a model run"), "{err}");
    assert!(host.call("nope", Value::Null).await.is_err());
    host.close().await;
    let _ = std::fs::remove_dir_all(d);
}

/// What a plugin asks of the settings door, as the reflect plugin would.
async fn evolve(host: &Host, changes: Value) -> Vec<Value> {
    let out = host.kernel().invoke("config.evolve", json!({ "changes": changes }), "reflect").await.unwrap();
    out.as_array().unwrap().clone()
}

async fn immediate(host: &Host) -> Value {
    host.kernel().invoke("wake.level", json!({}), "ui").await.unwrap()["thresholds"].clone()
}

#[tokio::test]
async fn what_the_assistant_learns_stays_within_bounds_and_takes_effect_by_itself() {
    let d = dir("learn");
    let host = Host::open(Options::new(&d)).await.unwrap();
    // The user gave one sender a weight themselves.
    host.call("apply", json!({ "changes": [{ "id": "wake", "path": ["priors", "boss@corp.test"], "value": 0.2 }] }))
        .await
        .unwrap();

    let out = evolve(
        &host,
        json!([
            { "id": "wake", "path": ["levels", "standard", "immediate"], "value": 0.8 },
            // A budget is the user's alone, and so is the privacy mode.
            { "id": "wake", "path": ["levels", "standard", "daily_tokens"], "value": 9_000_000 },
            { "id": "kernel", "path": ["privacy"], "value": "cloud" },
            { "id": "models", "path": ["providers", "x", "base_url"], "value": "http://elsewhere.test" },
            // What the user set is not overridden.
            { "id": "wake", "path": ["priors", "boss@corp.test"], "value": -0.3 },
            { "id": "wake", "path": ["priors", "news@shop.test"], "value": -0.18 },
            { "id": "nope", "path": ["x"], "value": 1 },
            { "id": "wake", "path": [], "value": {} },
        ]),
    )
    .await;
    let results: Vec<&str> = out.iter().map(|o| o["result"].as_str().unwrap()).collect();
    assert_eq!(results, ["applied", "bounds", "bounds", "bounds", "shadowed", "applied", "bounds", "bounds"]);
    let learned = std::fs::read_to_string(d.join("evolved.toml")).unwrap();
    assert!(learned.contains("immediate = 0.8") && !learned.contains("daily_tokens"), "{learned}");
    assert!(!std::fs::read_to_string(d.join("user.toml")).unwrap().contains("news@shop.test"));

    let entry = host.kernel().invoke("config.get", json!({ "id": "wake" }), "reflect").await.unwrap();
    assert_eq!(
        entry["learned"],
        json!({ "levels": { "standard": { "immediate": 0.8 } }, "priors": { "news@shop.test": -0.18 } })
    );
    assert_eq!(entry["origin"]["levels.standard.immediate"], "evolved");
    assert_eq!(entry["origin"]["priors.boss@corp.test"], "user");
    assert_eq!(entry["config"]["priors"], json!({ "boss@corp.test": 0.2, "news@shop.test": -0.18 }));

    // It is in use a moment later, once nothing is running; the rest of the level
    // keeps its defaults.
    assert_eq!(immediate(&host).await["immediate"], 0.75);
    let mut now = immediate(&host).await;
    for _ in 0..100 {
        if now["immediate"] == 0.8 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        now = immediate(&host).await;
    }
    assert_eq!((now["immediate"].as_f64(), now["batch"].as_f64()), (Some(0.8), Some(0.45)));

    // What it held before comes back with the answer, so the change can be undone.
    let out = evolve(&host, json!([{ "id": "wake", "path": ["levels", "standard", "immediate"] }])).await;
    assert_eq!((out[0]["result"].as_str(), out[0]["before"].as_f64()), (Some("applied"), Some(0.8)));
    host.close().await;

    // What was learned is still there the next time.
    let host = Host::open(Options::new(&d)).await.unwrap();
    let entry = host.kernel().invoke("config.get", json!({ "id": "wake" }), "reflect").await.unwrap();
    assert_eq!(entry["learned"]["priors"], json!({ "news@shop.test": -0.18 }));
    assert_eq!(immediate(&host).await["immediate"], 0.75);
    host.close().await;
    let _ = std::fs::remove_dir_all(d);
}
