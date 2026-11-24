//! Replays items through the wake plugin with a scripted judge and a scripted agent.
//! No model is called.

use axon_contracts::agent::RunKind;
use axon_contracts::item::Hints;
use axon_contracts::wake::{self, reason, Action, Decision, LevelState, Watch};
use axon_contracts::Item;
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{json, Error, Kernel, Layer, Value};
use axon_testkit::{answer, FakeAgent, FakeJudge, Scripted};
use axon_wake::Wake;
use std::collections::BTreeMap;
use std::time::Duration;

fn layers(wake_config: &str) -> Vec<Layer> {
    let text = format!(
        r#"
[[entry]]
id = "judge"
name = "judge"

[[entry]]
id = "agent"
name = "agent"

[[entry]]
id = "wake"
name = "wake"
[entry.config]
{wake_config}
"#
    );
    vec![Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]
}

async fn kernel(judge: &FakeJudge, agent: &FakeAgent, wake_config: &str) -> Kernel {
    let (j, a) = (judge.clone(), agent.clone());
    let k = Kernel::builder()
        .plugin(move || j.clone())
        .plugin(move || a.clone())
        .plugin(Wake::default)
        .build()
        .unwrap();
    let reports = k.start(&layers(wake_config)).await.unwrap();
    for r in &reports {
        assert_eq!(
            serde_json::to_value(&r.status).unwrap()["state"],
            "started",
            "{r:?}"
        );
        // Without the models plugin the budget counts wake's own runs.
        assert!(r.missing.iter().all(|m| m == "models.spend"), "{r:?}");
    }
    k
}

fn mail(id: &str, from: &str, title: &str) -> Item {
    Item {
        kind: "mail".into(),
        id: id.into(),
        source: "mail-imap#test".into(),
        ts: 1,
        from: Some(from.into()),
        title: title.into(),
        text: format!("body of {title}"),
        ..Default::default()
    }
}

async fn consider(k: &Kernel, item: &Item) -> Decision {
    let out = k
        .invoke(wake::CONSIDER, serde_json::to_value(item).unwrap(), "test")
        .await
        .unwrap();
    serde_json::from_value(out).unwrap()
}

async fn call<T: serde::de::DeserializeOwned>(k: &Kernel, cap: &str, args: Value) -> T {
    serde_json::from_value(k.invoke(cap, args, "test").await.unwrap()).unwrap()
}

