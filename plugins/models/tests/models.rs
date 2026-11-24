//! The gateway against canned provider replies. Nothing leaves the process.

use axon_contracts::models::{self, ChatRequest, ChatResponse, Checked, Health, Message, RoleInfo, Stop, ToolCall, ToolSpec, Trouble};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{json, Kernel, Layer, Value};
use axon_models::Models;
use rig_core::http_client::DynHttpClient;
use rig_http::test_utils::{MockHttpResponse, SequencedHttpClient};

const CONFIG: &str = r#"
[[entry]]
id = "kernel"
name = "kernel"
[entry.config]
privacy = "PRIVACY"

[[entry]]
id = "models"
name = "models"
[entry.config]
retries = 1

[entry.config.providers.ds]
protocol = "openai"
base_url = "https://ds.invalid/v1"
headers = { "X-Title" = "Axon" }

[entry.config.providers.claude]
protocol = "anthropic"

[entry.config.providers.home]
protocol = "openai"
base_url = "http://192.168.1.5:8080/v1"
location = "self-hosted"

[entry.config.models.chat]
provider = "ds"
model = "ds-chat"
window = 64000
fallback = [{ provider = "claude", model = "claude-x" }]

[entry.config.models.wake]
provider = "WAKE_PROVIDER"
model = "small"

[entry.config.prices."ds/ds-chat"]
input = 2.0
output = 8.0
cached = 0.2
"#;

async fn kernel(http: &SequencedHttpClient, privacy: &str, wake_provider: &str) -> Kernel {
    let h = http.clone();
    let k = Kernel::builder()
        .plugin(move || Models::with_http(DynHttpClient::new(h.clone())))
        .build()
        .unwrap();
    k.secrets().set("models/providers.ds.api_key", "sk-ds").unwrap();
    k.secrets().set("models/providers.claude.api_key", "sk-claude").unwrap();
    let text = CONFIG.replace("PRIVACY", privacy).replace("WAKE_PROVIDER", wake_provider);
    k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    k
}

fn openai_reply(content: Value, tool_calls: Value, finish: &str) -> MockHttpResponse {
    MockHttpResponse::success(
        json!({
            "id": "c1", "object": "chat.completion", "created": 1, "model": "ds-chat",
            "choices": [{ "index": 0, "finish_reason": finish,
                "message": { "role": "assistant", "content": content, "tool_calls": tool_calls } }],
            "usage": { "prompt_tokens": 1000, "completion_tokens": 50, "total_tokens": 1050,
                "prompt_tokens_details": { "cached_tokens": 600 } }
        })
        .to_string(),
    )
}

fn request() -> ChatRequest {
    let mut asked = Message::assistant("");
    asked.tool_calls = vec![ToolCall { id: "call_1".into(), name: "mail_search".into(), arguments: json!({ "text": "lease" }) }];
    ChatRequest {
        role: "chat".into(),
        messages: vec![
            Message::system("You are Axon."),
            Message::user("Did the landlord reply?"),
            asked,
            Message::tool("call_1", "[]"),
        ],
        tools: vec![ToolSpec {
            name: "mail_search".into(),
            description: "Search mail.".into(),
            input_schema: json!({ "type": "object", "properties": { "text": { "type": "string" } } }),
        }],
        max_tokens: Some(300),
        temperature: None,
        stream: false,
        purpose: "chat".into(),
    }
}

async fn chat(k: &Kernel, req: &ChatRequest) -> axon_kernel::Result<ChatResponse> {
    let out = k.invoke(models::CHAT, serde_json::to_value(req).unwrap(), "test").await?;
    Ok(serde_json::from_value(out).unwrap())
}

