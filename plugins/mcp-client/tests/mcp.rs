//! The plugin against a real MCP server (rmcp's, over Streamable HTTP on loopback).

use axon_contracts::mcp::{self, State};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{Kernel, Layer, MemorySecrets, SecretStore};
use axon_mcp_client::McpClient;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult, PaginatedRequestParams,
    ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::{session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData as McpError, Peer, RoleServer, ServerHandler};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

// ── The server ──────────────────────────────────────────────────────────────────────

#[derive(Clone, Default)]
struct Fake {
    tools: Arc<Mutex<Vec<&'static str>>>,
    /// Who listed the tools, to tell them the tools changed.
    peers: Arc<Mutex<Vec<Peer<RoleServer>>>>,
    /// `Authorization` of each request.
    auth: Arc<Mutex<Vec<String>>>,
    /// Turns away requests without a token it knows: `sesame`, or the one its sign-in gives.
    locked: bool,
}

fn tool(name: &'static str) -> Tool {
    let schema = json!({ "type": "object", "properties": { "text": { "type": "string" } } });
    Tool::new(name, format!("The {name} tool."), Arc::new(schema.as_object().unwrap().clone()))
}

impl ServerHandler for Fake {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_tool_list_changed().build())
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        cx: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        self.peers.lock().unwrap().push(cx.peer.clone());
        Ok(ListToolsResult::with_all_items(self.tools.lock().unwrap().iter().map(|n| tool(n)).collect()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let text = request.arguments.as_ref().and_then(|a| a.get("text")).and_then(Value::as_str).unwrap_or("").to_string();
        let result = match request.name.as_ref() {
            "echo" => CallToolResult::success(vec![ContentBlock::text(format!("echo: {text}"))]),
            "broken" => CallToolResult::error(vec![ContentBlock::text("the printer is on fire")]),
            "slow" => {
                tokio::time::sleep(Duration::from_secs(10)).await;
                CallToolResult::success(vec![])
            }
            _ => CallToolResult::success(vec![ContentBlock::text("?")]),
        };
        Ok(result.into())
    }
}

struct Running {
    url: String,
    stop: CancellationToken,
}

/// Serves `fake` at `port` (0: any free one).
async fn serve(fake: Fake, port: u16) -> Running {
    let stop = CancellationToken::new();
    let config = StreamableHttpServerConfig::default()
        .with_sse_keep_alive(Some(Duration::from_millis(200)))
        .with_cancellation_token(stop.child_token());
    let service: StreamableHttpService<Fake, LocalSessionManager> = StreamableHttpService::new(
        {
            let fake = fake.clone();
            move || Ok(fake.clone())
        },
        Arc::new(LocalSessionManager::default()),
        config,
    );
    let (auth, locked) = (fake.auth.clone(), fake.locked);
    let router = axum::Router::new().nest_service("/mcp", service).layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let auth = auth.clone();
            async move {
                let header = request.headers().get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                auth.lock().unwrap().push(header.clone());
                if locked && !["Bearer sesame", "Bearer tok-1"].contains(&header.as_str()) {
                    use axum::response::IntoResponse;
                    return (axum::http::StatusCode::UNAUTHORIZED, [("www-authenticate", "Bearer")]).into_response();
                }
                next.run(request).await
            }
        },
    ))
    .merge(authorization_server());
    let mut listener = None;
    for _ in 0..100 {
        match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => {
                listener = Some(l);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
    let listener = listener.expect("the port is free again");
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let ct = stop.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).with_graceful_shutdown(async move { ct.cancelled_owned().await }).await;
    });
    Running { url, stop }
}

