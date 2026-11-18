//! A fake ACP agent and the assistant's side of it. The test binary is both: started with
//! `--fake-acp` it is the agent, speaking ACP over its stdio; otherwise it runs the test,
//! which starts itself as the agent. No model, no network.

use axon_contracts::external::{self, Agents, Answer, State};
use axon_external_agent::ExternalAgent;
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{Kernel, Layer, MemorySecrets, Store};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::Arc;

fn main() {
    if std::env::args().any(|a| a == "--fake-acp") {
        return fake_agent();
    }
    // `cargo test -- --list` and filters: one test, always run.
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    rt.block_on(the_assistant_hands_tasks_to_an_outside_agent());
    println!("test the_assistant_hands_tasks_to_an_outside_agent ... ok");
}

/// Reads one line at a time; says what it does through `session/update`.
fn fake_agent() {
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    // A banner on stdout, as some programs print: the client skips it.
    println!("fake agent 1.0 starting");
    let out = std::sync::Mutex::new(std::io::stdout());
    let send = |v: Value| {
        let mut out = out.lock().unwrap();
        writeln!(out, "{v}").unwrap();
        out.flush().unwrap();
    };
    let mut sessions: HashMap<String, (String, u32)> = HashMap::new();
    let mut asked = 1000;
    while let Some(Ok(line)) = lines.next() {
        let m: Value = serde_json::from_str(&line).unwrap();
        let id = m["id"].clone();
        let p = &m["params"];
        match m["method"].as_str().unwrap_or_default() {
            "initialize" => {
                assert_eq!(p["protocolVersion"], 1);
                send(json!({ "jsonrpc": "2.0", "id": id, "result": {
                    "protocolVersion": 1, "agentCapabilities": {}, "authMethods": [],
                    "agentInfo": { "name": "fake", "version": "1.0" } } }));
            }
            "session/new" => {
                let s = format!("s{}", sessions.len() + 1);
                sessions.insert(s.clone(), (p["cwd"].as_str().unwrap().to_string(), 0));
                send(json!({ "jsonrpc": "2.0", "id": id, "result": { "sessionId": s } }));
            }
            "session/prompt" => {
                let s = p["sessionId"].as_str().unwrap().to_string();
                let text = p["prompt"][0]["text"].as_str().unwrap().to_string();
                let Some((cwd, turns)) = sessions.get_mut(&s) else {
                    send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": "Session not found" } }));
                    continue;
                };
                *turns += 1;
                let (cwd, turns) = (cwd.clone(), *turns);
                let update = |u: Value| json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": s, "update": u } });
                if text.contains("crash") {
                    eprintln!("boom: out of tokens");
                    std::process::exit(3);
                }
                if text.contains("slow") {
                    send(update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Thinking…" } })));
                    // Until the client cancels.
                    while let Some(Ok(line)) = lines.next() {
                        let m: Value = serde_json::from_str(&line).unwrap();
                        if m["method"] == "session/cancel" {
                            break;
                        }
                    }
                    send(json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "cancelled" } }));
                    continue;
                }
                let words = format!("Working in {cwd}. ");
                send(update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": words } })));
                for (step, title, kind) in [("t1", "Read notes.md", "read"), ("t2", "Edit notes.md", "edit"), ("t3", "Run tests", "execute")] {
                    send(update(json!({ "sessionUpdate": "tool_call", "toolCallId": step, "title": title, "kind": kind, "status": "pending" })));
                    asked += 1;
                    send(json!({ "jsonrpc": "2.0", "id": asked, "method": "session/request_permission", "params": {
                        "sessionId": s, "toolCall": { "toolCallId": step },
                        "options": [
                            { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                            { "optionId": "no", "name": "Reject", "kind": "reject_once" },
                        ] } }));
                    // It asks the client for a file meanwhile: refused, the client offers none.
                    send(json!({ "jsonrpc": "2.0", "id": "fs", "method": "fs/read_text_file", "params": { "sessionId": s, "path": "x" } }));
                    let (mut chosen, mut refused) = (None, false);
                    while chosen.is_none() || !refused {
                        let r: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
                        if r["id"] == "fs" {
                            assert_eq!(r["error"]["code"], -32601);
                            refused = true;
                        } else if r["id"] == asked {
                            chosen = Some(r["result"]["outcome"]["optionId"].as_str().unwrap_or("cancelled").to_string());
                        }
                    }
                    let status = if chosen.as_deref() == Some("yes") { "completed" } else { "failed" };
                    send(update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": step, "status": status })));
                }
                send(update(json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "(private)" } })));
                let words = format!("Done: {text}; turn {turns}.");
                send(update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": words } })));
                send(json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }));
            }
            _ => {}
        }
    }
}

