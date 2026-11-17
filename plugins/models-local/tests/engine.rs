//! The real engine with real model files, when the environment names them. Without
//! them (and without the `llama` feature) nothing here runs.
//!
//! `AXON_LOCAL_GGUF`: any GGUF file, however small. Checks that the engine loads it,
//! writes, stops at its limit and remembers what it has read.
//! `AXON_LOCAL_CHAT_GGUF`: a chat model. Checks an answer, a tool call and a choice.
#![cfg(feature = "llama")]

use axon_contracts::local::{Chat, Choose};
use axon_contracts::models::{Message, Stop, ToolSpec};
use axon_models_local::engine::{built_in, Load, Loaded};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn load(variable: &str, window: u32) -> Option<Arc<dyn Loaded>> {
    let Some(file) = std::env::var_os(variable).map(PathBuf::from) else {
        eprintln!("SKIP: {variable} is not set");
        return None;
    };
    let engine = built_in().expect("this build has the engine");
    eprintln!("llama.cpp: {}", llama_cpp_4::print_system_info().trim());
    Some(engine.load(&file, &Load { window, threads: 2 }).expect("the model loads"))
}

#[test]
fn any_model_file_loads_writes_and_stops_at_its_limit() {
    let Some(model) = load("AXON_LOCAL_GGUF", 2048) else { return };
    let engine = built_in().unwrap();
    let missing = engine.load(&PathBuf::from("/nowhere/none.gguf"), &Load { window: 512, threads: 1 });
    assert!(missing.is_err(), "a missing file is an error, not a crash");

    let ask = |text: &str| Chat { messages: vec![Message::user(text)], temperature: Some(0.0), stream: true, ..Default::default() };
    let never = AtomicBool::new(false);
    let mut said = String::new();
    let first = model.chat(&ask("Hi"), 12, &mut |t| said.push_str(t), &never).expect("it answers");
    eprintln!("wrote {:?} ({:?}, {:?})", first.message.content, first.stop, first.usage);
    assert!(first.usage.input > 0 && first.usage.output <= 12);
    assert!(first.usage.output > 0 || first.stop == Stop::End);
    assert_eq!(said, first.message.content, "what was streamed is what was answered");
    assert_eq!(first.usage.cached, 0);

    // The same words again: only the last token is read anew.
    let again = model.chat(&ask("Hi"), 4, &mut |_| {}, &never).unwrap();
    assert_eq!(again.usage.cached, again.usage.input - 1);
    assert!(again.usage.output <= 4);

    // Nobody waits: it stops instead of writing on.
    let gone = AtomicBool::new(true);
    assert!(model.chat(&ask("Hi"), 12, &mut |_| {}, &gone).is_err());

    let choose = Choose { model: String::new(), messages: vec![Message::user("A or B?")], options: vec!["A".into(), "B".into()] };
    let chosen = model.choose(&choose).expect("it chooses");
    eprintln!("chose {:?}", chosen.probabilities);
    assert_eq!(chosen.probabilities.len(), 2);
    assert!((chosen.probabilities.values().sum::<f64>() - 1.0).abs() < 1e-6);
    let same = Choose { options: vec!["A".into(), "A".into()], ..choose };
    assert!(model.choose(&same).is_err());

    // More than fits is refused in words.
    let long = ask(&"word ".repeat(5000));
    let refused = model.chat(&long, 4, &mut |_| {}, &never).unwrap_err();
    assert!(refused.contains("more than the"), "{refused}");
    // And the model is still there afterwards.
    assert!(model.chat(&ask("Hi"), 2, &mut |_| {}, &never).is_ok());
}

#[test]
fn a_chat_model_answers_calls_a_tool_and_chooses() {
    let Some(model) = load("AXON_LOCAL_CHAT_GGUF", 4096) else { return };
    let never = AtomicBool::new(false);

    let plain = Chat {
        messages: vec![Message::system("You answer in one short sentence."), Message::user("What is the capital of Japan?")],
        temperature: Some(0.0),
        stream: true,
        ..Default::default()
    };
    let mut said = String::new();
    let reply = model.chat(&plain, 64, &mut |t| said.push_str(t), &never).unwrap();
    eprintln!("answer: {:?} ({:?}, {:?})", reply.message.content, reply.stop, reply.usage);
    assert!(reply.message.content.contains("Tokyo"), "{:?}", reply.message.content);
    assert!(!reply.message.content.contains("<think>") && !reply.message.content.contains("<|"));
    assert_eq!(said, reply.message.content);
    assert_eq!(reply.stop, Stop::End);

    let weather = ToolSpec {
        name: "get_weather".into(),
        description: "The weather in a city right now.".into(),
        input_schema: json!({ "type": "object", "properties": { "city": { "type": "string" } }, "required": ["city"] }),
    };
    let mut with_tool = Chat {
        messages: vec![Message::user("What is the weather in Osaka right now? Use the tool.")],
        tools: vec![weather],
        temperature: Some(0.0),
        stream: true,
        ..Default::default()
    };
    let mut said = String::new();
    let reply = model.chat(&with_tool, 128, &mut |t| said.push_str(t), &never).unwrap();
    eprintln!("tool call: {:?} ({:?}), said {said:?}", reply.message.tool_calls, reply.stop);
    assert_eq!(reply.stop, Stop::ToolCalls);
    let call = &reply.message.tool_calls[0];
    assert_eq!(call.name, "get_weather");
    assert!(call.arguments["city"].as_str().unwrap_or_default().contains("Osaka"), "{:?}", call.arguments);
    assert!(!said.contains("get_weather"), "the call's markup is not shown as text: {said:?}");

    // The tool's answer goes back in, and the model tells the user.
    with_tool.messages.push(reply.message.clone());
    with_tool.messages.push(Message::tool(call.id.clone(), r#"{"sky":"rain","celsius":14}"#));
    let told = model.chat(&with_tool, 96, &mut |_| {}, &never).unwrap();
    eprintln!("after the tool: {:?} ({:?})", told.message.content, told.usage);
    assert!(told.message.content.contains("14") || told.message.content.to_lowercase().contains("rain"), "{:?}", told.message.content);
    assert!(told.usage.cached > 0, "the conversation so far was not read again");

    let choose = Choose {
        model: String::new(),
        messages: vec![Message::user(
            "An email says: \"Your server is down and customers cannot pay.\" Does the reader need to know right now? Answer with one letter: A for yes, B for no.",
        )],
        options: vec!["A".into(), "B".into()],
    };
    let chosen = model.choose(&choose).unwrap();
    eprintln!("choice: {:?}", chosen.probabilities);
    assert!(chosen.probabilities["A"] > chosen.probabilities["B"], "{:?}", chosen.probabilities);
}
