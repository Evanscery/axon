//! The run loop against a scripted model. No model is called.

use axon_agent::Agent;
use axon_contracts::agent::{self, RunEnd, RunKind, RunRequest, RunResult, Snippet};
use axon_contracts::context::Section;
use axon_contracts::models::Role;
use axon_contracts::{notify, Usage};
use axon_kernel::capability::FnCapability;
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{async_trait, json, Ctx, Error, Kernel, Layer, Manifest, Plugin, Result, Value};
use axon_testkit::{FakeModel, Reply};
use std::sync::{Arc, Mutex};

/// A slow notification: tells the test it started (`.1`), then waits for `.0`.
static SLOW: std::sync::LazyLock<(tokio::sync::Notify, tokio::sync::Notify)> = std::sync::LazyLock::new(Default::default);

/// Stands in for the notify plugin: records what it was sent and by whom.
#[derive(Clone, Default)]
struct Outbox(Arc<Mutex<Vec<(String, Value)>>>);

#[async_trait]
impl Plugin for Outbox {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "notify".into(),
            provides: vec![notify::SEND.into()],
            ..Default::default()
        }
    }
    async fn start(&self, ctx: Ctx) -> Result<()> {
        let sent = self.0.clone();
        ctx.provide(FnCapability::new(notify::SEND, "Tell the user.", move |args: notify::Send, cx| {
            let sent = sent.clone();
            async move {
                if args.title == "boom" {
                    return Err(Error::plugin("notification channel is down"));
                }
                if args.title == "slow" {
                    SLOW.1.notify_one();
                    SLOW.0.notified().await;
                }
                sent.lock().unwrap().push((cx.caller.clone(), serde_json::to_value(&args)?));
                Ok(json!({ "id": "n1", "padding": "x".repeat(args.body.len() * 50) }))
            }
        }))
    }
}

async fn kernel(model: &FakeModel, agent_config: &str) -> (Kernel, Outbox) {
    let outbox = Outbox::default();
    let (m, o) = (model.clone(), outbox.clone());
    let k = Kernel::builder()
        .plugin(move || m.clone())
        .plugin(move || o.clone())
        .plugin(Agent::default)
        .build()
        .unwrap();
    let text = format!(
        "[[entry]]\nid = \"models\"\nname = \"models\"\n\n[[entry]]\nid = \"notify\"\nname = \"notify\"\n\n\
         [[entry]]\nid = \"agent\"\nname = \"agent\"\n[entry.config]\n{agent_config}\n"
    );
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    for r in &reports {
        assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
    }
    (k, outbox)
}

async fn run(k: &Kernel, req: RunRequest) -> RunResult {
    let out = k.invoke(agent::RUN, serde_json::to_value(req).unwrap(), "test").await.unwrap();
    serde_json::from_value(out).unwrap()
}

fn chat(session: &str, input: &str) -> RunRequest {
    RunRequest {
        session: Some(session.into()),
        input: input.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_wake_run_calls_tools_as_itself_and_leaves_a_line_for_the_chat() {
    let model = FakeModel::new(|_, n| {
        Ok(match n {
            0 => Reply::call("notify_send", json!({ "title": "Offer from Corp", "body": "Reply by Friday." })),
            _ => Reply::text("done"),
        })
    });
    let (k, outbox) = kernel(&model, "").await;
    let mut steps = k.subscribe(agent::TOPIC_STEP);
    let res = run(&k, RunRequest { kind: RunKind::Wake, input: "look at this".into(), ..Default::default() }).await;

    // The notification is the answer: the model is not asked again.
    assert_eq!((res.end, res.text.as_str()), (RunEnd::Done, ""));
    assert!(res.called(notify::SEND));
    assert_eq!(res.usage, Usage { input: 100, output: 20, cached: 0 });
    let sent = outbox.0.lock().unwrap().clone();
    assert_eq!(sent[0].0, format!("agent:wake:{}", res.run));
    assert_eq!(sent[0].1["title"], "Offer from Corp");

    let step = steps.recv().await.unwrap();
    assert_eq!(step.corr.as_deref(), Some(res.run.as_str()));
    assert_eq!(step.payload["name"], notify::SEND);

    // The model was offered the wake tool list, once.
    let calls = model.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].tools.iter().any(|t| t.name == "notify_send"));
    assert_eq!(calls[0].role, "wake");

    // The chat is told once what happened in the background.
    let digest = |kind: &'static str| {
        let k = &k;
        async move {
            let v = k.invoke(agent::DIGEST, json!({ "kind": kind }), "context").await.unwrap();
            serde_json::from_value::<Section>(v).unwrap().text
        }
    };
    assert_eq!(digest("wake").await, "");
    assert_eq!(digest("chat").await, "- [wake] notified the user: Offer from Corp\n");
    assert_eq!(digest("chat").await, "");
}

