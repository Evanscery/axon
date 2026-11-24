//! What the model is shown, built against a scripted gateway. No model is called.

use axon_context::Context;
use axon_contracts::agent::{RunKind, Verdict};
use axon_contracts::context::{self, BuildRequest, Built, Chunk, Section, SectionArgs, Spilled};
use axon_contracts::item::Hints;
use axon_contracts::models::{Message, Role, ToolCall};
use axon_contracts::{memory, Item};
use axon_kernel::capability::FnCapability;
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{async_trait, json, Ctx, Kernel, Layer, Manifest, Plugin, Result};
use axon_testkit::{FakeModel, Reply};

/// Stands in for the memory plugin's prompt section.
#[derive(Clone)]
struct Profile;

#[async_trait]
impl Plugin for Profile {
    fn manifest(&self) -> Manifest {
        Manifest {
            name: "memory".into(),
            provides: vec![memory::SNAPSHOT.into()],
            ..Default::default()
        }
    }
    async fn start(&self, ctx: Ctx) -> Result<()> {
        ctx.provide(FnCapability::new(memory::SNAPSHOT, "Profile.", |_: SectionArgs, _cx| async {
            Ok(json!(Section { text: "About the user:\n- Rents a flat; the landlord is Mr. Sato.".into() }))
        }))
    }
}

async fn kernel(model: FakeModel, locale: &str, config: &str) -> Kernel {
    let k = Kernel::builder()
        .plugin(move || model.clone())
        .plugin(|| Profile)
        .plugin(Context::default)
        .build()
        .unwrap();
    let text = format!(
        "[[entry]]\nid = \"kernel\"\nname = \"kernel\"\n[entry.config]\nlocale = \"{locale}\"\n\n\
         [[entry]]\nid = \"models\"\nname = \"models\"\n\n[[entry]]\nid = \"memory\"\nname = \"memory\"\n\n\
         [[entry]]\nid = \"context\"\nname = \"context\"\n[entry.config]\n{config}\n"
    );
    let reports = k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    for r in &reports {
        assert_eq!(serde_json::to_value(&r.status).unwrap()["state"], "started", "{r:?}");
    }
    k
}

async fn build(k: &Kernel, req: BuildRequest) -> Built {
    serde_json::from_value(k.invoke(context::BUILD, json!(req), "agent").await.unwrap()).unwrap()
}

fn lease_mail() -> Item {
    Item {
        kind: "mail".into(),
        id: "INBOX:1:42".into(),
        source: "main".into(),
        ts: 1_800_000_000_000,
        from: Some("Sato <sato@home.test>".into()),
        title: "Re: lease renewal".into(),
        text: "The new contract is attached. Please sign by Friday.".into(),
        hints: Hints { known_sender: true, ..Default::default() },
        ..Default::default()
    }
}

fn verdict(question: &str, instructions: &str, choice: &str, confidence: f64) -> Verdict {
    Verdict {
        item: "INBOX:1:42".into(),
        question: question.into(),
        instructions: instructions.into(),
        choice: choice.into(),
        confidence,
    }
}

