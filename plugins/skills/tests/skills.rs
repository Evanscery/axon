use axon_contracts::skills::{self, Change, Skill, Summary, Written};
use axon_kernel::config::LAYER_DEFAULT;
use axon_kernel::{json, Kernel, Layer, Value};
use axon_skills::Skills;

const RUN: &str = "agent:chat:r1";

async fn kernel(locale: &str, config: &str) -> Kernel {
    let k = Kernel::builder().plugin(Skills::default).build().unwrap();
    let layer = Layer::from_toml(
        LAYER_DEFAULT,
        &format!(
            "[[entry]]\nid = \"kernel\"\nname = \"kernel\"\n[entry.config]\nlocale = \"{locale}\"\n\
             [[entry]]\nid = \"skills\"\nname = \"skills\"\n[entry.config]\n{config}\n"
        ),
    )
    .unwrap();
    k.start(&[layer]).await.unwrap();
    k
}

async fn call(k: &Kernel, capability: &str, args: Value, caller: &str) -> Result<Value, String> {
    k.invoke(capability, args, caller).await.map_err(|e| e.to_string())
}

async fn write(k: &Kernel, args: Value) -> Result<Written, String> {
    call(k, skills::WRITE, args, RUN).await.map(|v| serde_json::from_value(v).unwrap())
}

async fn index(k: &Kernel) -> String {
    call(k, skills::INDEX, json!({}), "context").await.unwrap()["text"].as_str().unwrap().to_string()
}

async fn list(k: &Kernel) -> Vec<Summary> {
    serde_json::from_value(call(k, skills::LIST, json!({}), "ui").await.unwrap()).unwrap()
}

async fn read(k: &Kernel, name: &str, caller: &str) -> Result<Skill, String> {
    call(k, skills::READ, json!({ "name": name }), caller).await.map(|v| serde_json::from_value(v).unwrap())
}

fn landlord() -> Value {
    json!({
        "name": "reply-to-landlord",
        "description": "Answering  mail from the landlord:\n tone and format",
        "body": "1. Thank them.\n2. Answer in two lines.\n3. Sign with the full name.\n",
    })
}

#[tokio::test]
async fn the_prompt_lists_skills_and_a_run_reads_the_body_on_demand() {
    let k = kernel("en", "").await;
    assert_eq!(index(&k).await, "", "no skills: nothing in the prompt");
    let mut changed = k.subscribe(skills::TOPIC_CHANGED);

    let w = write(&k, landlord()).await.unwrap();
    assert_eq!(w.change, Change::Created);
    let ev = changed.recv().await.unwrap();
    assert_eq!((ev.payload["name"].as_str(), ev.payload["by"].as_str()), (Some("reply-to-landlord"), Some(RUN)));
    assert_eq!(ev.payload["version"].as_i64(), w.version);

    let text = index(&k).await;
    assert!(text.starts_with("Skills are procedures"), "{text}");
    assert!(text.ends_with("\n- reply-to-landlord: Answering mail from the landlord: tone and format"), "{text}");
    assert!(!text.contains("Thank them"), "the body stays out of the prompt");

    // Reading by a run is counted; looking at it in the app is not.
    let s = read(&k, "reply-to-landlord", RUN).await.unwrap();
    assert_eq!(s.body, "1. Thank them.\n2. Answer in two lines.\n3. Sign with the full name.");
    read(&k, "reply-to-landlord", "ui").await.unwrap();
    let l = list(&k).await;
    assert_eq!((l[0].uses, l[0].by.as_str(), l[0].enabled), (1, RUN, true));
    assert!(l[0].used_ts > 0);

    // Saving the same thing again changes nothing.
    assert_eq!(write(&k, landlord()).await.unwrap(), Written { name: "reply-to-landlord".into(), change: Change::Unchanged, version: None });
}

