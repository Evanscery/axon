//! The assistant over HTTP, for working on the UI in a browser and for end-to-end tests.
//! On a device the UI talks to the same [`Host`] over Tauri IPC instead.
//!
//!     axon-devserver [--dir DATA_DIR] [--port 8130] [--ui ui/dist] [--locale ja]
//!
//! - `POST /rpc` `{method, params}` → `{result}` or `{error: {kind, message}}`
//! - `GET /events` → server-sent events, one per bus event
//! - anything else → a file from the UI directory
//!
//! There is no login: it listens on 127.0.0.1 only. Not a way to run Axon for real.

use axon_host::{Host, Options};
use axon_kernel::{json, Value};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tiny_http::{Header, Method, Request, Response, Server};
use tokio::runtime::Handle;

fn arg(name: &str) -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == name {
            return args.next();
        }
    }
    None
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("static header")
}

fn reply(request: Request, status: u16, kind: &str, body: Vec<u8>) {
    let response = Response::from_data(body)
        .with_status_code(status)
        .with_header(header("Content-Type", kind))
        .with_header(header("Cache-Control", "no-store"));
    let _ = request.respond(response);
}

fn rpc(host: &Host, rt: &Handle, mut request: Request) {
    let mut body = String::new();
    if request.as_reader().take(8 << 20).read_to_string(&mut body).is_err() {
        return reply(request, 400, "text/plain", b"unreadable body".to_vec());
    }
    let call: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let Some(method) = call["method"].as_str() else {
        return reply(request, 400, "text/plain", b"expected {method, params}".to_vec());
    };
    let (status, out) = match rt.block_on(host.call(method, call["params"].clone())) {
        Ok(result) => (200, json!({ "result": result })),
        Err(e) => (400, json!({ "error": { "kind": e.kind(), "message": e.to_string() } })),
    };
    reply(request, status, "application/json", out.to_string().into_bytes());
}

/// One line per event, flushed as it happens; a comment every 15 s keeps the connection
/// open and notices a browser that went away.
fn events(host: &Host, rt: &Handle, request: Request) {
    let mut sub = host.subscribe("*");
    let mut out = request.into_writer();
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
    if out.write_all(head.as_bytes()).and_then(|_| out.flush()).is_err() {
        return;
    }
    loop {
        let line = match rt.block_on(async { tokio::time::timeout(Duration::from_secs(15), sub.recv()).await }) {
            Ok(Some(event)) => match serde_json::to_string(&*event) {
                Ok(text) => format!("data: {text}\n\n"),
                Err(_) => continue,
            },
            Ok(None) => return,
            Err(_) => ": waiting\n\n".to_string(),
        };
        if out.write_all(line.as_bytes()).and_then(|_| out.flush()).is_err() {
            return;
        }
    }
}

fn kind(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "ftl" | "txt" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// A file under the UI directory; a path that is not a file is the app itself, which
/// does its own routing.
fn file(ui: &Path, request: Request) {
    let url = request.url().split(['?', '#']).next().unwrap_or("/").trim_start_matches('/').to_string();
    let wanted = Path::new(&url);
    let inside = wanted.components().all(|c| matches!(c, Component::Normal(_)));
    let mut path = if inside && !url.is_empty() { ui.join(wanted) } else { ui.join("index.html") };
    if !path.is_file() {
        path = ui.join("index.html");
    }
    match std::fs::read(&path) {
        Ok(bytes) => reply(request, 200, kind(&path), bytes),
        Err(_) => reply(request, 404, "text/plain", b"the UI is not built: run `npm run build` in ui/".to_vec()),
    }
}

fn main() {
    let dir = PathBuf::from(arg("--dir").unwrap_or_else(|| "data/dev".into()));
    let port = arg("--port").and_then(|p| p.parse::<u16>().ok()).unwrap_or(8130);
    let ui = PathBuf::from(arg("--ui").unwrap_or_else(|| "ui/dist".into()));
    let options = Options { locale: arg("--locale"), ..Options::new(dir) };

    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
    let host = match runtime.block_on(Host::open(options)) {
        Ok(host) => Arc::new(host),
        Err(e) => {
            eprintln!("axon-devserver: {e}");
            std::process::exit(1);
        }
    };
    let server = match Server::http(("127.0.0.1", port)) {
        Ok(server) => server,
        Err(e) => {
            eprintln!("axon-devserver: port {port}: {e}");
            std::process::exit(1);
        }
    };
    println!("axon-devserver: http://127.0.0.1:{port}");

    for request in server.incoming_requests() {
        let (host, rt, ui) = (host.clone(), runtime.handle().clone(), ui.clone());
        std::thread::spawn(move || {
            let path = request.url().split('?').next().unwrap_or("/").to_string();
            match (request.method(), path.as_str()) {
                (Method::Post, "/rpc") => rpc(&host, &rt, request),
                (Method::Get, "/events") => events(&host, &rt, request),
                (Method::Get, _) => file(&ui, request),
                _ => reply(request, 405, "text/plain", b"method not allowed".to_vec()),
            }
        });
    }
}