#[tokio::test]
async fn a_chat_session_continues_and_is_not_offered_the_notification_tool() {
    let model = FakeModel::new(|req, _| {
        Ok(Reply::text(&format!("reply to {}", req.messages.last().unwrap().content)))
    });
    let (k, _) = kernel(&model, "").await;
    run(&k, chat("s1", "first")).await;
    let second = run(&k, chat("s1", "second")).await;
    assert_eq!(second.text, "reply to second");

    let calls = model.calls();
    assert!(calls[0].tools.iter().all(|t| t.name != "notify_send"));
    let seen: Vec<&str> = calls[1].messages.iter().map(|m| m.content.as_str()).collect();
    assert_eq!(seen, ["first", "reply to first", "second"]);

    // Another session starts empty; sessions are listed newest first, titled by their start.
    run(&k, chat("s2", "unrelated")).await;
    assert_eq!(model.calls()[2].messages.len(), 1);
    let sessions: Value = k.invoke(agent::SESSIONS, json!({}), "ui").await.unwrap();
    assert_eq!(sessions[0]["session"], "s2");
    assert_eq!(sessions[1]["title"], "first");
    let transcript: Value = k.invoke(agent::TRANSCRIPT, json!({ "session": "s1" }), "ui").await.unwrap();
    assert_eq!(transcript.as_array().unwrap().len(), 4);

    // Deleted, a conversation is gone from the list, its transcript and recall.
    let gone: Value = k.invoke(agent::FORGET, json!({ "session": "s1" }), "ui").await.unwrap();
    assert_eq!(gone["forgotten"], true);
    let sessions: Value = k.invoke(agent::SESSIONS, json!({}), "ui").await.unwrap();
    assert_eq!(sessions.as_array().unwrap().len(), 1);
    let transcript: Value = k.invoke(agent::TRANSCRIPT, json!({ "session": "s1" }), "ui").await.unwrap();
    assert_eq!(transcript, json!([]));
    let found: Value = k.invoke(agent::RECALL, json!({ "query": "first" }), "ui").await.unwrap();
    assert_eq!(found, json!([]));
    let again: Value = k.invoke(agent::FORGET, json!({ "session": "s1" }), "ui").await.unwrap();
    assert_eq!(again["forgotten"], false);
}

#[tokio::test]
async fn a_run_stops_at_its_budget_and_at_the_step_limit() {
    let model = FakeModel::new(|_, _| Ok(Reply::call("no_such_tool", json!({}))));
    let (k, _) = kernel(&model, "max_steps = 4").await;
    let wake = |budget| RunRequest { kind: RunKind::Wake, budget, input: "x".into(), ..Default::default() };

    let res = run(&k, wake(Some(200))).await;
    assert_eq!(res.end, RunEnd::Budget);
    assert_eq!(res.steps.len(), 2, "two calls of 120 tokens pass a budget of 200");

    let res = run(&k, wake(None)).await;
    assert_eq!(res.end, RunEnd::MaxSteps);
    assert_eq!(res.steps.len(), 4);
}

#[tokio::test]
async fn tool_failures_go_back_to_the_model_and_model_failures_end_the_run() {
    let model = FakeModel::new(|req, n| match n {
        0 => Ok(Reply::call("no_such_tool", json!({}))),
        1 => Ok(Reply::call("notify_send", json!({ "title": "boom", "body": "b" }))),
        2 => {
            // A tool's result, failed or not, goes back to the model.
            assert_eq!(req.messages.last().unwrap().role, Role::Tool);
            Ok(Reply::text(&req.messages.last().unwrap().content.clone()))
        }
        _ => Err(Error::plugin("provider unreachable")),
    });
    let (k, _) = kernel(&model, "").await;
    let res = run(&k, RunRequest { kind: RunKind::Schedule, input: "x".into(), ..Default::default() }).await;
    assert_eq!(res.end, RunEnd::Done);
    assert_eq!(res.steps.iter().map(|s| s.ok).collect::<Vec<_>>(), [false, false]);
    assert!(res.steps[0].preview.contains("no tool named no_such_tool"));
    assert!(res.text.contains("notification channel is down"), "{}", res.text);
    assert!(!res.called(notify::SEND));

    let res = run(&k, chat("s", "hello")).await;
    assert_eq!(res.end, RunEnd::Error);
    assert!(res.error.unwrap().contains("provider unreachable"));
}

#[tokio::test]
async fn a_long_tool_result_is_cut_and_the_reply_is_streamed() {
    let model = FakeModel::new(|_, n| {
        Ok(match n {
            0 => Reply::call("notify_send", json!({ "title": "t", "body": "0123456789" })),
            _ => Reply::text("streamed words"),
        })
    });
    // A chat that may notify, so the run goes on after the tool.
    let (k, _) = kernel(&model, "tool_result_chars = 100\ndeny = { all = [] }").await;
    let mut deltas = k.subscribe(agent::TOPIC_DELTA);
    let res = run(&k, RunRequest { kind: RunKind::Chat, stream: true, input: "x".into(), ..Default::default() }).await;
    let tool_message = model.calls()[1].messages.last().unwrap().content.clone();
    assert_eq!(tool_message.chars().count(), 101, "100 characters and an ellipsis");
    let d = deltas.recv().await.unwrap();
    assert_eq!((d.corr.as_deref(), d.payload["text"].as_str()), (Some(res.run.as_str()), Some("streamed words")));
}

