use axon_contracts::agent::{self, RunKind, RunRequest};
use axon_contracts::models::Message;
use axon_contracts::reflect::{self, Cycle, Proposal, State, Status};
use axon_contracts::{config as settings, memory, notify, skills, wake};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::envelope::now_ms;
use axon_kernel::{json, Event, Kernel, Layer, Value};
use axon_reflect::Reflect;
use axon_testkit::{FakeAgent, Scripted, Stub};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HOUR: i64 = 3_600_000;

/// A wake-up the threshold let through `n` hours ago, and how the run ended.
fn woke(n: i64, from: &str, title: &str, outcome: &str) -> Value {
    let ts = now_ms() - n * HOUR;
    json!({
        "item": { "kind": "mail", "id": format!("m{n}"), "source": "mail", "ts": ts, "from": from, "title": title },
        "ts": ts, "level": "standard", "action": "immediate", "reason": "now",
        "run": format!("w{n}"), "outcome": outcome, "tokens": 900,
    })
}

/// What the run of wake-up `n` told the user, and how they took it.
fn told(n: i64, title: &str, signal: Option<&str>) -> Value {
    json!({
        "id": format!("n{n}"), "ts": now_ms() - n * HOUR, "run": format!("w{n}"),
        "urgency": "normal", "title": title, "body": "…", "signal": signal,
    })
}

/// Eight wake-ups from eight senders: six found nothing to tell, two were welcome.
fn mostly_wasted() -> (Vec<Value>, Vec<Value>) {
    let decisions = (1..=8)
        .map(|n| woke(n, &format!("s{n}@x.test"), &format!("Mail {n}"), if n <= 6 { "quiet" } else { "notified" }))
        .collect();
    (decisions, vec![told(7, "Mail 7", Some("up")), told(8, "Mail 8", Some("acted"))])
}

fn memory_state(list: &[(i64, String)]) -> Value {
    let profile: Vec<Value> = list.iter().map(|(id, text)| json!({ "id": id, "text": text, "ts": 0, "by": "x" })).collect();
    json!({ "profile": profile, "notes": [], "profile_limit": 1500, "notes_limit": 2500 })
}

/// A memory that holds one list and edits it the way the real one does.
fn memory_stub() -> Stub {
    let list = Arc::new(Mutex::new(vec![(1_i64, "Lives in Kitakyushu".to_string())]));
    let (a, b) = (list.clone(), list);
    Stub::new("memory").on(memory::STATE, move |_, _| Ok(memory_state(&a.lock().unwrap()))).on(
        memory::REMEMBER,
        move |args, _| {
            let mut l = b.lock().unwrap();
            let text = args["text"].as_str().unwrap_or_default().to_string();
            let old = args["old"].as_str().unwrap_or_default().to_string();
            match args["action"].as_str().unwrap_or("add") {
                "add" => {
                    if !l.iter().any(|(_, t)| *t == text) {
                        let id = l.iter().map(|(id, _)| *id).max().unwrap_or(0) + 1;
                        l.push((id, text));
                    }
                }
                "remove" => l.retain(|(_, t)| !t.contains(&old)),
                _ => l.iter_mut().filter(|(_, t)| t.contains(&old)).for_each(|e| e.1 = text.clone()),
            }
            Ok(memory_state(&l))
        },
    )
}

struct World {
    k: Kernel,
    config: Stub,
    memory: Stub,
    skills: Stub,
    agent: FakeAgent,
}

