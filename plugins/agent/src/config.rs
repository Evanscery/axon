use axon_contracts::agent::RunKind;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct AgentConfig {
    /// Capabilities the model may call. `mail.*` matches every capability under `mail.`.
    #[schemars(extend("x-level" = "advanced"))]
    pub tools: Vec<String>,
    /// Capabilities withheld from the model, per run kind (`all` for every kind).
    /// Sending mail is withheld by default: the user confirms a draft instead.
    #[schemars(extend("x-level" = "advanced"))]
    pub deny: BTreeMap<String, Vec<String>>,
    /// Run kinds that get a tool list of their own instead of `tools`. Reflection only
    /// proposes changes and looks things up.
    #[schemars(extend("x-level" = "advanced"))]
    pub only: BTreeMap<String, Vec<String>>,
    /// Model role per run kind.
    #[schemars(extend("x-level" = "advanced"))]
    pub roles: BTreeMap<String, String>,
    /// Token budget of a run when the caller sets none, per run kind.
    #[schemars(extend("x-level" = "advanced"))]
    pub budgets: BTreeMap<String, u64>,
    /// Rounds of tool calls in one run at most.
    #[schemars(extend("x-level" = "advanced"))]
    pub max_steps: u32,
    /// Longest reply, in tokens.
    #[schemars(extend("x-level" = "advanced"))]
    pub reply_tokens: u32,
    /// Characters of a tool result the model sees at once; the rest stays readable
    /// through a handle.
    #[schemars(extend("x-level" = "advanced"))]
    pub tool_result_chars: usize,
    /// Lines of background activity kept for the chat to see.
    #[schemars(extend("x-level" = "advanced"))]
    pub digest_lines: u32,
}

impl Default for AgentConfig {
    fn default() -> Self {
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        AgentConfig {
            tools: s(&[
                "wake.watch",
                "wake.unwatch",
                "wake.watches",
                "wake.set_level",
                "notify.send",
                "schedule.add",
                "schedule.remove",
                "schedule.list",
                "memory.remember",
                "agent.recall",
                "context.read",
                "mail.search",
                "mail.read",
                "mail.draft",
                "skills.read",
                "skills.write",
                "call.place",
                "call.list",
                "call.read",
                "mcp.*",
                "script.*", "external.*",
            ]),
            deny: BTreeMap::from(
                [
                    // The user is in the conversation: the reply is the notification.
                    ("chat", s(&["notify.send"])),
                    // Background runs follow skills; writing them is for the conversation
                    // and for reflection, which have the budget to do it well.
                    ("wake", s(&["skills.write"])),
                    ("batch", s(&["skills.write"])),
                    ("schedule", s(&["skills.write"])),
                ]
                .map(|(k, v)| (k.to_string(), v)),
            ),
            only: BTreeMap::from([(
                "reflect".to_string(),
                s(&["reflect.propose", "agent.recall", "skills.read", "context.read"]),
            )]),
            roles: BTreeMap::from(
                [
                    ("chat", "chat"),
                    ("wake", "wake"),
                    ("batch", "wake"),
                    ("schedule", "chat"),
                    ("reflect", "reflect"),
                ]
                .map(|(k, v)| (k.to_string(), v.to_string())),
            ),
            budgets: BTreeMap::from(
                [
                    ("chat", 120_000u64),
                    ("wake", 30_000),
                    ("batch", 40_000),
                    ("schedule", 60_000),
                    ("reflect", 60_000),
                ]
                .map(|(k, v)| (k.to_string(), v)),
            ),
            max_steps: 12,
            reply_tokens: 2000,
            tool_result_chars: 6000,
            digest_lines: 20,
        }
    }
}

fn matches(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix(".*") {
        Some(prefix) => name.strip_prefix(prefix).is_some_and(|r| r.starts_with('.')),
        None => pattern == name,
    }
}

impl AgentConfig {
    pub fn role(&self, kind: RunKind) -> String {
        self.roles
            .get(kind.as_str())
            .cloned()
            .unwrap_or_else(|| "chat".to_string())
    }

    pub fn budget(&self, kind: RunKind) -> u64 {
        self.budgets.get(kind.as_str()).copied().unwrap_or(60_000)
    }

    pub fn allows(&self, kind: RunKind, capability: &str) -> bool {
        let denied = |key: &str| {
            self.deny
                .get(key)
                .is_some_and(|d| d.iter().any(|p| matches(p, capability)))
        };
        let offered = self.only.get(kind.as_str()).unwrap_or(&self.tools);
        offered.iter().any(|p| matches(p, capability)) && !denied("all") && !denied(kind.as_str())
    }
}
