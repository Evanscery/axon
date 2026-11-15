//! The decision contract: questions with fixed options in, a choice with a probability
//! per option out. Same shape as Jev's System One API, so the hosted Jev, a local
//! Jev-style model, and any local model read through constrained decoding all fit behind it.

use crate::Usage;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// `JudgeRequest` → `JudgeResponse`.
pub const DECIDE: &str = "judge.decide";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JudgeRequest {
    /// What is being judged: the situation, as text.
    pub state: String,
    /// Questions by name. All are answered in one pass.
    pub questions: BTreeMap<String, Question>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Question {
    /// What to decide.
    pub instructions: String,
    /// The options; the answer is exactly one of them.
    pub criteria: Vec<String>,
}

impl Question {
    pub fn new(instructions: impl Into<String>, criteria: &[&str]) -> Self {
        Question {
            instructions: instructions.into(),
            criteria: criteria.iter().map(|s| s.to_string()).collect(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JudgeResponse {
    pub answers: BTreeMap<String, Answer>,
    /// Which backend answered: `jev-api`, `local`, `logprobs`.
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub usage: Usage,
    #[serde(default)]
    pub ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Answer {
    pub choice: String,
    /// Probability of each option; sums to 1.
    pub probabilities: BTreeMap<String, f64>,
}

impl Answer {
    /// Probability of the option that was chosen.
    pub fn confidence(&self) -> f64 {
        self.p(&self.choice)
    }

    /// Probability of one option; 0 for an option that was not offered.
    pub fn p(&self, option: &str) -> f64 {
        self.probabilities.get(option).copied().unwrap_or(0.0)
    }

    /// An answer from raw scores: normalised, the largest chosen.
    pub fn from_scores(scores: impl IntoIterator<Item = (String, f64)>) -> Self {
        let mut probabilities: BTreeMap<String, f64> = scores
            .into_iter()
            .map(|(k, v)| (k, if v.is_finite() && v > 0.0 { v } else { 0.0 }))
            .collect();
        let sum: f64 = probabilities.values().sum();
        let n = probabilities.len().max(1) as f64;
        for v in probabilities.values_mut() {
            *v = if sum > 0.0 { *v / sum } else { 1.0 / n };
        }
        let choice = probabilities
            .iter()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(k, _)| k.clone())
            .unwrap_or_default();
        Answer {
            choice,
            probabilities,
        }
    }
}
