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
    for id in ["models", "judge", "context", "memory", "notify", "agent", "scheduler", "wake", "mail"] {
        let p = plugin(&state, id);
        assert_eq!(p["state"], "started", "{p}");
        assert!(p["schema"].is_object(), "{id} has a settings schema");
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