/// The plugin under test among stand-ins for everything it talks to.
async fn world(
    locale: &str,
    reflect_config: &str,
    (decisions, notes): (Vec<Value>, Vec<Value>),
    origin: Value,
    agent: FakeAgent,
) -> World {
    let wake = Stub::new("wake").on(wake::LOG, move |_, _| Ok(json!(decisions))).on(wake::LEVEL, |_, _| {
        Ok(json!({
            "level": "standard", "spent_today": 0, "pending": 0,
            "thresholds": { "immediate": 0.75, "batch": 0.45, "watch": 0.6, "batch_minutes": 240, "daily_tokens": 200000 },
        }))
    });
    let notify = Stub::new("notify").on(notify::LIST, move |_, _| Ok(json!(notes)));
    let config = Stub::new("config")
        .on(settings::GET, move |_, _| {
            Ok(json!({ "id": "wake", "name": "wake", "config": { "priors": {} }, "origin": origin, "learned": {} }))
        })
        .on(settings::EVOLVE, |args, _| {
            let n = args["changes"].as_array().map(Vec::len).unwrap_or(0);
            Ok(json!(vec![json!({ "result": "applied" }); n]))
        });
    let memory = memory_stub();
    let skills = Stub::new("skills")
        .on(skills::WRITE, |args, _| Ok(json!({ "name": args["name"], "change": "created", "version": 7 })))
        .on(skills::REVERT, |_, _| Ok(json!({ "name": "expense-report", "change": "removed", "version": 8 })));

    let (w, n, c, m, s, a) = (wake, notify, config.clone(), memory.clone(), skills.clone(), agent.clone());
    let k = Kernel::builder()
        .plugin(move || w.clone())
        .plugin(move || n.clone())
        .plugin(move || c.clone())
        .plugin(move || m.clone())
        .plugin(move || s.clone())
        .plugin(move || a.clone())
        .plugin(Reflect::default)
        .build()
        .unwrap();
    let mut text = format!("[[entry]]\nid = \"kernel\"\nname = \"kernel\"\n[entry.config]\nlocale = \"{locale}\"\n");
    for id in ["wake", "notify", "config", "memory", "skills", "agent"] {
        text.push_str(&format!("[[entry]]\nid = \"{id}\"\nname = \"{id}\"\n"));
    }
    text.push_str(&format!("[[entry]]\nid = \"reflect\"\nname = \"reflect\"\n[entry.config]\n{reflect_config}\n"));
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    for r in &reports {
        assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
    }
    World { k, config, memory, skills, agent }
}

fn silent() -> FakeAgent {
    FakeAgent::new(|_| Scripted::default())
}

async fn call(k: &Kernel, capability: &str, args: Value, caller: &str) -> Result<Value, String> {
    k.invoke(capability, args, caller).await.map_err(|e| e.to_string())
}

async fn pass(k: &Kernel) -> Cycle {
    serde_json::from_value(call(k, reflect::RUN, json!({}), "ui").await.unwrap()).unwrap()
}

async fn log(k: &Kernel) -> Vec<Proposal> {
    serde_json::from_value(call(k, reflect::LOG, json!({}), "ui").await.unwrap()).unwrap()
}

async fn proposal(k: &Kernel, capability: &str, args: Value, caller: &str) -> Result<Proposal, String> {
    call(k, capability, args, caller).await.map(|v| serde_json::from_value(v).unwrap())
}

fn threshold_change(value: f64) -> Value {
    json!({ "changes": [{ "id": "wake", "path": ["levels", "standard", "immediate"], "value": value }] })
}

#[tokio::test]
async fn wasted_wake_ups_raise_the_threshold_and_the_change_can_be_taken_back() {
    let w = world("en", "", mostly_wasted(), json!({}), silent()).await;
    let mut changed = w.k.subscribe(reflect::TOPIC_CHANGED);

    let cycle = pass(&w.k).await;
    assert_eq!((cycle.proposals, cycle.skipped.as_deref(), cycle.run, cycle.tokens), (1, Some("nothing"), None, 0));
    assert!(w.agent.runs().is_empty(), "arithmetic asks no model");
    assert_eq!(w.config.calls(settings::EVOLVE), vec![threshold_change(0.8)]);

    let all = log(&w.k).await;
    assert_eq!(all.len(), 1, "eight senders with one mail each: no sender has a record yet");
    let p = &all[0];
    assert_eq!((p.by.as_str(), p.state), ("statistics", State::Applied));
    assert_eq!(p.summary, "Alert you at once less readily at the “Standard” level (0.75 → 0.80)");
    assert_eq!(p.reason, "Of the last 8 times you were alerted at once, 6 were not worth it.");
    assert_eq!(p.evidence.len(), 5);
    assert_eq!(p.evidence[0], "Mail 1: nothing worth telling you");
    assert_eq!(changed.recv().await.unwrap().payload["id"].as_i64(), Some(p.id));

    // The same wake-ups do not move it a second time.
    assert_eq!(pass(&w.k).await.proposals, 0);
    assert_eq!(w.config.calls(settings::EVOLVE).len(), 1);

    // Taking it back forgets what was learned at that place.
    let undone = proposal(&w.k, reflect::UNDO, json!({ "id": p.id }), "ui").await.unwrap();
    assert_eq!(undone.state, State::Undone);
    assert_eq!(
        w.config.calls(settings::EVOLVE)[1],
        json!({ "changes": [{ "id": "wake", "path": ["levels", "standard", "immediate"] }] })
    );
    let again = proposal(&w.k, reflect::UNDO, json!({ "id": p.id }), "ui").await.unwrap_err();
    assert!(again.contains("Only a change that is in effect can be undone."), "{again}");
    let none = proposal(&w.k, reflect::UNDO, json!({ "id": 99 }), "ui").await.unwrap_err();
    assert!(none.contains("There is no proposal 99."), "{none}");
}

