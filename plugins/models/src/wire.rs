//! Between Axon's chat contract and rig's request and response types. rig does the
//! provider protocols; nothing here knows about any of them.

use axon_contracts::models::{ChatRequest, Message, Role, Stop, ToolCall};
use axon_contracts::Usage;
use axon_kernel::{Error, Result};
use rig_core::completion::message::{CallId, StopReason, ToolName, ToolResultContent, UserContent};
use rig_core::completion::{
    AssistantContent, AssistantMessage, CompletionRequest, CompletionResponse,
    Message as RigMessage, ToolDefinition,
};
use std::collections::HashMap;

fn tool_name(name: &str) -> Result<ToolName> {
    ToolName::new(name).map_err(|e| Error::plugin(format!("tool name {name:?}: {e}")))
}

pub fn request(req: &ChatRequest, max_tokens: Option<u32>, temperature: Option<f32>) -> Result<CompletionRequest> {
    let mut system = Vec::new();
    let mut history: Vec<RigMessage> = Vec::new();
    // Which tool each call id belongs to: a result has to name its tool.
    let mut called: HashMap<&str, &str> = HashMap::new();
    let mut results: Vec<UserContent> = Vec::new();

    for m in &req.messages {
        if m.role != Role::Tool && !results.is_empty() {
            // Results of one round of calls travel together in one turn.
            history.push(RigMessage::User { content: std::mem::take(&mut results) });
        }
        match m.role {
            Role::System => system.push(m.content.as_str()),
            Role::User => history.push(RigMessage::user(m.content.clone())),
            Role::Assistant => {
                if m.tool_calls.is_empty() {
                    history.push(RigMessage::assistant(m.content.clone()));
                    continue;
                }
                let mut parts = Vec::new();
                if !m.content.is_empty() {
                    parts.push(AssistantContent::text(m.content.clone()));
                }
                for c in &m.tool_calls {
                    called.insert(c.id.as_str(), c.name.as_str());
                    parts.push(AssistantContent::tool_call(c.id.as_str(), tool_name(&c.name)?, c.arguments.clone()));
                }
                history.push(RigMessage::Assistant(AssistantMessage::new(parts)));
            }
            Role::Tool => {
                let id = m.tool_call_id.as_deref().unwrap_or_default();
                let name = called.get(id).copied().unwrap_or("tool");
                results.push(UserContent::tool_result(
                    CallId::from_wire(id),
                    tool_name(name)?,
                    vec![ToolResultContent::text(m.content.clone())],
                ));
            }
        }
    }
    if !results.is_empty() {
        history.push(RigMessage::User { content: results });
    }
    if history.is_empty() {
        return Err(Error::InvalidArgs {
            capability: axon_contracts::models::CHAT.into(),
            message: "no user message".into(),
        });
    }

    let mut out = CompletionRequest::from(history);
    if !system.is_empty() {
        out = out.preamble(system.join("\n\n"));
    }
    let mut tools = Vec::new();
    for t in &req.tools {
        tools.push(ToolDefinition::new(tool_name(&t.name)?, t.description.clone(), t.input_schema.clone()));
    }
    if !tools.is_empty() {
        out = out.tools(tools);
    }
    if let Some(n) = req.max_tokens.or(max_tokens) {
        out = out.max_tokens(n as u64);
    }
    if let Some(t) = req.temperature.or(temperature) {
        out = out.temperature(t as f64);
    }
    Ok(out)
}

pub fn response(resp: &CompletionResponse) -> Result<(Message, Stop, Usage)> {
    let mut message = Message::assistant(resp.text());
    message.tool_calls = resp
        .tool_calls()
        .map(|c| ToolCall {
            id: c.id.wire().into_owned(),
            name: c.function.name.as_str().to_string(),
            arguments: c.function.arguments_value(),
        })
        .collect();
    let stop = match resp.stop() {
        StopReason::Length => Stop::MaxTokens,
        StopReason::Error(e) | StopReason::Aborted(e) => {
            return Err(Error::plugin(format!("the model stopped abnormally: {e}")))
        }
        _ if !message.tool_calls.is_empty() => Stop::ToolCalls,
        _ => Stop::End,
    };
    let usage = Usage {
        input: resp.usage.input_tokens.unwrap_or(0),
        output: resp.usage.output_tokens.unwrap_or(0),
        cached: resp.usage.cached_input_tokens.unwrap_or(0),
    };
    Ok((message, stop, usage))
}
