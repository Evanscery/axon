//! Between this project's messages and the OpenAI-shaped JSON llama.cpp's chat layer
//! reads and writes. Plain data, no model: tested without the engine.

use axon_contracts::models::{Message, ToolCall, ToolSpec};
use serde_json::{json, Value};

/// The conversation as an OpenAI `messages` array.
pub fn messages(list: &[Message]) -> String {
    let all: Vec<Value> = list
        .iter()
        .map(|m| {
            let mut one = json!({ "role": m.role, "content": m.content });
            if !m.tool_calls.is_empty() {
                one["tool_calls"] = m
                    .tool_calls
                    .iter()
                    .map(|c| {
                        json!({ "id": c.id, "type": "function",
                                "function": { "name": c.name, "arguments": c.arguments.to_string() } })
                    })
                    .collect();
            }
            if let Some(id) = &m.tool_call_id {
                one["tool_call_id"] = json!(id);
            }
            one
        })
        .collect();
    Value::Array(all).to_string()
}

/// The tools on offer as an OpenAI `tools` array.
pub fn tools(list: &[ToolSpec]) -> String {
    let all: Vec<Value> = list
        .iter()
        .map(|t| {
            json!({ "type": "function",
                    "function": { "name": t.name, "description": t.description, "parameters": t.input_schema } })
        })
        .collect();
    Value::Array(all).to_string()
}

/// What the model wrote, from the message llama.cpp's parser made of it: the text for
/// the user and the tools it wants called. `whole` is false for an answer that was cut
/// off, where a call whose arguments did not arrive complete is left out.
pub fn read(parsed: &str, whole: bool) -> Result<(String, Vec<ToolCall>), String> {
    let message: Value = serde_json::from_str(parsed).map_err(|e| format!("unreadable answer: {e}"))?;
    let content = message["content"].as_str().unwrap_or_default().to_string();
    let mut calls = Vec::new();
    for (n, call) in message["tool_calls"].as_array().into_iter().flatten().enumerate() {
        let function = &call["function"];
        let Some(name) = function["name"].as_str().filter(|n| !n.is_empty()) else {
            continue;
        };
        let arguments = match &function["arguments"] {
            Value::String(text) => match serde_json::from_str::<Value>(text) {
                Ok(value) => value,
                Err(_) if text.trim().is_empty() => json!({}),
                Err(_) if !whole => continue,
                Err(_) => Value::String(text.clone()),
            },
            Value::Null => json!({}),
            other => other.clone(),
        };
        let id = match call["id"].as_str() {
            Some(id) if !id.is_empty() => id.to_string(),
            _ => format!("call_{}_{n}", axon_kernel::envelope::new_id()),
        };
        calls.push(ToolCall { id, name: name.to_string(), arguments });
    }
    Ok((content, calls))
}

/// Shares that sum to one, from the model's raw scores for the options.
pub fn shares(scores: &[f32]) -> Vec<f64> {
    let top = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let weights: Vec<f64> = scores.iter().map(|s| f64::from(s - top).exp()).collect();
    let sum: f64 = weights.iter().sum();
    weights.iter().map(|w| w / sum).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conversation_with_tools_reads_as_openai_json() {
        let mut asked = Message::assistant("");
        asked.tool_calls = vec![ToolCall { id: "c1".into(), name: "mail.search".into(), arguments: json!({ "q": "invoice" }) }];
        let list = [Message::system("Be brief."), Message::user("Any invoices?"), asked, Message::tool("c1", "[]")];
        let got: Value = serde_json::from_str(&messages(&list)).unwrap();
        assert_eq!(got[0], json!({ "role": "system", "content": "Be brief." }));
        assert_eq!(got[2]["tool_calls"][0]["function"], json!({ "name": "mail.search", "arguments": "{\"q\":\"invoice\"}" }));
        assert_eq!(got[3], json!({ "role": "tool", "content": "[]", "tool_call_id": "c1" }));

        let spec = ToolSpec { name: "mail.search".into(), description: "Search mail".into(), input_schema: json!({ "type": "object" }) };
        let got: Value = serde_json::from_str(&tools(&[spec])).unwrap();
        assert_eq!(got[0], json!({ "type": "function", "function": { "name": "mail.search", "description": "Search mail", "parameters": { "type": "object" } } }));
    }

    #[test]
    fn an_answer_is_read_into_text_and_calls() {
        let (text, calls) = read(r#"{"role":"assistant","content":"Here you go."}"#, true).unwrap();
        assert_eq!((text.as_str(), calls.len()), ("Here you go.", 0));

        let parsed = r#"{"role":"assistant","content":null,"reasoning_content":"hm","tool_calls":[
            {"type":"function","id":"abc","function":{"name":"mail.search","arguments":"{\"q\":\"invoice\"}"}},
            {"type":"function","function":{"name":"tasks.list","arguments":""}},
            {"type":"function","function":{"name":"mail.send","arguments":"{\"to\":\"a@"}}]}"#;
        let (text, calls) = read(parsed, false).unwrap();
        assert_eq!(text, "");
        assert_eq!(calls.len(), 2, "the call that was cut off is left out");
        assert_eq!((calls[0].id.as_str(), calls[0].name.as_str(), &calls[0].arguments), ("abc", "mail.search", &json!({ "q": "invoice" })));
        assert!(calls[1].id.starts_with("call_") && calls[1].arguments == json!({}));
        // A whole answer keeps a call with odd arguments, as text, for the caller to judge.
        assert_eq!(read(parsed, true).unwrap().1[2].arguments, json!("{\"to\":\"a@"));
        assert!(read("not json", true).is_err());
    }

    #[test]
    fn scores_become_shares() {
        let got = shares(&[2.0, 2.0, -50.0]);
        assert!((got[0] - 0.5).abs() < 1e-6 && (got[1] - 0.5).abs() < 1e-6 && got[2] < 1e-9);
        assert!((shares(&[900.0, 899.0]).iter().sum::<f64>() - 1.0).abs() < 1e-9);
    }
}