/// The service's sign-in, as MCP has it (OAuth 2.1): metadata, registration of the app,
/// a consent page that agrees at once, and the token.
fn authorization_server() -> axum::Router {
    use axum::extract::Query;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::Json;
    fn base(headers: &HeaderMap) -> String {
        format!("http://{}", headers.get("host").unwrap().to_str().unwrap())
    }
    let resource = |headers: HeaderMap| async move {
        Json(json!({ "resource": format!("{}/mcp", base(&headers)), "authorization_servers": [base(&headers)] }))
    };
    axum::Router::new()
        .route("/.well-known/oauth-protected-resource/mcp", get(resource))
        .route("/.well-known/oauth-protected-resource", get(resource))
        .route(
            "/.well-known/oauth-authorization-server",
            get(|headers: HeaderMap| async move {
                let b = base(&headers);
                Json(json!({
                    "issuer": b,
                    "authorization_endpoint": format!("{b}/authorize"),
                    "token_endpoint": format!("{b}/token"),
                    "registration_endpoint": format!("{b}/register"),
                    "response_types_supported": ["code"],
                    "grant_types_supported": ["authorization_code", "refresh_token"],
                    "code_challenge_methods_supported": ["S256"],
                    "token_endpoint_auth_methods_supported": ["none"],
                }))
            }),
        )
        .route(
            "/register",
            post(|Json(body): Json<Value>| async move {
                let client = json!({ "client_id": "axon-test", "client_name": body["client_name"], "redirect_uris": body["redirect_uris"] });
                (StatusCode::CREATED, Json(client))
            }),
        )
        .route(
            "/authorize",
            get(|Query(q): Query<std::collections::HashMap<String, String>>| async move {
                assert_eq!(q.get("code_challenge_method").map(String::as_str), Some("S256"));
                let back = format!("{}?code=c-1&state={}", q["redirect_uri"], q["state"]);
                (StatusCode::FOUND, [("location", back)])
            }),
        )
        .route(
            "/token",
            post(|| async {
                Json(json!({ "access_token": "tok-1", "token_type": "Bearer", "expires_in": 3600, "refresh_token": "r-1" }))
            }),
        )
}

// ── The app ─────────────────────────────────────────────────────────────────────────

async fn app(servers: Value, extra: &str) -> (Kernel, axon_kernel::Subscription) {
    let secrets = Arc::new(MemorySecrets::default());
    secrets.set("mcp/servers.notes.token", "sesame").unwrap();
    secrets.set("mcp/servers.wrongkey.token", "nope").unwrap();
    app_with(secrets, servers, extra).await
}

async fn app_with(secrets: Arc<MemorySecrets>, servers: Value, extra: &str) -> (Kernel, axon_kernel::Subscription) {
    let k = Kernel::builder().secrets(secrets).plugin(McpClient::default).build().unwrap();
    let states = k.subscribe(mcp::TOPIC_SERVER);
    let text = format!(
        "[[entry]]\nid = \"mcp\"\nname = \"mcp-client\"\n[entry.config]\nretry_seconds = 5\ncall_seconds = 2\ncheck_seconds = 1\n{extra}\nservers = {}\n",
        toml_inline(&servers)
    );
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    assert_eq!(serde_json::to_value(&reports[0].status).unwrap()["state"], "started", "{reports:?}");
    (k, states)
}

/// JSON (an array of flat objects) as a TOML inline array.
fn toml_inline(v: &Value) -> String {
    let items: Vec<String> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            let fields: Vec<String> = o.as_object().unwrap().iter().map(|(k, v)| format!("{k} = {v}")).collect();
            format!("{{ {} }}", fields.join(", "))
        })
        .collect();
    format!("[{}]", items.join(", "))
}

