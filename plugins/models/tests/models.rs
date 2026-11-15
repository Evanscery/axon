//! The gateway against canned provider replies. Nothing leaves the process.

use axon_contracts::models::{self, ChatRequest, ChatResponse, Message, RoleInfo, Stop, ToolCall, ToolSpec};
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