async fn kernel(folder: &str) -> Kernel {
    let k = Kernel::builder()
        .store(Store::memory().unwrap())
        .secrets(Arc::new(MemorySecrets::default()))
        .plugin(ExternalAgent::default)
        .build()
        .unwrap();
    let me = std::env::current_exe().unwrap().to_str().unwrap().replace('\\', "/");
    let config = json!({
        "minutes": 0.05,
        "agents": {
            "looker": { "command": me, "args": ["--fake-acp"], "folder": folder, "description": "reading the notes" },
            "editor": { "command": me, "args": ["--fake-acp"], "folder": folder, "allow": "edit" },
            "nowhere": { "command": me, "args": ["--fake-acp"], "folder": format!("{folder}/missing") },
            "off": { "enabled": false, "command": "x", "folder": folder },
        },
    });
    let text = format!("[[entry]]\nid = \"external\"\nname = \"external-agent\"\nconfig = {}\n", toml_inline(&config));
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    assert_eq!(serde_json::to_value(reports[0].egress).unwrap(), "third-party", "{reports:?}");
    k
}

/// JSON as a TOML inline table.
fn toml_inline(v: &Value) -> String {
    match v {
        Value::Object(m) => format!("{{ {} }}", m.iter().map(|(k, v)| format!("{k} = {}", toml_inline(v))).collect::<Vec<_>>().join(", ")),
        Value::Array(a) => format!("[{}]", a.iter().map(toml_inline).collect::<Vec<_>>().join(", ")),
        Value::String(s) => format!("'{s}'"),
        other => other.to_string(),
    }
}

async fn list(k: &Kernel) -> Agents {
    serde_json::from_value(k.invoke(external::LIST, json!({}), "ui").await.unwrap()).unwrap()
}

async fn hand(k: &Kernel, agent: &str, args: Value) -> Result<Answer, String> {
    k.invoke(&format!("external.{agent}"), args, "agent:chat:1")
        .await
        .map(|v| serde_json::from_value(v).unwrap())
        .map_err(|e| e.to_string())
}

async fn the_assistant_hands_tasks_to_an_outside_agent() {
    let folder = std::env::temp_dir().join(format!("axon-external-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let f = folder.to_str().unwrap().replace('\\', "/");
    let k = kernel(&f).await;

    let agents = list(&k).await;
    assert!(agents.programs);
    let state = |name: &str, a: &Agents| a.agents.iter().find(|x| x.agent == name).unwrap().clone();
    assert_eq!(state("looker", &agents).state, State::Idle);
    assert_eq!(state("off", &agents).state, State::Off);
    let nowhere = state("nowhere", &agents);
    assert_eq!(nowhere.state, State::Failed);
    assert!(nowhere.error.unwrap().contains("folder"));
    let specs: Vec<_> = k.capabilities().into_iter().map(|(_, s)| s).filter(|s| s.name.starts_with("external.")).collect();
    let names: Vec<_> = specs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["external.editor", "external.looker"]);
    let looker = &specs[1].description;
    assert!(looker.contains("reading the notes") && looker.contains("only look"), "{looker}");

    // Read only: looking goes through, changing and running are refused and reported.
    let a = hand(&k, "looker", json!({ "task": "tidy the notes" })).await.unwrap();
    assert_eq!(a.text, format!("Working in {f}. Done: tidy the notes; turn 1."));
    assert_eq!(a.stop, "end_turn");
    assert_eq!(a.steps, ["Read notes.md: completed", "Edit notes.md: failed", "Run tests: failed"]);
    assert_eq!(a.refused, ["Edit notes.md", "Run tests"]);
    let looker = state("looker", &list(&k).await);
    assert_eq!((looker.state, looker.program.as_deref()), (State::Ready, Some("fake 1.0")));

    // A follow-up goes on in the same session; a new task starts another.
    let b = hand(&k, "looker", json!({ "task": "and the todo", "session": a.session })).await.unwrap();
    assert!(b.text.ends_with("turn 2."), "{}", b.text);
    let c = hand(&k, "looker", json!({ "task": "again" })).await.unwrap();
    assert!(c.text.ends_with("turn 1.") && c.session != a.session);
    assert!(hand(&k, "looker", json!({ "task": "x", "session": "gone" })).await.unwrap_err().contains("Session not found"));

    // Allowed to edit, not to run.
    let e = hand(&k, "editor", json!({ "task": "fix the typo" })).await.unwrap();
    assert_eq!(e.refused, ["Run tests"]);
    assert_eq!(e.steps[1], "Edit notes.md: completed");

    // Past the time allowed (3 s here): cancelled, and said so.
    let started = std::time::Instant::now();
    let s = hand(&k, "looker", json!({ "task": "something slow" })).await.unwrap();
    assert_eq!((s.stop.as_str(), s.text.as_str()), ("time", "Thinking…"));
    assert!(started.elapsed() < std::time::Duration::from_secs(10));

    // The program ends: the error says why; the next task starts it again.
    let err = hand(&k, "looker", json!({ "task": "crash now" })).await.unwrap_err();
    assert!(err.contains("boom: out of tokens"), "{err}");
    assert_eq!(state("looker", &list(&k).await).state, State::Failed);
    let again = hand(&k, "looker", json!({ "task": "after" })).await.unwrap();
    assert!(again.text.ends_with("Done: after; turn 1."), "{}", again.text);
    assert_eq!(state("looker", &list(&k).await).state, State::Ready);

    k.stop().await;
    let _ = std::fs::remove_dir_all(&folder);
}
