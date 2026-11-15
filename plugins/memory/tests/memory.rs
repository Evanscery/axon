use axon_contracts::memory::{self, State};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{json, Kernel, Layer, Value};
use axon_memory::Memory;

async fn kernel(locale: &str) -> Kernel {
    let k = Kernel::builder().plugin(Memory::default).build().unwrap();
    let layer = Layer::from_toml(
        LAYER_DEFAULT,
        &format!(
            "[[entry]]\nid = \"kernel\"\nname = \"kernel\"\n[entry.config]\nlocale = \"{locale}\"\n\
             [[entry]]\nid = \"memory\"\nname = \"memory\"\n[entry.config]\nprofile_chars = 60\nentry_chars = 40\n"
        ),
    )
    .unwrap();
    k.start(&[layer]).await.unwrap();
    k
}

async fn remember(k: &Kernel, args: Value) -> Result<State, String> {
    k.invoke(memory::REMEMBER, args, "agent:chat:r1")
        .await
        .map(|v| serde_json::from_value(v).unwrap())
        .map_err(|e| e.to_string())
}

async fn snapshot(k: &Kernel) -> String {
    k.invoke(memory::SNAPSHOT, json!({}), "context").await.unwrap()["text"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn entries_show_up_in_the_prompt_section_and_are_announced() {
    let k = kernel("en").await;
    assert!(snapshot(&k).await.contains("(nothing yet)"));
    let mut changed = k.subscribe(memory::TOPIC_CHANGED);
    let s = remember(&k, json!({ "text": "Lives in  Kitakyushu;\n no car." })).await.unwrap();
    assert_eq!(s.profile[0].text, "Lives in Kitakyushu; no car.");
    assert_eq!(s.profile[0].by, "agent:chat:r1");
    remember(&k, json!({ "target": "notes", "text": "Prefers replies under five lines." })).await.unwrap();
    assert_eq!(changed.recv().await.unwrap().payload["target"], "profile");

    // Adding the same thing again changes nothing.
    let s = remember(&k, json!({ "text": "Lives in Kitakyushu; no car." })).await.unwrap();
    assert_eq!(s.profile.len(), 1);

    let text = snapshot(&k).await;
    let (profile, notes) = text.split_once("Your notes").unwrap();
    assert!(profile.contains("(28/60 characters used)") && profile.contains("- Lives in Kitakyushu; no car."), "{text}");
    assert!(notes.contains("- Prefers replies under five lines."), "{text}");
}

#[tokio::test]
async fn a_full_list_makes_the_model_tidy_up() {
    let k = kernel("en").await;
    remember(&k, json!({ "text": "Lives in Kitakyushu; no car." })).await.unwrap();
    remember(&k, json!({ "text": "Works as a software engineer." })).await.unwrap();
    let err = remember(&k, json!({ "text": "Has a cat." })).await.unwrap_err();
    assert!(err.contains("60 characters") && err.contains("57 are used"), "{err}");
    let err = remember(&k, json!({ "text": "x".repeat(41) })).await.unwrap_err();
    assert!(err.contains("at most 40"), "{err}");

    // Replacing counts the room the old entry frees.
    let s = remember(&k, json!({ "action": "replace", "old": "software", "text": "Engineer; has a cat." })).await.unwrap();
    assert_eq!(s.profile.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), ["Lives in Kitakyushu; no car.", "Engineer; has a cat."]);
    let s = remember(&k, json!({ "action": "remove", "old": "Kitakyushu" })).await.unwrap();
    assert_eq!(s.profile.len(), 1);
}

#[tokio::test]
async fn an_edit_must_name_exactly_one_entry() {
    let k = kernel("en").await;
    remember(&k, json!({ "text": "Sister: Mei." })).await.unwrap();
    remember(&k, json!({ "text": "Sister lives in Osaka." })).await.unwrap();
    let err = remember(&k, json!({ "action": "remove", "old": "Sister" })).await.unwrap_err();
    assert!(err.contains("More than one"), "{err}");
    let err = remember(&k, json!({ "action": "replace", "old": "brother", "text": "x" })).await.unwrap_err();
    assert!(err.contains("No entry contains"), "{err}");
    assert!(remember(&k, json!({ "action": "remove" })).await.is_err());
    remember(&k, json!({ "action": "remove", "old": "Osaka" })).await.unwrap();
}

#[tokio::test]
async fn the_section_and_the_refusals_are_in_the_users_language() {
    let k = kernel("ja").await;
    remember(&k, json!({ "text": "北九州市在住。車はない。" })).await.unwrap();
    let text = snapshot(&k).await;
    assert!(text.contains("ユーザーについて分かっていること（12/60 文字使用）"), "{text}");
    let err = remember(&k, json!({ "action": "remove", "old": "東京" })).await.unwrap_err();
    assert!(err.contains("「東京」を含む項目はありません"), "{err}");

    let k = kernel("zh-CN").await;
    assert!(snapshot(&k).await.contains("你对用户的了解（已用 0/60 个字符）"));
}