fn wake_request(confidence: f64) -> BuildRequest {
    BuildRequest {
        role: "wake".into(),
        kind: RunKind::Wake,
        items: vec![lease_mail()],
        verdicts: vec![
            verdict("wake", "standing question", "now", confidence),
            verdict("watch:w1", "a reply from the landlord about the lease", "match", confidence),
        ],
        level: Some("standard".into()),
        reserve: 1000,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_wake_turn_carries_the_item_and_how_sure_the_judge_was() {
    let k = kernel(FakeModel::new(|_, _| Ok(Reply::text(""))), "en", "instructions = \"Call me Kai.\"").await;
    let built = build(&k, wake_request(0.82)).await;

    assert_eq!(built.messages.len(), 2);
    let system = &built.messages[0].content;
    assert!(system.starts_with("You are Axon,"));
    assert!(system.contains("You have been woken for the item below"));
    assert!(system.contains("Instructions from the user:\nCall me Kai."));
    assert!(system.contains("the landlord is Mr. Sato"), "the profile section is in the stable part");

    let turn = &built.messages[1].content;
    assert_eq!(turn, &built.turn);
    for expected in [
        "Attention level: standard",
        "Id: INBOX:1:42 (account main)",
        "From: Sato <sato@home.test>",
        "Subject: Re: lease renewal",
        "The user has written to this sender before.",
        "Please sign by Friday.",
        "Judge: now (confidence 0.82)",
        "Your watch \"a reply from the landlord about the lease\": match (confidence 0.82)",
    ] {
        assert!(turn.contains(expected), "missing {expected:?} in:\n{turn}");
    }
    assert!(!turn.contains("was not sure"));

    // A weak verdict is passed on as such.
    let unsure = build(&k, wake_request(0.55)).await;
    assert!(unsure.turn.contains("confidence 0.55"));
    assert!(unsure.turn.contains("The judge was not sure."));
}

#[tokio::test]
async fn the_system_message_is_identical_between_runs_of_a_kind() {
    let k = kernel(FakeModel::new(|_, _| Ok(Reply::text(""))), "en", "").await;
    let a = build(&k, wake_request(0.9)).await;
    let mut other = wake_request(0.4);
    other.items[0].title = "Something else entirely".into();
    let b = build(&k, other).await;
    assert_eq!(a.messages[0].content, b.messages[0].content, "the cached prefix must not change");
    assert_ne!(a.turn, b.turn);

    let chat = build(&k, BuildRequest { role: "chat".into(), input: "hi".into(), ..Default::default() }).await;
    assert!(chat.messages[0].content.contains("talking to you directly"));
    assert!(chat.turn.ends_with("hi"));
}

#[tokio::test]
async fn prompts_are_native_in_each_language() {
    for (locale, system, verdict) in [
        ("zh-CN", "你是 Axon，只为一个人工作的个人助手", "判断模型：now（把握 0.82）"),
        ("ja", "あなたは Axon。一人のユーザーのためだけに働く", "判定モデル：now（確信度 0.82）"),
    ] {
        let k = kernel(FakeModel::new(|_, _| Ok(Reply::text(""))), locale, "").await;
        let built = build(&k, wake_request(0.82)).await;
        assert!(built.messages[0].content.starts_with(system), "{locale}");
        assert!(built.turn.contains(verdict), "{locale}: {}", built.turn);
    }
}

#[tokio::test]
async fn a_batch_shows_less_of_each_item() {
    let k = kernel(FakeModel::new(|_, _| Ok(Reply::text(""))), "en", "batch_item_chars = 20").await;
    let mut req = wake_request(0.5);
    req.kind = RunKind::Batch;
    req.verdicts.clear();
    let built = build(&k, req).await;
    assert!(built.messages[0].content.contains("Send one digest"));
    assert!(built.turn.contains("The new contract is \n[cut here; the full text can be read with the item's id]"));
}

#[tokio::test]
async fn a_long_conversation_is_folded_into_a_summary_at_a_turn_boundary() {
    let model = FakeModel::new(|req, _| {
        assert_eq!(req.role, "compact");
        assert!(req.messages[1].content.contains("Earlier summary:\nThe user is moving in May."));
        assert!(req.messages[1].content.contains("user: question 0"));
        Ok(Reply::text("The user is moving in May and asked about the lease."))
    })
    .window(2600);
    let k = kernel(model.clone(), "en", "").await;

    // Six exchanges; the third used a tool.
    let mut history = Vec::new();
    for i in 0..6 {
        history.push(Message::user(format!("question {i} {}", "x".repeat(600))));
        if i == 2 {
            let mut call = Message::assistant("");
            call.tool_calls = vec![ToolCall { id: "c".into(), name: "mail_search".into(), arguments: json!({}) }];
            history.push(call);
            history.push(Message::tool("c", "[]"));
        }
        history.push(Message::assistant(format!("answer {i} {}", "y".repeat(600))));
    }
    let built = build(
        &k,
        BuildRequest {
            role: "chat".into(),
            history: history.clone(),
            summary: Some("The user is moving in May.".into()),
            input: "and now?".into(),
            reserve: 500,
            ..Default::default()
        },
    )
    .await;

    let c = built.compacted.expect("the history did not fit");
    assert_eq!(c.summary, "The user is moving in May and asked about the lease.");
    assert!(c.dropped > 0 && c.dropped < history.len());
    assert_eq!(history[c.dropped].role, Role::User, "the kept part starts at a user turn");
    assert!(built.messages[0].content.contains("Summary of the earlier conversation:\nThe user is moving in May and asked"));
    assert_eq!(built.messages.len(), 1 + (history.len() - c.dropped) + 1);
    assert_eq!(built.messages[1], history[c.dropped]);
    assert_eq!(model.calls().len(), 1);

    // A short conversation is left alone.
    let short = build(&k, BuildRequest { role: "chat".into(), history: history[..2].to_vec(), input: "x".into(), ..Default::default() }).await;
    assert!(short.compacted.is_none());
    assert_eq!(model.calls().len(), 1);
}

#[tokio::test]
async fn a_cut_text_can_be_read_on_through_its_handle() {
    let k = kernel(FakeModel::new(|_, _| Ok(Reply::text(""))), "en", "").await;
    let text: String = (0..9000).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    let spilled: Spilled =
        serde_json::from_value(k.invoke(context::SPILL, json!({ "text": text, "keep": 100 }), "agent").await.unwrap()).unwrap();
    let handle = spilled.handle.unwrap();
    assert!(spilled.text.starts_with(&text[..100]));
    assert!(spilled.text.contains(&format!("9000 characters in all. Read on with context_read, handle {handle}, offset 100.")));

    let mut offset = Some(100);
    let mut rest = String::new();
    while let Some(o) = offset {
        let chunk: Chunk = serde_json::from_value(
            k.invoke(context::READ, json!({ "handle": handle, "offset": o }), "agent:chat:r").await.unwrap(),
        )
        .unwrap();
        rest.push_str(&chunk.text);
        offset = chunk.next;
    }
    assert_eq!(rest, text[100..]);

    let short: Spilled =
        serde_json::from_value(k.invoke(context::SPILL, json!({ "text": "short", "keep": 100 }), "agent").await.unwrap()).unwrap();
    assert_eq!((short.text.as_str(), short.handle), ("short", None));
    assert!(k.invoke(context::READ, json!({ "handle": "nope" }), "agent:chat:r").await.is_err());
}