/// Waits for the server's state to be `state`.
async fn until(states: &mut axon_kernel::Subscription, server: &str, state: State, within: f32) -> mcp::Server {
    let wait = async {
        loop {
            let event = states.recv().await.expect("the bus");
            let s: mcp::Server = serde_json::from_value(event.payload.clone()).unwrap();
            if s.server == server && s.state == state {
                return s;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs_f32(within), wait).await.unwrap_or_else(|_| panic!("{server} never became {state:?}"))
}

/// Waits until every server has been seen in its state, in whatever order they arrive.
async fn until_all(
    states: &mut axon_kernel::Subscription,
    wanted: &[(&str, State)],
    within: f32,
) -> std::collections::HashMap<String, mcp::Server> {
    let mut seen = std::collections::HashMap::new();
    let wait = async {
        while wanted.iter().any(|(server, _)| !seen.contains_key(*server)) {
            let event = states.recv().await.expect("the bus");
            let s: mcp::Server = serde_json::from_value(event.payload.clone()).unwrap();
            if wanted.iter().any(|(server, state)| s.server == *server && s.state == *state) {
                seen.entry(s.server.clone()).or_insert(s);
            }
        }
    };
    if tokio::time::timeout(Duration::from_secs_f32(within), wait).await.is_err() {
        panic!("never all of {wanted:?}; seen {:?}", seen.keys().collect::<Vec<_>>());
    }
    seen
}

fn tools(k: &Kernel) -> Vec<String> {
    k.capabilities().into_iter().map(|(_, s)| s.name).filter(|n| n.starts_with(mcp::PREFIX)).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_servers_tools_are_capabilities_while_it_is_there() {
    let fake = Fake::default();
    *fake.tools.lock().unwrap() = vec!["echo", "broken", "slow", "secret_admin"];
    let server = serve(fake.clone(), 0).await;
    let servers = json!([{ "id": "notes", "url": server.url, "tools": ["echo", "broken", "slow", "later"] }]);
    let (k, mut states) = app(servers, "").await;

    // Connected with the token; only the tools the settings allow are offered.
    let ready = until(&mut states, "notes", State::Ready, 10.0).await;
    assert_eq!(ready.tools, ["echo", "broken", "slow"]);
    assert_eq!(tools(&k), ["mcp.notes.broken", "mcp.notes.echo", "mcp.notes.slow"]);
    assert!(fake.auth.lock().unwrap().iter().all(|a| a == "Bearer sesame"), "{:?}", fake.auth.lock().unwrap());
    let spec = k.capabilities().into_iter().find(|(_, s)| s.name == "mcp.notes.echo").unwrap().1;
    assert_eq!(spec.description, "The echo tool.");
    assert_eq!(spec.input_schema["properties"]["text"]["type"], "string");

    // Calls go to the server; its errors and its silence are errors.
    assert_eq!(k.invoke("mcp.notes.echo", json!({ "text": "hi" }), "agent:1").await.unwrap(), json!("echo: hi"));
    let broken = k.invoke("mcp.notes.broken", json!({}), "agent:1").await.unwrap_err().to_string();
    assert!(broken.contains("the printer is on fire"), "{broken}");
    let slow = k.invoke("mcp.notes.slow", json!({}), "agent:1").await.unwrap_err().to_string();
    assert!(slow.contains("2 seconds"), "{slow}");
    assert!(k.invoke("mcp.notes.echo", json!(["not", "an", "object"]), "agent:1").await.is_err());

    // The server's tools change, and it says so.
    *fake.tools.lock().unwrap() = vec!["echo", "later"];
    let peers = fake.peers.lock().unwrap().clone();
    for peer in peers {
        let _ = peer.notify_tool_list_changed().await;
    }
    let changed = until(&mut states, "notes", State::Ready, 10.0).await;
    assert_eq!(changed.tools, ["echo", "later"]);
    assert_eq!(tools(&k), ["mcp.notes.echo", "mcp.notes.later"]);

    // The server goes away: its tools go too. It comes back: so do they.
    let url = server.url.clone();
    server.stop.cancel();
    until(&mut states, "notes", State::Failed, 30.0).await;
    assert!(tools(&k).is_empty(), "{:?}", tools(&k));
    let port: u16 = url.rsplit(':').next().unwrap().trim_end_matches("/mcp").parse().unwrap();
    let again = serve(fake.clone(), port).await;
    until(&mut states, "notes", State::Ready, 30.0).await;
    assert_eq!(k.invoke("mcp.notes.echo", json!({ "text": "back" }), "agent:1").await.unwrap(), json!("echo: back"));

    let listed: mcp::Servers = serde_json::from_value(k.invoke(mcp::SERVERS, json!({}), "ui").await.unwrap()).unwrap();
    assert!(listed.programs);
    assert_eq!(listed.servers.len(), 1);
    assert_eq!(listed.servers[0].state, State::Ready);
    k.stop().await;
    again.stop.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn servers_that_cannot_be_used_say_why_and_others_still_work() {
    let fake = Fake::default();
    *fake.tools.lock().unwrap() = vec!["echo"];
    let server = serve(fake.clone(), 0).await;
    let locked = serve(Fake { locked: true, ..Fake::default() }, 0).await;
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let servers = json!([
        { "id": "Bad Name", "url": server.url },
        { "id": "nowhere", "url": format!("http://127.0.0.1:{dead}/mcp") },
        { "id": "both", "url": server.url, "command": "npx" },
        { "id": "resting", "url": server.url, "enabled": false },
        { "id": "notes", "url": server.url },
        { "id": "notes", "url": server.url },
        { "id": "locked", "url": locked.url },
        { "id": "wrongkey", "url": locked.url },
    ]);
    let (k, mut states) = app(servers, "").await;
    let mut seen = until_all(
        &mut states,
        &[("nowhere", State::Failed), ("locked", State::SignIn), ("wrongkey", State::Failed), ("notes", State::Ready)],
        10.0,
    )
    .await;
    assert!(seen.remove("nowhere").unwrap().error.unwrap().starts_with("Could not connect"));
    assert!(seen.remove("wrongkey").unwrap().error.unwrap().contains("refused the access token"));
    assert_eq!(tools(&k), ["mcp.notes.echo"]);
    let listed: mcp::Servers = serde_json::from_value(k.invoke(mcp::SERVERS, json!({}), "ui").await.unwrap()).unwrap();
    let state = |id: &str| listed.servers.iter().find(|s| s.server == id).unwrap().clone();
    assert!(state("Bad Name").error.unwrap().contains("20 lowercase letters"));
    assert!(state("both").error.unwrap().contains("keep one"));
    assert_eq!(state("resting").state, State::Off);
    assert_eq!(listed.servers.iter().filter(|s| s.server == "notes").count(), 2);
    k.stop().await;
    server.stop.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_privacy_mode_decides_by_where_the_servers_are() {
    // In the self-hosted mode a server on this machine may be used, one elsewhere not.
    for (url, started) in [("http://127.0.0.1:9/mcp", true), ("https://mcp.example.com/mcp", false)] {
        let k = Kernel::builder().plugin(McpClient::default).build().unwrap();
        let text = format!(
            "[[entry]]\nid = \"kernel\"\nname = \"kernel\"\n[entry.config]\nprivacy = \"self-hosted\"\n\n[[entry]]\nid = \"mcp\"\nname = \"mcp-client\"\n[entry.config]\nservers = [{{ id = \"a\", url = \"{url}\" }}]\n"
        );
        let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
        let state = serde_json::to_value(&reports[0].status).unwrap()["state"].clone();
        assert_eq!(state == "started", started, "{url}: {reports:?}");
        k.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_asks_for_a_sign_in_connects_once_the_user_agreed() {
    let fake = Fake { locked: true, ..Fake::default() };
    *fake.tools.lock().unwrap() = vec!["echo"];
    let server = serve(fake.clone(), 0).await;
    let secrets = Arc::new(MemorySecrets::default());
    let servers = json!([{ "id": "cloud", "url": server.url }]);
    let (k, mut states) = app_with(secrets.clone(), servers.clone(), "").await;
    until(&mut states, "cloud", State::SignIn, 10.0).await;
    assert!(tools(&k).is_empty());
    assert!(k.invoke(mcp::SIGN_IN, json!({ "server": "elsewhere" }), "ui").await.is_err());

    let page: mcp::SignInPage = serde_json::from_value(k.invoke(mcp::SIGN_IN, json!({ "server": "cloud" }), "ui").await.unwrap()).unwrap();
    assert!(page.url.contains("/authorize?") && page.url.contains("code_challenge="), "{}", page.url);
    // The browser: the service's page agrees and sends it back to the app.
    let back = reqwest::get(&page.url).await.unwrap().text().await.unwrap();
    assert!(back.contains("Signed in"), "{back}");

    let ready = until(&mut states, "cloud", State::Ready, 10.0).await;
    assert_eq!(ready.tools, ["echo"]);
    assert_eq!(k.invoke("mcp.cloud.echo", json!({ "text": "hi" }), "agent:1").await.unwrap(), json!("echo: hi"));
    assert_eq!(fake.auth.lock().unwrap().last().map(String::as_str), Some("Bearer tok-1"));
    let kept = secrets.get("mcp/servers.cloud.oauth").unwrap().expect("the tokens are kept");
    assert!(kept.contains("tok-1") && kept.contains("axon-test"));
    k.stop().await;

    // Started again, it is still signed in.
    let (k, mut states) = app_with(secrets, servers, "").await;
    until(&mut states, "cloud", State::Ready, 10.0).await;
    k.stop().await;
    server.stop.cancel();
}