#[tokio::test]
async fn a_chat_call_reaches_the_provider_and_comes_back_in_the_contract() {
    let http = SequencedHttpClient::new([openai_reply(
        Value::Null,
        json!([{ "id": "call_2", "type": "function", "function": { "name": "mail_read", "arguments": "{\"id\":\"7\"}" } }]),
        "tool_calls",
    )]);
    let k = kernel(&http, "cloud", "ds").await;
    let mut spent = k.subscribe(models::TOPIC_SPENT);
    let res = chat(&k, &request()).await.unwrap();

    assert_eq!(res.stop, Stop::ToolCalls);
    assert_eq!(res.message.tool_calls[0].name, "mail_read");
    assert_eq!(res.message.tool_calls[0].arguments, json!({ "id": "7" }));
    assert_eq!((res.usage.input, res.usage.output, res.usage.cached), (1000, 50, 600));
    assert_eq!((res.provider.as_str(), res.model.as_str()), ("ds", "ds-chat"));

    let sent = &http.requests()[0];
    assert_eq!(sent.uri, "https://ds.invalid/v1/chat/completions");
    assert_eq!(sent.headers["authorization"], "Bearer sk-ds");
    assert_eq!(sent.headers["x-title"], "Axon");
    let body: Value = serde_json::from_slice(&sent.body).unwrap();
    assert_eq!(body["model"], "ds-chat");
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][2]["tool_calls"][0]["function"]["name"], "mail_search");
    assert_eq!(body["messages"][3]["tool_call_id"], "call_1");
    assert_eq!(body["tools"][0]["function"]["name"], "mail_search");

    // 400 fresh input at $2, 600 cached at $0.2, 50 output at $8, per million.
    let ev = spent.recv().await.unwrap();
    let usd = ev.payload["usd"].as_f64().unwrap();
    assert!((usd - (400.0 * 2.0 + 600.0 * 0.2 + 50.0 * 8.0) / 1e6).abs() < 1e-12);
    let report: Value = k.invoke(models::SPEND, json!({ "since": 0, "purpose": "chat" }), "ui").await.unwrap();
    assert_eq!((report["calls"].as_u64(), report["usage"]["input"].as_u64()), (Some(1), Some(1000)));
    // Model by model, and whether a price was known.
    assert_eq!(report["by"][0]["model"], "ds-chat");
    assert_eq!((report["by"][0]["calls"].as_u64(), report["by"][0]["priced"].as_bool()), (Some(1), Some(true)));
    let none: Value = k.invoke(models::SPEND, json!({ "since": 0, "purpose": "wake" }), "ui").await.unwrap();
    assert_eq!(none["calls"], 0);
}

#[tokio::test]
async fn a_passing_failure_is_retried_and_a_lasting_one_falls_back() {
    let anthropic = json!({
        "id": "m1", "type": "message", "role": "assistant", "model": "claude-x",
        "content": [{ "type": "text", "text": "from the fallback" }],
        "stop_reason": "end_turn", "usage": { "input_tokens": 10, "output_tokens": 5 }
    });
    let http = SequencedHttpClient::new([
        MockHttpResponse::error(rig_core::http_client::StatusCode::TOO_MANY_REQUESTS, "slow down"),
        MockHttpResponse::error(rig_core::http_client::StatusCode::SERVICE_UNAVAILABLE, "still busy"),
        MockHttpResponse::success(anthropic.to_string()),
    ]);
    let k = kernel(&http, "cloud", "ds").await;
    let res = chat(&k, &request()).await.unwrap();
    assert_eq!((res.message.content.as_str(), res.stop), ("from the fallback", Stop::End));
    assert_eq!((res.provider.as_str(), res.model.as_str()), ("claude", "claude-x"));

    let sent = http.requests();
    assert_eq!(sent.len(), 3, "one try, one retry, then the fallback");
    assert!(sent[2].uri.ends_with("/v1/messages"));
    assert_eq!(sent[2].headers["x-api-key"], "sk-claude");
    let body: Value = serde_json::from_slice(&sent[2].body).unwrap();
    assert_eq!(body["max_tokens"], 300);
    // The tool result went to Anthropic as a tool_result block naming its call.
    assert_eq!(body["messages"][2]["content"][0]["tool_use_id"], "call_1");
}