/// Waits until the item's decision carries the outcome of its run.
async fn outcome(k: &Kernel, item: &Item) -> Decision {
    for _ in 0..200 {
        let log: Vec<Decision> = call(k, wake::LOG, json!({})).await;
        if let Some(d) = log
            .into_iter()
            .find(|d| d.item.id == item.id && d.outcome.is_some())
        {
            return d;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("no run outcome for {}", item.id);
}

fn quiet_agent() -> FakeAgent {
    FakeAgent::new(|_| Scripted {
        tokens: 100,
        ..Default::default()
    })
}

#[tokio::test]
async fn the_attention_level_sets_the_granularity() {
    // The same two judge answers, replayed at each level.
    let judge = FakeJudge::new(|req| {
        let likely = req.state.contains("pressing");
        Ok(BTreeMap::from([(
            wake::Q_WAKE.to_string(),
            if likely {
                answer(&[("now", 0.60), ("later", 0.25), ("ignore", 0.15)])
            } else {
                answer(&[("now", 0.20), ("later", 0.20), ("ignore", 0.60)])
            },
        )]))
    });
    let agent = quiet_agent();
    let k = kernel(&judge, &agent, "").await;

    let expected = [
        ("quiet", Action::Batch, Action::Store),
        ("standard", Action::Batch, Action::Store),
        ("focused", Action::Immediate, Action::Batch),
        ("heightened", Action::Immediate, Action::Batch),
    ];
    for (level, likely, unlikely) in expected {
        let state: LevelState = call(&k, wake::SET_LEVEL, json!({ "level": level })).await;
        assert_eq!(state.level, level);
        let a = consider(&k, &mail(&format!("{level}-a"), "a@x.test", "pressing")).await;
        let b = consider(&k, &mail(&format!("{level}-b"), "b@x.test", "routine")).await;
        assert_eq!((a.action, b.action), (likely, unlikely), "level {level}");
        assert_eq!(a.level, level);
    }

    let err = k
        .invoke(wake::SET_LEVEL, json!({ "level": "panic" }), "test")
        .await
        .unwrap_err();
    assert!(matches!(err, Error::InvalidArgs { .. }));
}

#[tokio::test]
async fn an_immediate_wake_hands_the_model_the_item_and_the_confidence() {
    let judge = FakeJudge::uniform(&[0.9, 0.08, 0.02]);
    let agent = FakeAgent::new(|req| Scripted {
        notifies: req.items[0].title.contains("offer"),
        tokens: 1200,
        ..Default::default()
    });
    let k = kernel(&judge, &agent, "").await;
    let mut events = k.subscribe(wake::TOPIC_DECIDED);

    let offer = mail("m1", "hr@corp.test", "Your offer");
    let d = consider(&k, &offer).await;
    assert_eq!((d.action, d.reason.as_str()), (Action::Immediate, reason::NOW));
    assert!(d.outcome.is_none());

    let done = outcome(&k, &offer).await;
    assert_eq!(done.outcome.as_deref(), Some("notified"));
    assert_eq!(done.tokens, 1200);
    assert_eq!(done.run.as_deref(), Some("run1"));

    let runs = agent.runs();
    assert_eq!(runs.len(), 1);
    let run = &runs[0];
    assert_eq!(run.kind, RunKind::Wake);
    assert_eq!(run.items, vec![offer.clone()]);
    assert_eq!(run.level.as_deref(), Some("standard"));
    assert_eq!(run.verdicts.len(), 1);
    assert_eq!(run.verdicts[0].question, wake::Q_WAKE);
    assert_eq!(run.verdicts[0].choice, "now");
    assert!((run.verdicts[0].confidence - 0.9).abs() < 1e-9);

    // The model looked and chose not to disturb: recorded as quiet, for calibration.
    let dull = mail("m2", "hr@corp.test", "Holiday schedule");
    consider(&k, &dull).await;
    assert_eq!(outcome(&k, &dull).await.outcome.as_deref(), Some("quiet"));

    // Each item is announced when decided and again when its run ends.
    let first = events.recv().await.unwrap();
    let second = events.recv().await.unwrap();
    assert!(first.payload["outcome"].is_null());
    assert_eq!(second.payload["outcome"], "notified");

    let state: LevelState = call(&k, wake::LEVEL, json!({})).await;
    assert_eq!(state.spent_today, 2400);
}

#[tokio::test]
async fn rules_decide_for_free() {
    let judge = FakeJudge::uniform(&[0.9, 0.08, 0.02]);
    let agent = quiet_agent();
    let k = kernel(
        &judge,
        &agent,
        "[entry.config.rules]\nblocked = [\"@spam.test\"]\nvip = [\"Boss\"]\n",
    )
    .await;

    let d = consider(&k, &mail("r1", "Deals <deals@spam.test>", "50% off")).await;
    assert_eq!((d.action, d.reason.as_str()), (Action::Store, reason::RULE_BLOCKED));

    let mut list = mail("r2", "news@list.test", "Weekly digest");
    list.hints = Hints {
        bulk: true,
        ..Default::default()
    };
    let d = consider(&k, &list).await;
    assert_eq!((d.action, d.reason.as_str()), (Action::Store, reason::RULE_BULK));
    assert_eq!(judge.calls(), 0, "rules must not spend judge calls");

    let vip = mail("r3", "The Boss <boss@corp.test>", "Call me");
    let d = consider(&k, &vip).await;
    assert_eq!((d.action, d.reason.as_str()), (Action::Immediate, reason::RULE_VIP));
    outcome(&k, &vip).await;
    assert_eq!(judge.calls(), 0);
    // Nothing was stored unread without a trace: all three are in the log.
    let log: Vec<Decision> = call(&k, wake::LOG, json!({})).await;
    assert_eq!(log.len(), 3);
    assert_eq!(agent.runs().len(), 1, "only the VIP item woke the model");
}

#[tokio::test]
async fn a_watch_the_model_set_wakes_it_for_a_match() {
    let judge = FakeJudge::new(|req| {
        let lease = req.state.contains("lease");
        Ok(req
            .questions
            .keys()
            .map(|name| {
                let a = if name == wake::Q_WAKE {
                    answer(&[("now", 0.1), ("later", 0.2), ("ignore", 0.7)])
                } else if lease {
                    answer(&[("match", 0.85), ("no_match", 0.15)])
                } else {
                    answer(&[("match", 0.05), ("no_match", 0.95)])
                };
                (name.clone(), a)
            })
            .collect())
    });
    let agent = quiet_agent();
    let k = kernel(&judge, &agent, "").await;

    // Registered by the model during a chat run.
    let w: Watch = serde_json::from_value(
        k.invoke(
            wake::WATCH,
            json!({ "condition": "a reply from the landlord about the lease renewal" }),
            "agent:chat:run7",
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(w.by, "agent:chat:run7");
    assert!(w.expires > w.created);

    let hit = mail("w1", "landlord@home.test", "Re: lease renewal");
    let d = consider(&k, &hit).await;
    assert_eq!((d.action, d.reason.as_str()), (Action::Immediate, reason::WATCH));
    let miss = consider(&k, &mail("w2", "shop@store.test", "Receipt")).await;
    assert_eq!(miss.action, Action::Store);

    // The judge was asked the watch as a question of its own…
    let req = judge.requests.lock().unwrap()[0].clone();
    let q = &req.questions[&format!("watch:{}", w.id)];
    assert!(q.instructions.contains("landlord"));
    assert_eq!(q.criteria, vec!["match", "no_match"]);

    // …and the model is told which watch fired, in the words it was registered with.
    outcome(&k, &hit).await;
    let run = &agent.runs()[0];
    let v = run.verdicts.iter().find(|v| v.question.starts_with("watch:")).unwrap();
    assert_eq!(v.instructions, w.condition);
    assert_eq!(v.choice, "match");
    assert!((v.confidence - 0.85).abs() < 1e-9);

    let watches: Vec<Watch> = call(&k, wake::WATCHES, json!({})).await;
    assert_eq!(watches[0].hits, 1);
    let removed: Value = call(&k, wake::UNWATCH, json!({ "id": w.id })).await;
    assert_eq!(removed["removed"], true);
}

#[tokio::test]
async fn batched_items_reach_the_model_in_one_run() {
    let judge = FakeJudge::uniform(&[0.3, 0.5, 0.2]);
    let agent = FakeAgent::new(|_| Scripted {
        notifies: true,
        tokens: 900,
        ..Default::default()
    });
    let k = kernel(&judge, &agent, "").await;

    for i in 0..3 {
        let d = consider(&k, &mail(&format!("b{i}"), "a@x.test", "fyi")).await;
        assert_eq!((d.action, d.reason.as_str()), (Action::Batch, reason::LATER));
    }
    // Seen twice, decided once.
    consider(&k, &mail("b0", "a@x.test", "fyi")).await;
    assert_eq!(judge.calls(), 3);
    assert!(agent.runs().is_empty(), "nothing wakes the model before the batch");
    let state: LevelState = call(&k, wake::LEVEL, json!({})).await;
    assert_eq!(state.pending, 3);

    let flushed: Value = call(&k, wake::FLUSH, json!({})).await;
    assert_eq!(flushed["items"], 3);
    let runs = agent.runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].kind, RunKind::Batch);
    assert_eq!(runs[0].items.len(), 3);
    assert_eq!(runs[0].verdicts.len(), 3);

    let state: LevelState = call(&k, wake::LEVEL, json!({})).await;
    assert_eq!((state.pending, state.spent_today), (0, 900));
    let log: Vec<Decision> = call(&k, wake::LOG, json!({ "action": "batch" })).await;
    assert!(log.iter().all(|d| d.outcome.as_deref() == Some("notified") && d.tokens == 300));

    let again: Value = call(&k, wake::FLUSH, json!({})).await;
    assert_eq!(again["items"], 0);
    assert_eq!(agent.runs().len(), 1);
}

#[tokio::test]
async fn a_spent_budget_turns_immediate_wakes_into_batch() {
    let judge = FakeJudge::uniform(&[0.95, 0.04, 0.01]);
    let agent = FakeAgent::new(|_| Scripted {
        tokens: 5_000,
        ..Default::default()
    });
    let config = "level = \"tight\"\n[entry.config.levels.tight]\nimmediate = 0.5\nbatch = 0.2\nwatch = 0.5\nbatch_minutes = 60\ndaily_tokens = 4000\n";
    let k = kernel(&judge, &agent, config).await;

    let first = mail("t1", "a@x.test", "urgent one");
    assert_eq!(consider(&k, &first).await.action, Action::Immediate);
    outcome(&k, &first).await;

    let d = consider(&k, &mail("t2", "a@x.test", "urgent two")).await;
    assert_eq!((d.action, d.reason.as_str()), (Action::Batch, reason::BUDGET));
    assert_eq!(agent.runs().len(), 1);
}

#[tokio::test]
async fn failures_never_lose_an_item() {
    // The judge is down: the item goes to the batch, where the model will see it.
    let judge = FakeJudge::new(|_| Err(Error::plugin("judge unreachable")));
    let agent = FakeAgent::new(|_| Scripted {
        error: Some("model unreachable".into()),
        ..Default::default()
    });
    let k = kernel(&judge, &agent, "[entry.config.rules]\nvip = [\"boss\"]\n").await;
    let d = consider(&k, &mail("f1", "a@x.test", "anything")).await;
    assert_eq!((d.action, d.reason.as_str()), (Action::Batch, reason::JUDGE_FAILED));

    // The run fails: the item stays pending for the next batch.
    let vip = mail("f2", "boss@corp.test", "important");
    consider(&k, &vip).await;
    assert_eq!(outcome(&k, &vip).await.outcome.as_deref(), Some("failed"));
    let state: LevelState = call(&k, wake::LEVEL, json!({})).await;
    assert_eq!(state.pending, 2);
}

#[tokio::test]
async fn a_learned_prior_moves_one_sender_only() {
    let judge = FakeJudge::uniform(&[0.6, 0.2, 0.2]);
    let agent = quiet_agent();
    let k = kernel(
        &judge,
        &agent,
        "[entry.config.priors]\n\"@school.test\" = 0.2\n\"@noise.test\" = -5.0\n",
    )
    .await;
    assert_eq!(consider(&k, &mail("p1", "x@other.test", "a")).await.action, Action::Batch);
    assert_eq!(
        consider(&k, &mail("p2", "teacher@school.test", "a")).await.action,
        Action::Immediate
    );
    // A prior is capped: 0.6 - 0.3 = 0.3, plus later 0.2 still clears the batch threshold.
    assert_eq!(consider(&k, &mail("p3", "x@noise.test", "a")).await.action, Action::Batch);
}