#[tokio::test]
async fn a_sender_gets_a_weight_from_their_record_and_what_the_user_set_stays() {
    let mut decisions = Vec::new();
    let mut notes = Vec::new();
    for n in 1..=3 {
        decisions.push(woke(n, "Shop News <news@shop.test>", &format!("Sale {n}"), "quiet"));
    }
    for n in 4..=8 {
        decisions.push(woke(n, "Boss <Boss@Corp.test>", &format!("Report {n}"), "notified"));
        notes.push(told(n, &format!("Report {n}"), Some("up")));
    }
    for n in 9..=11 {
        decisions.push(woke(n, "mine@own.test", &format!("Note {n}"), "quiet"));
    }
    // The user gave this sender a weight themselves.
    let origin = json!({ "priors.mine@own.test": "user" });
    let w = world("en", "min_samples = 50", (decisions, notes), origin, silent()).await;

    assert_eq!(pass(&w.k).await.proposals, 2);
    let prior = |sender: &str, value: f64| json!({ "changes": [{ "id": "wake", "path": ["priors", sender], "value": value }] });
    assert_eq!(w.config.calls(settings::EVOLVE), vec![prior("boss@corp.test", 0.21), prior("news@shop.test", -0.18)]);

    let all = log(&w.k).await;
    assert_eq!(all[0].summary, "Pay less attention to news@shop.test");
    assert_eq!(all[0].reason, "Of what arrived from this sender and reached you, 0 were worth it and 3 were not.");
    assert_eq!(all[0].evidence, ["Sale 1: nothing worth telling you", "Sale 2: nothing worth telling you", "Sale 3: nothing worth telling you"]);
    assert_eq!(all[1].summary, "Pay more attention to boss@corp.test");
    assert_eq!(all[1].evidence[0], "Report 4: you found it useful");
}

