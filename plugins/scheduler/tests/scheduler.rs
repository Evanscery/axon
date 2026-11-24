use axon_contracts::agent::{self, RunKind};
use axon_contracts::schedule::{self, Fired, Task, When};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{json, Kernel, Layer, Store, Value};
use axon_scheduler::Scheduler;
use axon_testkit::{FakeAgent, Scripted};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const MINUTE: i64 = 60_000;

/// Tokyo wall-clock time as milliseconds since the epoch.
fn tokyo(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(&format!("{text}:00+09:00")).unwrap().timestamp_millis()
}

struct Setup {
    k: Kernel,
    agent: FakeAgent,
    clock: Arc<AtomicI64>,
}

async fn start(store: Store, clock: Arc<AtomicI64>) -> Setup {
    // A task whose prompt says "fail" fails as a run without a working key would.
    let agent = FakeAgent::new(|r| Scripted {
        error: r.input.contains("fail").then(|| "models: role chat failed: ds/ds-chat: status 401".to_string()),
        ..Scripted::default()
    });
    let (a, c) = (agent.clone(), clock.clone());
    let k = Kernel::builder()
        .store(store)
        .plugin(move || a.clone())
        .plugin(move || {
            let c = c.clone();
            Scheduler::with_clock(move || c.load(Ordering::SeqCst))
        })
        .build()
        .unwrap();
    let layer = Layer::from_toml(
        LAYER_DEFAULT,
        "[[entry]]\nid = \"agent\"\nname = \"agent\"\n\
         [[entry]]\nid = \"scheduler\"\nname = \"scheduler\"\n[entry.config]\ntimezone = \"Asia/Tokyo\"\npoll_seconds = 0.02\n",
    )
    .unwrap();
    k.start(&[layer]).await.unwrap();
    Setup { k, agent, clock }
}

/// Monday 2026-11-16, 07:00 in Tokyo.
async fn setup() -> Setup {
    start(Store::memory().unwrap(), Arc::new(AtomicI64::new(tokyo("2026-11-16T07:00")))).await
}

impl Setup {
    async fn add(&self, caller: &str, task: Value) -> Result<Task, String> {
        self.k
            .invoke(schedule::ADD, task, caller)
            .await
            .map(|v| serde_json::from_value(v).unwrap())
            .map_err(|e| e.to_string())
    }

    async fn list(&self) -> Vec<Task> {
        serde_json::from_value(self.k.invoke(schedule::LIST, json!({}), "ui").await.unwrap()).unwrap()
    }