#[tokio::test]
async fn a_patch_replaces_exactly_one_fragment() {
    let k = kernel("en", "").await;
    write(&k, landlord()).await.unwrap();
    let patch = |old: &'static str, new: &'static str| {
        let k = &k;
        async move { write(k, json!({ "name": "reply-to-landlord", "action": "patch", "old": old, "new": new })).await }
    };
    assert_eq!(patch("two lines", "three lines").await.unwrap().change, Change::Updated);
    assert!(read(&k, "reply-to-landlord", "ui").await.unwrap().body.contains("Answer in three lines."));

    let err = patch("four lines", "x").await.unwrap_err();
    assert!(err.contains("does not contain \"four lines\""), "{err}");
    let err = patch(". ", "x").await.unwrap_err();
    assert!(err.contains("more than once"), "{err}");
    let err = write(&k, json!({ "name": "reply-to-landlord", "action": "patch" })).await.unwrap_err();
    assert!(err.contains("does not contain"), "{err}");
    let err = write(&k, json!({ "name": "nothing-here", "action": "patch", "old": "a", "new": "b" })).await.unwrap_err();
    assert!(err.contains("no skill named \"nothing-here\""), "{err}");

    // The description alone can change; a save without one keeps it.
    write(&k, json!({ "name": "reply-to-landlord", "action": "patch", "description": "Landlord mail" })).await.unwrap();
    write(&k, json!({ "name": "reply-to-landlord", "body": "Be brief." })).await.unwrap();
    assert_eq!(index(&k).await.lines().last().unwrap(), "- reply-to-landlord: Landlord mail");
    assert_eq!(read(&k, "reply-to-landlord", "ui").await.unwrap().body, "Be brief.");
}

#[tokio::test]
async fn what_does_not_make_a_skill_is_refused() {
    let k = kernel("en", "body_chars = 50").await;
    let err = write(&k, json!({ "name": "Reply To", "description": "d", "body": "b" })).await.unwrap_err();
    assert!(err.contains("\"Reply To\" cannot be a skill name"), "{err}");
    let err = write(&k, json!({ "name": "a", "body": "b" })).await.unwrap_err();
    assert!(err.contains("needs a description"), "{err}");
    let err = write(&k, json!({ "name": "a", "description": "d" })).await.unwrap_err();
    assert!(err.contains("needs a body"), "{err}");
    let err = write(&k, json!({ "name": "a", "description": "d", "body": "x".repeat(51) })).await.unwrap_err();
    assert!(err.contains("at most 50 characters and this one has 51"), "{err}");
    let err = write(&k, json!({ "name": "a", "description": "d".repeat(1025), "body": "b" })).await.unwrap_err();
    assert!(err.contains("at most 1024"), "{err}");
    let err = write(&k, json!({ "name": "a", "action": "remove" })).await.unwrap_err();
    assert!(err.contains("no skill named \"a\""), "{err}");
    assert!(list(&k).await.is_empty());
}

#[tokio::test]
async fn a_full_list_makes_the_model_tidy_up_and_switching_off_frees_room() {
    // Room for 40 characters; a description counts up to 10 of its characters.
    let k = kernel("en", "index_chars = 40\ndescription_chars = 10").await;
    let save = |name: &'static str| {
        let k = &k;
        async move { write(k, json!({ "name": name, "description": "A description of twenty-seven", "body": "b" })).await }
    };
    save("first-skill").await.unwrap(); // 11 + 10
    let err = save("second-skill").await.unwrap_err(); // 12 + 10 more
    assert!(err.contains("holds 40 characters") && err.contains("21 are used"), "{err}");
    assert!(index(&k).await.ends_with("- first-skill: A descript…"), "{}", index(&k).await);

    // Changing a skill that is already in the list is not blocked by its own weight.
    assert_eq!(save("first-skill").await.unwrap().change, Change::Unchanged);
    write(&k, json!({ "name": "first-skill", "body": "changed" })).await.unwrap();

    // Off: stored, out of the prompt, not readable by a run, and its room is free.
    let off: Summary = serde_json::from_value(
        call(&k, skills::ENABLE, json!({ "name": "first-skill", "enabled": false }), "ui").await.unwrap(),
    )
    .unwrap();
    assert!(!off.enabled);
    assert_eq!(index(&k).await, "");
    assert!(read(&k, "first-skill", RUN).await.unwrap_err().contains("no skill named"));
    assert!(read(&k, "first-skill", "ui").await.is_ok());
    save("second-skill").await.unwrap();
    let err = call(&k, skills::ENABLE, json!({ "name": "first-skill", "enabled": true }), "ui").await.unwrap_err();
    assert!(err.contains("no room"), "{err}");
}