#[tokio::test]
async fn objections_are_saved_up_for_one_reflection_run_whose_changes_can_be_undone() {
    let learn = json!({
        "reason": "They object to every gym mailing.",
        "evidence": ["Weekly digest from the gym: \"I never read these\""],
        "memory": { "target": "profile", "action": "add", "text": "Does not want gym newsletters" },
    });
    let keep = json!({
        "reason": "Sending the expense report took four steps and will come up monthly.",
        "skill": { "name": "expense-report", "description": "Sending the monthly expense report", "body": "1. Find it.\n2. Send it." },
    });
    let (l, s) = (learn.clone(), keep.clone());
    let agent = FakeAgent::new(move |_| Scripted {
        text: "Two changes.".into(),
        tokens: 4200,
        // The third repeats the first: nothing would change, so it is refused.
        calls: [&l, &s, &l].map(|args| (reflect::PROPOSE.to_string(), args.clone())).to_vec(),
        ..Default::default()
    })
    .saying(vec![Message::user("Send the expense report to accounting"), Message::assistant("Sent.")]);
    let notes = vec![told(1, "Weekly digest from the gym", Some("down")), told(2, "Membership offer", Some("muted"))];
    let w = world("en", "", (Vec::new(), notes), json!({}), agent).await;
    let publish = |topic: &str, payload: Value| w.k.bus().publish(Event::new(topic, "test", payload));

    // Approval is left to the arithmetic; objections and what the user wrote are kept.
    publish(notify::TOPIC_FEEDBACK, json!({ "id": "n1", "signal": "down", "note": "I never read these" }));
    publish(notify::TOPIC_FEEDBACK, json!({ "id": "n2", "signal": "muted", "note": "" }));
    publish(notify::TOPIC_FEEDBACK, json!({ "id": "n3", "signal": "up", "note": "" }));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let cycle = pass(&w.k).await;
    assert_eq!((cycle.signals, cycle.skipped.as_deref()), (2, Some("nothing")), "two objections are not yet enough");
    assert!(w.agent.runs().is_empty());

    // A chat turn that took four tool calls: work worth a procedure.
    let steps: Vec<Value> = ["mail.search", "mail.read", "mail.read", "mail.send"]
        .iter()
        .map(|name| json!({ "name": name, "arguments": {}, "ok": true, "preview": "" }))
        .collect();
    publish(
        agent::TOPIC_FINISHED,
        json!({
            "run": "r9", "session": "s9", "kind": "chat", "text": "Sent the expense report.", "steps": steps,
            "usage": { "input": 1, "output": 1, "cached": 0 }, "end": "done",
        }),
    );
    tokio::time::sleep(Duration::from_millis(50)).await;

    let cycle = pass(&w.k).await;
    assert_eq!(
        (cycle.signals, cycle.proposals, cycle.run.as_deref(), cycle.tokens, cycle.skipped),
        (4, 2, Some("run1"), 4200, None)
    );
    let runs: Vec<RunRequest> = w.agent.runs();
    assert_eq!((runs.len(), runs[0].kind, runs[0].budget), (1, RunKind::Reflect, Some(30_000)));
    let input = &runs[0].input;
    assert!(
        input.contains(
            "How the user reacted to what you told them:\n\
             - Membership offer: you asked not to be disturbed for this kind of thing\n\
             - Weekly digest from the gym: you said it was not worth your attention — \"I never read these\""
        ),
        "{input}"
    );
    assert!(
        input.contains(
            "Work that took several steps:\n\
             - chat (s9): you called mail.search, mail.read, mail.read, mail.send. Sent the expense report."
        ),
        "{input}"
    );
    assert!(input.contains("From conversations:\nuser: Send the expense report to accounting\nyou: Sent."), "{input}");

    // The run's proposals were applied on its word, by this plugin.
    assert_eq!(w.memory.calls(memory::REMEMBER), vec![learn["memory"].clone(), learn["memory"].clone()]);
    assert_eq!(w.memory.callers(memory::REMEMBER)[0], "reflect");
    assert_eq!(w.skills.calls(skills::WRITE).len(), 1);
    let all = log(&w.k).await;
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|p| p.by == "agent:reflect:run1" && p.state == State::Applied));
    assert_eq!(all[0].summary, "Keep a procedure: expense-report");
    assert_eq!(all[1].summary, "Remember: Does not want gym newsletters");
    assert_eq!(all[1].reason, "They object to every gym mailing.");
    assert_eq!(all[1].evidence, ["Weekly digest from the gym: \"I never read these\""]);

    // Each can be taken back on its own.
    proposal(&w.k, reflect::UNDO, json!({ "id": all[1].id }), "ui").await.unwrap();
    let last = w.memory.calls(memory::REMEMBER).pop().unwrap();
    assert_eq!((last["action"].as_str(), last["old"].as_str()), (Some("remove"), Some("Does not want gym newsletters")));
    proposal(&w.k, reflect::UNDO, json!({ "id": all[0].id }), "ui").await.unwrap();
    assert_eq!(w.skills.calls(skills::REVERT), vec![json!({ "version": 7 })]);

    // What was gone through is not gone through again.
    let cycle = pass(&w.k).await;
    assert_eq!((cycle.signals, cycle.skipped.as_deref()), (0, Some("nothing")));
    assert_eq!(w.agent.runs().len(), 1);

    // Only a reflection run may propose, and only one thing with a reason.
    let chat = proposal(&w.k, reflect::PROPOSE, learn.clone(), "agent:chat:r1").await.unwrap_err();
    assert!(chat.contains("Only a reflection run can propose changes."), "{chat}");
    let both = json!({ "reason": "x", "memory": learn["memory"], "skill": keep["skill"] });
    let err = proposal(&w.k, reflect::PROPOSE, both, "agent:reflect:r2").await.unwrap_err();
    assert!(err.contains("exactly one thing"), "{err}");
    let err = proposal(&w.k, reflect::PROPOSE, json!({ "reason": " ", "skill": keep["skill"] }), "agent:reflect:r2").await.unwrap_err();
    assert!(err.contains("Say why."), "{err}");
}

