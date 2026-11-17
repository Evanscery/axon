//! The judge against a local stand-in for the System One API and a scripted model.

use axon_contracts::judge::{self, JudgeRequest, JudgeResponse, Question};
use axon_judge::Judge;
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{json, Kernel, Layer, Value};
use axon_testkit::{FakeModel, Reply};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Serves canned HTTP replies in order on a local port; records each request's head and body.
async fn serve(replies: Vec<(u16, Value)>) -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        for (status, body) in replies {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let (head, body_start) = loop {
                let mut chunk = [0u8; 4096];
                let n = sock.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break (String::from_utf8_lossy(&buf[..at]).to_lowercase(), at + 4);
                }
            };
            let len: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .map(|v| v.trim().parse().unwrap())
                .unwrap_or(0);
            while buf.len() < body_start + len {
                let mut chunk = [0u8; 4096];
                let n = sock.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
            }
            log.lock().unwrap().push((head, serde_json::from_slice(&buf[body_start..body_start + len]).unwrap_or(Value::Null)));
            let text = body.to_string();
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                text.len()
            );
            sock.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    (url, seen)
}

async fn kernel(model: FakeModel, privacy: &str, judge_config: &str) -> Kernel {
    let k = Kernel::builder().plugin(move || model.clone()).plugin(Judge::default).build().unwrap();
    k.secrets().set("judge/api_key", "sk-jev").unwrap();
    let text = format!(
        "[[entry]]\nid = \"kernel\"\nname = \"kernel\"\n[entry.config]\nprivacy = \"{privacy}\"\n\n\
         [[entry]]\nid = \"models\"\nname = \"models\"\n\n[[entry]]\nid = \"judge\"\nname = \"judge\"\n[entry.config]\n{judge_config}\n"
    );
    k.start(&[Layer::from_toml(LAYER_DEFAULT, &text).unwrap()]).await.unwrap();
    k
}

fn request() -> JudgeRequest {
    JudgeRequest {
        state: "From: hr@corp.test\nSubject: Your offer".into(),
        questions: BTreeMap::from([
            ("wake".to_string(), Question::new("Should the assistant read this?", &["now", "later", "ignore"])),
            ("watch:w1".to_string(), Question::new("an offer letter", &["match", "no_match"])),
        ]),
    }
}

async fn decide(k: &Kernel) -> axon_kernel::Result<JudgeResponse> {
    let out = k.invoke(judge::DECIDE, serde_json::to_value(request()).unwrap(), "wake").await?;
    Ok(serde_json::from_value(out).unwrap())
}

fn no_model() -> FakeModel {
    FakeModel::new(|_, _| panic!("the model must not be asked"))
}

#[tokio::test]
async fn jev_is_asked_over_system_one_and_its_probabilities_come_back() {
    let answers = json!({
        "answers": {
            "wake": { "choice": "now", "probabilities": { "now": 0.82, "later": 0.13, "ignore": 0.05 }, "confidence": 0.82 },
            "watch:w1": { "choice": "match", "probabilities": { "match": 0.9, "no_match": 0.1 }, "confidence": 0.9 }
        },
        "usage": { "input_tokens": 120, "output_tokens": 4 }
    });
    let (url, seen) = serve(vec![(529, json!({})), (200, answers)]).await;
    let k = kernel(no_model(), "cloud", &format!("base_url = \"{url}\"\nmodel = \"jev-test\"")).await;
    let res = decide(&k).await.unwrap();

    assert_eq!(res.backend, "jev");
    assert_eq!(res.answers["wake"].choice, "now");
    assert!((res.answers["wake"].confidence() - 0.82).abs() < 1e-9);
    assert!((res.answers["watch:w1"].p("match") - 0.9).abs() < 1e-9);
    assert_eq!((res.usage.input, res.usage.output), (120, 4));

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "busy once, then answered");
    let (head, body) = &seen[1];
    assert!(head.starts_with("post /v1/systemone "));
    assert!(head.contains("authorization: bearer sk-jev"));
    assert_eq!(body["model"], "jev-test");
    assert_eq!(body["state"], "From: hr@corp.test\nSubject: Your offer");
    assert_eq!(body["questions"]["wake"], json!({ "type": "choice", "instructions": "Should the assistant read this?", "criteria": ["now", "later", "ignore"] }));
}

#[tokio::test]
async fn a_bad_answer_is_an_error_not_a_guess() {
    let off_menu = json!({ "answers": {
        "wake": { "choice": "maybe", "probabilities": { "maybe": 1.0 } },
        "watch:w1": { "choice": "match", "probabilities": { "match": 1.0 } } } });
    let (url, _) = serve(vec![(200, off_menu), (401, json!({}))]).await;
    let k = kernel(no_model(), "cloud", &format!("base_url = \"{url}\"")).await;
    assert!(decide(&k).await.unwrap_err().to_string().contains("not an option"));
    assert!(decide(&k).await.unwrap_err().to_string().contains("HTTP 401"));
}