#[tokio::test]
async fn a_rejected_key_is_not_retried_and_the_error_names_every_attempt() {
    let http = SequencedHttpClient::new([
        MockHttpResponse::error(rig_core::http_client::StatusCode::UNAUTHORIZED, "bad key"),
        MockHttpResponse::error(rig_core::http_client::StatusCode::BAD_REQUEST, "bad request"),
    ]);
    let k = kernel(&http, "cloud", "ds").await;
    let err = chat(&k, &request()).await.unwrap_err().to_string();
    assert_eq!(http.requests().len(), 2);
    assert!(err.contains("ds/ds-chat") && err.contains("claude/claude-x"), "{err}");
}

async fn health(k: &Kernel) -> Health {
    serde_json::from_value(k.invoke(models::HEALTH, json!({}), "ui").await.unwrap()).unwrap()
}

#[tokio::test]
async fn a_failing_provider_is_kept_with_why_until_it_works_and_a_check_asks_once() {
    use rig_core::http_client::StatusCode;
    let http = SequencedHttpClient::new([
        // chat: the key is refused, the fallback has no credit left.
        MockHttpResponse::error(StatusCode::UNAUTHORIZED, "invalid api key"),
        MockHttpResponse::error(StatusCode::PAYMENT_REQUIRED, "insufficient balance"),
        // check: once, no retry, no fallback.
        MockHttpResponse::error(StatusCode::TOO_MANY_REQUESTS, "slow down"),
        // check again: it works, and ds is well again.
        openai_reply(json!("OK"), Value::Null, "stop"),
    ]);
    let k = kernel(&http, "cloud", "ds").await;
    let mut changed = k.subscribe(models::TOPIC_HEALTH);
    assert!(health(&k).await.failing.is_empty());

    chat(&k, &request()).await.unwrap_err();
    let h = health(&k).await;
    let why: Vec<_> = h.failing.iter().map(|f| (f.provider.as_str(), f.trouble)).collect();
    assert!(why.contains(&("ds", Trouble::Key)) && why.contains(&("claude", Trouble::Quota)), "{why:?}");
    assert!(h.failing.iter().any(|f| f.detail.contains("invalid api key")));
    assert_eq!(changed.recv().await.unwrap().topic, models::TOPIC_HEALTH);

    let c: Checked = serde_json::from_value(k.invoke(models::CHECK, json!({}), "ui").await.unwrap()).unwrap();
    assert_eq!((c.ok, c.provider.as_str(), c.trouble), (false, "ds", Some(Trouble::Busy)));
    assert_eq!(http.requests().len(), 3, "a check is not retried and does not fall back");

    let c: Checked = serde_json::from_value(k.invoke(models::CHECK, json!({ "role": "chat" }), "ui").await.unwrap()).unwrap();
    assert!(c.ok, "{c:?}");
    let body: Value = serde_json::from_slice(&http.requests()[3].body).unwrap();
    assert_eq!(body["max_tokens"], 16);
    let left: Vec<_> = health(&k).await.failing.into_iter().map(|f| f.provider).collect();
    assert_eq!(left, ["claude"]);
}