    /// Waits until the agent has been asked to run `n` times.
    async fn runs(&self, n: usize) -> Vec<agent::RunRequest> {
        for _ in 0..300 {
            if self.agent.runs().len() >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // Long enough for a wrong extra firing to show up.
        tokio::time::sleep(Duration::from_millis(80)).await;
        let runs = self.agent.runs();
        assert_eq!(runs.len(), n, "{runs:?}");
        runs
    }
}

#[tokio::test]
async fn a_one_shot_task_runs_the_model_once_when_it_is_due() {
    let s = setup().await;
    let mut fired = s.k.subscribe(schedule::TOPIC_FIRED);
    let t = s
        .add("agent:chat:r1", json!({ "title": "Rent", "when": { "in": 10 }, "prompt": "Remind the user to pay the rent." }))
        .await
        .unwrap();
    assert_eq!(t.when, When::At("2026-11-16T07:10".into()));
    assert_eq!((t.next, t.by.as_str()), (Some(tokyo("2026-11-16T07:10")), "agent:chat:r1"));

    s.clock.fetch_add(9 * MINUTE, Ordering::SeqCst);
    s.runs(0).await;
    s.clock.fetch_add(MINUTE, Ordering::SeqCst);
    let runs = s.runs(1).await;
    assert_eq!(runs[0].kind, RunKind::Schedule);
    assert_eq!(runs[0].session, None, "a scheduled run never continues the chat");
    assert_eq!(runs[0].input, "Scheduled task: Rent (due 2026-11-16T07:10)\n\nRemind the user to pay the rent.");

    let f: Fired = serde_json::from_value(fired.recv().await.unwrap().payload.clone()).unwrap();
    assert_eq!((f.id, f.late), (t.id.unwrap(), false));
    assert!(s.list().await.is_empty(), "a one-shot task is gone once it fired");
}

#[tokio::test]
async fn a_failed_task_stays_with_why_and_running_it_again_clears_that() {
    let s = setup().await;
    let mut changed = s.k.subscribe(schedule::TOPIC_CHANGED);
    let t = s.add("ui", json!({ "title": "Brief", "when": { "in": 1 }, "prompt": "fail: summarise the news" })).await.unwrap();
    let every = s.add("ui", json!({ "title": "Inbox", "when": { "every": 30 }, "prompt": "fail: look at the inbox" })).await.unwrap();
    s.clock.fetch_add(MINUTE, Ordering::SeqCst);
    s.runs(1).await;
    let mut kept = Vec::new();
    for _ in 0..100 {
        kept = s.list().await;
        if kept.iter().any(|x| x.failed.is_some()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let one = kept.iter().find(|x| x.id == t.id).expect("a failed one-shot task is kept");
    let told: Task = serde_json::from_value(changed.recv().await.unwrap().payload.clone()).unwrap();
    assert_eq!(told.id, t.id);
    assert!(one.paused && one.next.is_none());
    assert!(one.failed.as_ref().unwrap().reason.contains("401"), "{one:?}");

    // Run again: added anew, the failure is cleared and it fires.
    let again = s.add("ui", json!({ "id": t.id, "title": "Brief", "when": { "in": 1 }, "prompt": "summarise the news" })).await.unwrap();
    assert!(again.failed.is_none() && !again.paused);
    s.clock.fetch_add(MINUTE, Ordering::SeqCst);
    s.runs(2).await;
    let left: Vec<_> = s.list().await.into_iter().map(|x| x.id).collect();
    assert_eq!(left, [every.id.clone()], "the one-shot went through and is gone");

    // A repeating task carries its last failure, and loses it once a run works.
    s.clock.fetch_add(29 * MINUTE, Ordering::SeqCst);
    s.runs(3).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(s.list().await[0].failed.is_some());
}

#[tokio::test]
async fn a_repeating_task_follows_the_users_time_zone_and_fires_once_when_it_was_missed() {
    let s = setup().await;
    let t = s
        .add("ui", json!({ "title": "Inbox", "when": { "cron": "0  8 * * 1-5" }, "prompt": "Summarise the inbox." }))
        .await
        .unwrap();
    assert_eq!((t.when.clone(), t.by.as_str()), (When::Cron("0 8 * * 1-5".into()), "user"));
    assert_eq!(t.next, Some(tokyo("2026-11-16T08:00")));

    s.clock.store(tokyo("2026-11-16T08:00"), Ordering::SeqCst);
    let runs = s.runs(1).await;
    assert!(!runs[0].input.contains("late"), "{}", runs[0].input);
    let listed = s.list().await;
    assert_eq!((listed[0].next, listed[0].last), (Some(tokyo("2026-11-17T08:00")), Some(tokyo("2026-11-16T08:00"))));

    // The device is off from Monday to Thursday noon: three firings were missed, one happens.
    let mut fired = s.k.subscribe(schedule::TOPIC_FIRED);
    s.clock.store(tokyo("2026-11-19T12:00"), Ordering::SeqCst);
    let runs = s.runs(2).await;
    assert!(runs[1].input.contains("due 2026-11-17T08:00") && runs[1].input.contains("now is 2026-11-19T12:00"), "{}", runs[1].input);
    assert!(fired.recv().await.unwrap().payload["late"].as_bool().unwrap());
    assert_eq!(s.list().await[0].next, Some(tokyo("2026-11-20T08:00")));
}

#[tokio::test]
async fn tasks_survive_a_restart_and_catch_up() {
    let store = Store::memory().unwrap();
    let clock = Arc::new(AtomicI64::new(tokyo("2026-11-16T07:00")));
    let s = start(store.clone(), clock.clone()).await;
    s.add("ui", json!({ "title": "Call the dentist", "when": { "at": "2026-11-16T09:00" }, "prompt": "Remind me." })).await.unwrap();
    s.add("ui", json!({ "title": "Paused", "when": { "at": "2026-11-16T09:00" }, "prompt": "x", "paused": true })).await.unwrap();
    s.k.stop().await;

    clock.store(tokyo("2026-11-16T10:30"), Ordering::SeqCst);
    let s = start(store, clock).await;
    let runs = s.runs(1).await;
    assert!(runs[0].input.contains("Call the dentist") && runs[0].input.contains("running late"), "{}", runs[0].input);
    let left = s.list().await;
    assert_eq!(left.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Paused"]);

    // Replacing it by id un-pauses it; removing works by id.
    let id = left[0].id.clone().unwrap();
    let t = s.add("ui", json!({ "id": id, "title": "Paused", "when": { "every": 60 }, "prompt": "x" })).await.unwrap();
    assert_eq!(t.next, Some(tokyo("2026-11-16T11:30")));
    assert_eq!(s.list().await.len(), 1);
    assert_eq!(s.k.invoke(schedule::REMOVE, json!({ "id": id }), "ui").await.unwrap()["removed"], true);
    assert_eq!(s.k.invoke(schedule::REMOVE, json!({ "id": id }), "ui").await.unwrap()["removed"], false);
}

#[tokio::test]
async fn what_cannot_be_scheduled_is_explained_to_whoever_asked() {
    let s = setup().await;
    let model = "agent:chat:r1";
    for (task, expect) in [
        (json!({ "title": "t", "when": { "at": "2026-11-15T09:00" }, "prompt": "p" }), "has passed; it is now 2026-11-16T07:00"),
        (json!({ "title": "t", "when": { "at": "tomorrow morning" }, "prompt": "p" }), "is not a time"),
        (json!({ "title": "t", "when": { "cron": "every day" }, "prompt": "p" }), "is not a cron expression"),
        (json!({ "title": "t", "when": { "cron": "* * * * *" }, "prompt": "p" }), "at most every 15 minutes"),
        (json!({ "title": "t", "when": { "every": 5 }, "prompt": "p" }), "at most every 15 minutes"),
        (json!({ "title": "t", "when": { "in": 5 } }), "`prompt` is required"),
        (json!({ "title": " ", "when": { "in": 5 }, "prompt": "p" }), "title is required"),
    ] {
        let err = s.add(model, task).await.unwrap_err();
        assert!(err.contains(expect), "{err}");
    }
    assert!(s.list().await.is_empty());
}

#[tokio::test]
async fn only_the_user_can_schedule_a_direct_capability_call() {
    let s = setup().await;
    let task = json!({
        "title": "Direct", "when": { "in": 1 },
        "call": { "capability": "agent.run", "arguments": { "kind": "reflect", "input": "called directly" } }
    });
    let err = s.add("agent:wake:r9", task.clone()).await.unwrap_err();
    assert!(err.contains("refused") && err.contains("runs as a prompt"), "{err}");

    s.add("ui", task).await.unwrap();
    s.clock.fetch_add(MINUTE, Ordering::SeqCst);
    let runs = s.runs(1).await;
    assert_eq!((runs[0].kind, runs[0].input.as_str()), (RunKind::Reflect, "called directly"));
}

/// What the shell of a phone relies on: it is told when the next task is due, and when
/// the alarm wakes the device, the scheduler fires at once and says when it is done.
#[tokio::test]
async fn the_shell_is_told_when_to_wake_and_a_check_fires_what_is_due() {
    let clock = Arc::new(AtomicI64::new(tokyo("2026-11-16T07:00")));
    let agent = FakeAgent::new(|_| Scripted::default());
    let (a, c) = (agent.clone(), clock.clone());
    let k = Kernel::builder()
        .plugin(move || a.clone())
        .plugin(move || {
            let c = c.clone();
            Scheduler::with_clock(move || c.load(Ordering::SeqCst))
        })
        .build()
        .unwrap();
    let mut next = k.subscribe(schedule::TOPIC_NEXT);
    // The device sleeps: the scheduler's own timer would not look for an hour.
    let layer = Layer::from_toml(
        LAYER_DEFAULT,
        "[[entry]]\nid = \"agent\"\nname = \"agent\"\n\
         [[entry]]\nid = \"scheduler\"\nname = \"scheduler\"\n[entry.config]\ntimezone = \"Asia/Tokyo\"\npoll_seconds = 3600\n",
    )
    .unwrap();
    k.start(&[layer]).await.unwrap();
    let told = |e: Option<std::sync::Arc<axon_kernel::Event>>| -> schedule::Next {
        serde_json::from_value(e.expect("the bus").payload.clone()).unwrap()
    };
    assert_eq!(told(soon(&mut next).await), schedule::Next { at: None }, "nothing to wake for");

    k.invoke(schedule::ADD, json!({ "title": "Inbox", "when": { "at": "2026-11-16T08:00" }, "prompt": "Summarise." }), "ui")
        .await
        .unwrap();
    assert_eq!(told(soon(&mut next).await).at, Some(tokyo("2026-11-16T08:00")));

    // The alarm rings at 08:00.
    clock.store(tokyo("2026-11-16T08:00"), Ordering::SeqCst);
    let checked: schedule::Checked =
        serde_json::from_value(k.invoke(schedule::CHECK, json!({ "wait_seconds": 5 }), "shell").await.unwrap()).unwrap();
    assert_eq!(checked, schedule::Checked { fired: 1, idle: true });
    assert_eq!(agent.runs().len(), 1);
    assert_eq!(told(soon(&mut next).await), schedule::Next { at: None });

    // Nothing more is due: a check fires nothing.
    let again: schedule::Checked =
        serde_json::from_value(k.invoke(schedule::CHECK, json!({}), "shell").await.unwrap()).unwrap();
    assert_eq!(again, schedule::Checked { fired: 0, idle: true });
    k.stop().await;
}

async fn soon(next: &mut axon_kernel::Subscription) -> Option<std::sync::Arc<axon_kernel::Event>> {
    tokio::time::timeout(Duration::from_secs(2), next.recv()).await.expect("told in time")
}