#[tokio::test]
async fn with_review_on_nothing_changes_until_the_user_says_yes() {
    let w = world("en", "review = true\nmax_proposals = 1", mostly_wasted(), json!({}), silent()).await;

    assert_eq!(pass(&w.k).await.proposals, 1);
    assert!(w.config.calls(settings::EVOLVE).is_empty(), "it waits for an answer");
    let status: Status = serde_json::from_value(call(&w.k, reflect::STATUS, json!({}), "ui").await.unwrap()).unwrap();
    assert_eq!((status.pending, status.review, status.last.map(|c| c.proposals)), (1, true, Some(1)));
    // An open question is not asked twice.
    assert_eq!(pass(&w.k).await.proposals, 0);
    let waiting = log(&w.k).await;
    assert_eq!((waiting.len(), waiting[0].state), (1, State::Pending));

    let yes = proposal(&w.k, reflect::DECIDE, json!({ "id": waiting[0].id, "approve": true }), "ui").await.unwrap();
    assert_eq!(yes.state, State::Applied);
    assert_eq!(w.config.calls(settings::EVOLVE), vec![threshold_change(0.8)]);
    let err = proposal(&w.k, reflect::DECIDE, json!({ "id": waiting[0].id, "approve": false }), "ui").await.unwrap_err();
    assert!(err.contains("not waiting for an answer"), "{err}");

    // The model's proposals wait as well, and one run may make only so many.
    let learn = json!({
        "reason": "They said so twice.",
        "memory": { "target": "profile", "action": "add", "text": "Prefers summaries in the evening" },
    });
    let asked = proposal(&w.k, reflect::PROPOSE, learn.clone(), "agent:reflect:r5").await.unwrap();
    assert_eq!(asked.state, State::Pending);
    let more = json!({ "reason": "And this.", "memory": { "action": "add", "text": "Something else" } });
    let err = proposal(&w.k, reflect::PROPOSE, more, "agent:reflect:r5").await.unwrap_err();
    assert!(err.contains("That is enough for one pass (1 proposals)"), "{err}");

    // A no is remembered: the next reflection does not ask the same again.
    let no = proposal(&w.k, reflect::DECIDE, json!({ "id": asked.id, "approve": false }), "ui").await.unwrap();
    assert_eq!(no.state, State::Rejected);
    assert!(w.memory.calls(memory::REMEMBER).is_empty());
    let err = proposal(&w.k, reflect::PROPOSE, learn, "agent:reflect:r6").await.unwrap_err();
    assert!(err.contains("said no"), "{err}");
    let rejected: Vec<Proposal> =
        serde_json::from_value(call(&w.k, reflect::LOG, json!({ "state": "rejected" }), "ui").await.unwrap()).unwrap();
    assert_eq!(rejected.len(), 1);
}

#[tokio::test]
async fn the_log_is_written_in_the_users_language() {
    let w = world("zh-CN", "", mostly_wasted(), json!({}), silent()).await;
    pass(&w.k).await;
    let p = &log(&w.k).await[0];
    assert_eq!(p.summary, "在“标准”档位下更少立即提醒你（0.75 → 0.80）");
    assert_eq!(p.reason, "最近 8 次立即提醒里，有 6 次并不值得。");
    assert_eq!(p.evidence[0], "Mail 1：没有值得告诉你的内容");

    let w = world("ja", "", mostly_wasted(), json!({}), silent()).await;
    pass(&w.k).await;
    let p = &log(&w.k).await[0];
    assert_eq!(p.summary, "「標準」レベルで、すぐに知らせる頻度を下げる（0.75 → 0.80）");
    let err = proposal(&w.k, reflect::UNDO, json!({ "id": 99 }), "ui").await.unwrap_err();
    assert!(err.contains("提案 99 はありません。"), "{err}");
}