#[tokio::test]
async fn any_model_can_stand_in_and_says_so() {
    let model = FakeModel::new(|req, _| {
        assert_eq!((req.role.as_str(), req.purpose.as_str()), ("judge", "judge"));
        assert!(req.messages[1].content.contains("Your offer"));
        Ok(Reply::text(
            "```json\n{\"wake\": {\"choice\": \"later\", \"probabilities\": {\"now\": 2, \"later\": 6, \"ignore\": 2}},\n \"watch:w1\": {\"choice\": \"no_match\", \"probabilities\": {\"no_match\": 0.7}}}\n```",
        ))
    });
    let k = kernel(model, "on-device", "backend = \"model\"").await;
    let res = decide(&k).await.unwrap();
    assert_eq!(res.backend, "model");
    // Whatever scale the model used, the result is a distribution over the options.
    assert!((res.answers["wake"].p("later") - 0.6).abs() < 1e-9);
    assert_eq!(res.answers["watch:w1"].p("match"), 0.0);
    assert!((res.answers["watch:w1"].confidence() - 1.0).abs() < 1e-9);
}

#[tokio::test]
async fn a_hosted_judge_is_refused_outside_cloud_mode() {
    let k = kernel(no_model(), "on-device", "").await;
    let report = k.reports().into_iter().find(|r| r.id == "judge").unwrap();
    assert_eq!(serde_json::to_value(&report.status).unwrap()["why"], "privacy");
    // The same protocol to the user's own server is fine in self-hosted mode.
    let k = kernel(no_model(), "self-hosted", "location = \"self-hosted\"\nbase_url = \"http://10.0.0.2:9000\"").await;
    let report = k.reports().into_iter().find(|r| r.id == "judge").unwrap();
    assert_eq!(serde_json::to_value(&report.status).unwrap()["state"], "started");
}

#[tokio::test]
async fn a_model_inside_the_app_judges_by_letters_even_when_nothing_may_leave() {
    // Stands where `models-local` is: likes B for the first question, A for the second.
    let local = axon_testkit::Stub::new("models-local").on(axon_contracts::local::CHOOSE, |args, _| {
        let asked = args["messages"][1]["content"].as_str().unwrap();
        let b = if asked.contains("urgent") { 0.7 } else { 0.1 };
        Ok(json!({ "probabilities": { "A": 1.0 - b, "B": b }, "usage": { "input": 50, "output": 0, "cached": 40 } }))
    });
    let l = local.clone();
    let k = Kernel::builder().plugin(move || l.clone()).plugin(Judge::default).build().unwrap();
    let text = "[[entry]]\nid = \"kernel\"\nname = \"kernel\"\n[entry.config]\nprivacy = \"on-device\"\n\n\
                [[entry]]\nid = \"local\"\nname = \"models-local\"\n\n\
                [[entry]]\nid = \"judge\"\nname = \"judge\"\n[entry.config]\nbackend = \"local\"\nmodel = \"qwen3.5-0.8b\"\n";
    k.start(&[Layer::from_toml(LAYER_DEFAULT, text).unwrap()]).await.unwrap();

    let mut questions = BTreeMap::new();
    questions.insert("urgency".to_string(), Question::new("Is this urgent?", &["calm", "urgent"]));
    questions.insert("reply".to_string(), Question::new("Does it need a reply?", &["yes", "no"]));
    let req = JudgeRequest { state: "From: landlord\nThe water will be off tomorrow 9-12.".into(), questions };
    let out: JudgeResponse =
        serde_json::from_value(k.invoke(judge::DECIDE, serde_json::to_value(&req).unwrap(), "wake").await.unwrap()).unwrap();
    assert_eq!(out.backend, "local");
    let urgency = &out.answers["urgency"];
    assert_eq!(urgency.choice, "urgent");
    assert!((urgency.p("urgent") - 0.7).abs() < 1e-9 && (urgency.p("calm") - 0.3).abs() < 1e-9);
    assert_eq!(out.answers["reply"].choice, "yes");
    assert_eq!((out.usage.input, out.usage.cached), (100, 80));

    // One question per request, the state before the question, the options as letters.
    let calls = local.calls(axon_contracts::local::CHOOSE);
    assert_eq!(calls.len(), 2);
    let asked = calls[1]["messages"][1]["content"].as_str().unwrap();
    assert!(asked.starts_with("State:\nFrom: landlord"), "{asked}");
    assert!(asked.contains("A. calm\nB. urgent\n"), "{asked}");
    assert_eq!((calls[1]["model"].as_str(), calls[1]["options"].clone()), (Some("qwen3.5-0.8b"), json!(["A", "B"])));
}