#[tokio::test]
async fn every_change_can_be_undone() {
    let k = kernel("en", "versions = 2").await;
    let created = write(&k, landlord()).await.unwrap();
    let patched = write(&k, json!({ "name": "reply-to-landlord", "action": "patch", "old": "two", "new": "ten" })).await.unwrap();
    let revert = |version: Option<i64>| {
        let k = &k;
        async move {
            call(k, skills::REVERT, json!({ "version": version.unwrap() }), "ui")
                .await
                .map(|v| serde_json::from_value::<Written>(v).unwrap())
        }
    };

    // Undo the patch: the body is what it was, and the undo is itself a change.
    let undone = revert(patched.version).await.unwrap();
    assert_eq!(undone.change, Change::Updated);
    assert!(read(&k, "reply-to-landlord", "ui").await.unwrap().body.contains("two lines"));
    assert_eq!(list(&k).await[0].by, "ui");
    // Redo it by undoing the undo.
    revert(undone.version).await.unwrap();
    assert!(read(&k, "reply-to-landlord", "ui").await.unwrap().body.contains("ten lines"));

    // Only the last two states are kept: the one from before the skill existed is gone.
    let err = revert(created.version).await.unwrap_err();
    assert!(err.contains("no longer kept"), "{err}");

    // Removing is undone the same way.
    let removed = write(&k, json!({ "name": "reply-to-landlord", "action": "remove" })).await.unwrap();
    assert_eq!(removed.change, Change::Removed);
    assert!(list(&k).await.is_empty());
    assert_eq!(revert(removed.version).await.unwrap().change, Change::Created);
    assert!(read(&k, "reply-to-landlord", RUN).await.unwrap().body.contains("ten lines"));
}

#[tokio::test]
async fn undoing_a_creation_removes_the_skill() {
    let k = kernel("en", "").await;
    let created = write(&k, landlord()).await.unwrap();
    let undo = || {
        let k = &k;
        async move {
            let v = call(k, skills::REVERT, json!({ "version": created.version.unwrap() }), "ui").await.unwrap();
            serde_json::from_value::<Written>(v).unwrap().change
        }
    };
    assert_eq!(undo().await, Change::Removed);
    assert_eq!(undo().await, Change::Unchanged, "it is already gone");
    assert_eq!(index(&k).await, "");
}

#[tokio::test]
async fn skill_files_come_in_and_go_out() {
    let k = kernel("en", "").await;
    let file = "---\nname: Weekly Report\ndescription: |\n  When the user asks for the report.\nlicense: MIT\n---\n\n# Order\n\n1. Numbers.\n";
    let w: Written = serde_json::from_value(call(&k, skills::IMPORT, json!({ "text": file }), "ui").await.unwrap()).unwrap();
    assert_eq!((w.name.as_str(), w.change), ("weekly-report", Change::Created));
    assert_eq!(index(&k).await.lines().last().unwrap(), "- weekly-report: When the user asks for the report.");

    let out = call(&k, skills::EXPORT, json!({ "name": "weekly-report" }), "ui").await.unwrap();
    let out = out["text"].as_str().unwrap();
    assert_eq!(out, "---\nname: weekly-report\ndescription: \"When the user asks for the report.\"\n---\n\n# Order\n\n1. Numbers.\n");
    // Importing what was exported changes nothing.
    let again: Written = serde_json::from_value(call(&k, skills::IMPORT, json!({ "text": out }), "ui").await.unwrap()).unwrap();
    assert_eq!(again.change, Change::Unchanged);

    let err = call(&k, skills::IMPORT, json!({ "text": "# Notes\nnot a skill" }), "ui").await.unwrap_err();
    assert!(err.contains("not a skill file"), "{err}");
}

#[tokio::test]
async fn the_index_and_the_refusals_are_in_the_users_language() {
    let k = kernel("zh-CN", "").await;
    write(&k, json!({ "name": "reply-to-landlord", "description": "给房东回信的格式与语气", "body": "先致谢，再用两行答复。" })).await.unwrap();
    let text = index(&k).await;
    assert!(text.starts_with("技能是你为反复出现的事情留下的做法"), "{text}");
    assert!(text.ends_with("- reply-to-landlord: 给房东回信的格式与语气"), "{text}");
    let err = write(&k, json!({ "name": "回信", "description": "d", "body": "b" })).await.unwrap_err();
    assert!(err.contains("“回信”不能用作技能名"), "{err}");

    let k = kernel("ja", "").await;
    let err = read(&k, "none", RUN).await.unwrap_err();
    assert!(err.contains("「none」というスキルはありません"), "{err}");
}