#[tokio::test]
async fn a_streamed_reply_arrives_as_deltas_and_as_the_result() {
    let chunk = |delta: Value, finish: Value| {
        format!(
            "data: {}\n\n",
            json!({ "id": "c1", "object": "chat.completion.chunk", "created": 1, "model": "ds-chat",
                "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] })
        )
    };
    let sse = [
        chunk(json!({ "role": "assistant", "content": "Hel" }), Value::Null),
        chunk(json!({ "content": "lo" }), Value::Null),
        chunk(json!({}), json!("stop")),
        format!(
            "data: {}\n\n",
            json!({ "id": "c1", "object": "chat.completion.chunk", "created": 1, "model": "ds-chat", "choices": [],
                "usage": { "prompt_tokens": 7, "completion_tokens": 2, "total_tokens": 9 } })
        ),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    let http = SequencedHttpClient::new([MockHttpResponse::success_typed(sse, "text/event-stream")]);
    let k = kernel(&http, "cloud", "ds").await;
    let mut deltas = k.subscribe(models::TOPIC_DELTA);
    let mut req = request();
    req.stream = true;
    let res = chat(&k, &req).await.unwrap();
    assert_eq!(res.message.content, "Hello");
    assert_eq!((res.usage.input, res.usage.output), (7, 2));
    let mut text = String::new();
    while text != "Hello" {
        text.push_str(deltas.recv().await.unwrap().payload["text"].as_str().unwrap());
    }
}

#[tokio::test]
async fn roles_fall_back_to_chat_and_report_their_window() {
    let http = SequencedHttpClient::new([openai_reply(json!("ok"), Value::Null, "stop")]);
    let k = kernel(&http, "cloud", "ds").await;
    let roles: Vec<RoleInfo> =
        serde_json::from_value(k.invoke(models::ROLES, json!({}), "context").await.unwrap()).unwrap();
    let chat_role = roles.iter().find(|r| r.role == "chat").unwrap();
    assert_eq!((chat_role.window, chat_role.local), (64000, false));

    let mut req = request();
    req.role = "reflect".into(); // not configured
    assert_eq!(chat(&k, &req).await.unwrap().model, "ds-chat");
}

#[tokio::test]
async fn the_privacy_mode_decides_which_providers_may_be_configured() {
    let http = SequencedHttpClient::new([]);
    // Self-hosted mode with a third-party provider behind a role: the gateway does not start.
    let k = kernel(&http, "self-hosted", "home").await;
    let report = k.reports().into_iter().find(|r| r.id == "models").unwrap();
    let status = serde_json::to_value(&report.status).unwrap();
    assert_eq!((status["state"].as_str(), status["why"].as_str()), (Some("refused"), Some("privacy")));
    assert!(chat(&k, &request()).await.is_err());
    assert!(http.requests().is_empty(), "nothing was sent anywhere");
}

/// Stands where `models-local` is: answers `local.chat` with what the test set, saying
/// it word by word under the call's id first.
#[derive(Clone, Default)]
struct Inside {
    /// `None`: the model is not on the device.
    words: std::sync::Arc<std::sync::Mutex<Option<Vec<&'static str>>>>,
    asked: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}

#[axon_kernel::async_trait]
impl axon_kernel::Plugin for Inside {
    fn manifest(&self) -> axon_kernel::Manifest {
        axon_kernel::Manifest {
            name: "models-local".into(),
            version: "0".into(),
            provides: vec![axon_contracts::local::CHAT.into()],
            emits: vec![axon_contracts::local::TOPIC_DELTA.into()],
            ..Default::default()
        }
    }

    async fn start(&self, ctx: axon_kernel::Ctx) -> axon_kernel::Result<()> {
        let (me, c) = (self.clone(), ctx.clone());
        ctx.provide(axon_kernel::capability::FnCapability::new(
            axon_contracts::local::CHAT,
            "stand-in",
            move |args: Value, cx: axon_kernel::capability::CallCx| {
                let (me, c) = (me.clone(), c.clone());
                async move {
                    me.asked.lock().unwrap().push(args.clone());
                    let Some(words) = me.words.lock().unwrap().clone() else {
                        return Err(axon_kernel::Error::Refused("Small 1B is not on this device yet.".into()));
                    };
                    // Someone else's words, under another id, are on the bus too.
                    c.emit_following(axon_contracts::local::TOPIC_DELTA, "another-call", json!({ "text": "NOT MINE" }))?;
                    if args["stream"] == true {
                        for word in &words {
                            c.emit_following(axon_contracts::local::TOPIC_DELTA, cx.corr.as_deref().unwrap(), json!({ "text": word }))?;
                        }
                    }
                    Ok(json!({ "message": { "role": "assistant", "content": words.concat() }, "stop": "end",
                               "usage": { "input": 40, "output": 3, "cached": 30 } }))
                }
            },
        ))
    }
}

const INSIDE: &str = r#"
[[entry]]
id = "kernel"
name = "kernel"
[entry.config]
privacy = "PRIVACY"

[[entry]]
id = "local"
name = "models-local"

[[entry]]
id = "models"
name = "models"

[entry.config.providers.device]
protocol = "local"

[entry.config.providers.ds]
protocol = "openai"
base_url = "https://ds.invalid/v1"

[entry.config.models.chat]
provider = "device"
model = "small"
temperature = 0.2
FALLBACK
"#;

async fn inside(http: &SequencedHttpClient, privacy: &str, fallback: &str) -> (Kernel, Inside) {
    let (h, stand_in) = (http.clone(), Inside::default());
    let s = stand_in.clone();
    let k = Kernel::builder()
        .plugin(move || s.clone())
        .plugin(move || Models::with_http(DynHttpClient::new(h.clone())))
        .build()
        .unwrap();
    k.secrets().set("models/providers.ds.api_key", "sk-ds").unwrap();
    let text = INSIDE.replace("PRIVACY", privacy).replace("FALLBACK", fallback);
    k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    (k, stand_in)
}

#[tokio::test]
async fn a_model_inside_the_app_is_asked_without_the_network_even_when_nothing_may_leave() {
    let http = SequencedHttpClient::new([]);
    let (k, stand_in) = inside(&http, "on-device", "").await;
    *stand_in.words.lock().unwrap() = Some(vec!["Not ", "yet", "."]);
    let roles: Vec<RoleInfo> = serde_json::from_value(k.invoke(models::ROLES, json!({}), "ui").await.unwrap()).unwrap();
    assert!(roles.iter().find(|r| r.role == "chat").unwrap().local);

    let mut deltas = k.subscribe(models::TOPIC_DELTA);
    let mut spent = k.subscribe(models::TOPIC_SPENT);
    let mut req = request();
    req.stream = true;
    let res = chat(&k, &req).await.unwrap();
    assert_eq!((res.message.content.as_str(), res.stop, res.provider.as_str(), res.model.as_str()), ("Not yet.", Stop::End, "device", "small"));
    assert_eq!((res.usage.input, res.usage.output, res.usage.cached), (40, 3, 30));
    // Its words reach the listeners as the gateway's own, and only its words.
    let mut text = String::new();
    while text != "Not yet." {
        text.push_str(deltas.recv().await.unwrap().payload["text"].as_str().unwrap());
    }
    // It was asked with the whole request and the role's temperature.
    let asked = stand_in.asked.lock().unwrap()[0].clone();
    assert_eq!((asked["model"].as_str(), asked["max_tokens"].as_u64(), asked["stream"].as_bool()), (Some("small"), Some(300), Some(true)));
    assert!((asked["temperature"].as_f64().unwrap() - 0.2).abs() < 1e-6);
    assert_eq!((asked["messages"].as_array().unwrap().len(), asked["tools"][0]["name"].as_str()), (4, Some("mail_search")));
    // The ledger has the call, at no price.
    let ev = spent.recv().await.unwrap();
    assert_eq!((ev.payload["provider"].as_str(), ev.payload["usd"].as_f64()), (Some("device"), None));

    // Without streaming nothing is passed on.
    req.stream = false;
    chat(&k, &req).await.unwrap();
    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), deltas.recv()).await.is_err());

    // A model that is not there says so; the error carries its words.
    *stand_in.words.lock().unwrap() = None;
    let err = chat(&k, &req).await.unwrap_err().to_string();
    assert!(err.contains("device/small") && err.contains("not on this device yet"), "{err}");
}

#[tokio::test]
async fn a_model_inside_the_app_can_fall_back_to_one_outside() {
    let http = SequencedHttpClient::new([openai_reply(json!("from outside"), Value::Null, "stop")]);
    let (k, stand_in) = inside(&http, "cloud", "fallback = [{ provider = \"ds\", model = \"ds-chat\" }]").await;
    let res = chat(&k, &request()).await.unwrap();
    assert_eq!((res.message.content.as_str(), res.provider.as_str()), ("from outside", "ds"));
    // Asked once: a model that is missing is not asked again.
    assert_eq!(stand_in.asked.lock().unwrap().len(), 1);

    // With that fallback configured, the on-device mode does not start the gateway.
    let (k, _) = inside(&http, "on-device", "fallback = [{ provider = \"ds\", model = \"ds-chat\" }]").await;
    let report = k.reports().into_iter().find(|r| r.id == "models").unwrap();
    assert_eq!(serde_json::to_value(&report.status).unwrap()["why"].as_str(), Some("privacy"));
}