#[tokio::test]
async fn recall_searches_every_past_session() {
    let model = FakeModel::new(|_, _| Ok(Reply::text("好的，房东说下周三可以续约。")));
    let (k, _) = kernel(&model, "").await;
    run(&k, chat("a", "The landlord wrote about the lease renewal")).await;
    run(&k, chat("b", "weather tomorrow?")).await;
    let recall = |q: &'static str| {
        let k = &k;
        async move {
            let v = k.invoke(agent::RECALL, json!({ "query": q }), "agent:chat:r").await.unwrap();
            serde_json::from_value::<Vec<Snippet>>(v).unwrap()
        }
    };
    let hits = recall("lease landlord").await;
    assert_eq!((hits.len(), hits[0].session.as_str(), hits[0].role.as_str()), (1, "a", "user"));
    // Two-character words are below what the index can match; they are still found.
    let hits = recall("续约").await;
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().all(|h| h.role == "assistant"));
    assert!(recall("nothing-like-this").await.is_empty());
}

/// Stands in for the context plugin: the turn says the time before what the person wrote.
struct Clock;

#[async_trait]
impl Plugin for Clock {
    fn manifest(&self) -> Manifest {
        Manifest { name: "context".into(), provides: vec![axon_contracts::context::BUILD.into()], ..Default::default() }
    }
    async fn start(&self, ctx: Ctx) -> Result<()> {
        use axon_contracts::context::{BuildRequest, Built};
        use axon_contracts::models::Message;
        ctx.provide(FnCapability::new(axon_contracts::context::BUILD, "Build.", |req: BuildRequest, _cx| async move {
            let turn = format!("Now: noon\n\n{}", req.input);
            let mut messages = req.history;
            messages.push(Message::user(turn.clone()));
            Ok(serde_json::to_value(Built { messages, turn, compacted: None, tokens: 0 })?)
        }))
    }
}

#[tokio::test]
async fn the_transcript_shows_what_the_person_wrote_and_the_model_keeps_the_whole_turn() {
    let model = FakeModel::new(|_, _| Ok(Reply::text("ok")));
    let m = model.clone();
    let k = Kernel::builder().plugin(move || m.clone()).plugin(|| Clock).plugin(Agent::default).build().unwrap();
    let text = "[[entry]]\nid = \"models\"\nname = \"models\"\n\n[[entry]]\nid = \"context\"\nname = \"context\"\n\n\
                [[entry]]\nid = \"agent\"\nname = \"agent\"\n";
    k.start(&[Layer::from_toml(LAYER_DEFAULT, text).unwrap()]).await.unwrap();
    run(&k, chat("s1", "first")).await;
    run(&k, chat("s1", "second")).await;

    let seen: Vec<String> = model.calls()[1].messages.iter().map(|m| m.content.clone()).collect();
    assert_eq!(seen, ["Now: noon\n\nfirst", "ok", "Now: noon\n\nsecond"]);
    let transcript: Value = k.invoke(agent::TRANSCRIPT, json!({ "session": "s1" }), "ui").await.unwrap();
    let shown: Vec<&str> = transcript.as_array().unwrap().iter().map(|m| m["content"].as_str().unwrap()).collect();
    assert_eq!(shown, ["first", "ok", "second", "ok"]);
    // Searched by what was said, not by the time that came with it.
    let found: Vec<Snippet> =
        serde_json::from_value(k.invoke(agent::RECALL, json!({ "query": "noon" }), "test").await.unwrap()).unwrap();
    assert!(found.is_empty(), "{found:?}");
}

#[tokio::test]
async fn the_user_stops_a_run_and_it_ends_with_what_it_has() {
    let model = FakeModel::new(|_, n| {
        Ok(match n {
            0 => Reply::call("notify_send", json!({ "title": "slow", "body": "..." })),
            _ => Reply::text("never asked"),
        })
    });
    let (k, _) = kernel(&model, "").await;
    let mut started = k.subscribe(agent::TOPIC_STARTED);
    let k = Arc::new(k);
    let going = tokio::spawn({
        let k = k.clone();
        async move { run(&k, RunRequest { kind: RunKind::Wake, input: "x".into(), ..Default::default() }).await }
    });
    let id = started.recv().await.unwrap().payload["run"].as_str().unwrap().to_string();
    SLOW.1.notified().await;
    let out = k.invoke(agent::STOP, json!({ "run": id }), "ui").await.unwrap();
    assert_eq!(out["stopped"], true);
    SLOW.0.notify_one();

    let res = going.await.unwrap();
    assert_eq!(res.end, RunEnd::Stopped);
    assert_eq!(model.calls().len(), 1, "the model is not asked again");
    // A run that is over cannot be stopped.
    assert_eq!(k.invoke(agent::STOP, json!({ "run": id }), "ui").await.unwrap()["stopped"], false);
}
