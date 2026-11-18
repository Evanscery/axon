use axon_contracts::notify::{self, Notification};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{json, Error, Kernel, Layer, Value};
use axon_notify::Notify;

async fn kernel() -> Kernel {
    let k = Kernel::builder().plugin(Notify::default).build().unwrap();
    let layer = Layer::from_toml(LAYER_DEFAULT, "[[entry]]\nid = \"notify\"\nname = \"notify\"\n[entry.config]\nbody_chars = 40\n").unwrap();
    k.start(&[layer]).await.unwrap();
    k
}

fn message() -> Value {
    json!({
        "urgency": "urgent", "title": "Offer from Corp", "body": "Reply by Friday; draft ready.",
        "refs": [{ "kind": "mail", "source": "main", "id": "INBOX:1:42", "label": "Your offer" }],
        "actions": [{ "label": "Send reply", "capability": "mail.send", "arguments": { "draft": "d1" } }]
    })
}

#[tokio::test]
async fn only_a_model_run_can_notify_the_user() {
    let k = kernel().await;
    let mut sent = k.subscribe(notify::TOPIC_SENT);
    for caller in ["mail-imap", "wake", "ui", "agent", "agent:bogus:1"] {
        let err = k.invoke(notify::SEND, message(), caller).await.unwrap_err();
        assert!(matches!(err, Error::Refused(_)), "{caller}: {err}");
    }
    let out = k.invoke(notify::SEND, message(), "agent:wake:RUN7").await.unwrap();
    let ev = sent.recv().await.unwrap();
    let n: Notification = serde_json::from_value(ev.payload.clone()).unwrap();
    assert_eq!((n.id.as_str(), n.run.as_str()), (out["id"].as_str().unwrap(), "RUN7"));
    assert_eq!(n.content.refs[0].id, "INBOX:1:42");
    assert_eq!(n.content.actions[0].capability, "mail.send");

    let list: Vec<Notification> = serde_json::from_value(k.invoke(notify::LIST, json!({}), "ui").await.unwrap()).unwrap();
    assert_eq!(list.len(), 1, "refused attempts left nothing behind");
}

#[tokio::test]
async fn an_action_is_only_a_draft_or_a_call_for_the_user_to_review() {
    let k = kernel().await;
    let mut ok = message();
    ok["actions"] = json!([
        { "label": "Send reply", "capability": "mail.send", "arguments": { "draft": "d1" } },
        { "label": "Call back", "capability": "call.dial", "arguments": { "call": "c1" } },
    ]);
    k.invoke(notify::SEND, ok, "agent:wake:r").await.unwrap();
    for bad in [
        json!({ "label": "Later", "capability": "wake.set_level", "arguments": { "level": "quiet" } }),
        json!({ "label": "Send", "capability": "mail.send", "arguments": {} }),
        json!({ "label": "Send", "capability": "mail.send", "arguments": { "draft": "d1", "to": "x@y" } }),
        json!({ "label": "Call", "capability": "call.dial", "arguments": { "draft": "d1" } }),
        json!({ "label": "Forget", "capability": "memory.forget", "arguments": { "id": "m1" } }),
    ] {
        let mut m = message();
        m["actions"] = json!([bad.clone()]);
        let err = k.invoke(notify::SEND, m, "agent:wake:r").await.unwrap_err();
        assert!(matches!(err, Error::InvalidArgs { .. }), "{bad}: {err}");
    }
    let list: Vec<Notification> = serde_json::from_value(k.invoke(notify::LIST, json!({}), "ui").await.unwrap()).unwrap();
    assert_eq!(list.len(), 1);
}

#[tokio::test]
async fn an_overlong_or_empty_notification_goes_back_to_the_model() {
    let k = kernel().await;
    let mut long = message();
    long["body"] = json!("x".repeat(41));
    let err = k.invoke(notify::SEND, long, "agent:batch:r").await.unwrap_err().to_string();
    assert!(err.contains("at most 40"), "{err}");
    let mut empty = message();
    empty["title"] = json!(" ");
    assert!(k.invoke(notify::SEND, empty, "agent:batch:r").await.is_err());
}

#[tokio::test]
async fn feedback_is_kept_and_announced_with_the_run_that_wrote_the_notification() {
    let k = kernel().await;
    let id = k.invoke(notify::SEND, message(), "agent:wake:RUN7").await.unwrap()["id"].as_str().unwrap().to_string();
    let mut given = k.subscribe(notify::TOPIC_FEEDBACK);
    k.invoke(notify::FEEDBACK, json!({ "id": id, "signal": "down", "note": "not important" }), "ui").await.unwrap();
    let ev = given.recv().await.unwrap();
    assert_eq!((ev.corr.as_deref(), ev.payload["signal"].as_str()), (Some("RUN7"), Some("down")));
    let list: Vec<Notification> = serde_json::from_value(k.invoke(notify::LIST, json!({}), "ui").await.unwrap()).unwrap();
    assert_eq!(list[0].signal, Some(notify::Signal::Down));
    assert!(k.invoke(notify::FEEDBACK, json!({ "id": "nope", "signal": "up" }), "ui").await.is_err());
}
