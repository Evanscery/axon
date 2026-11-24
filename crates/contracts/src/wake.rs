//! Proactive wake-up. The judge decides whether the main model is woken for an item, and
//! with what confidence; the model decides everything after that. Nothing reaches the
//! user that the model did not write.

use crate::item::Item;
use crate::judge::Answer;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// `WatchArgs` → `Watch`. Offered to the model as a tool.
pub const WATCH: &str = "wake.watch";
/// `{ id }` → `{ removed: bool }`. Offered to the model as a tool.
pub const UNWATCH: &str = "wake.unwatch";
/// `{}` → `Vec<Watch>`. Offered to the model as a tool.
pub const WATCHES: &str = "wake.watches";
/// `{}` → `LevelState`.
pub const LEVEL: &str = "wake.level";
/// `SetLevel` → `LevelState`. Offered to the model as a tool.
pub const SET_LEVEL: &str = "wake.set_level";
/// `LogQuery` → `Vec<Decision>`.
pub const LOG: &str = "wake.log";
/// `{}` → `{ items: u32, run: Option<String> }`: run the pending batch now.
pub const FLUSH: &str = "wake.flush";
/// `Item` → `Decision`: consider an item right now (what `<domain>.received` does).
pub const CONSIDER: &str = "wake.consider";

/// Payload `Decision`: what was decided for one item.
pub const TOPIC_DECIDED: &str = "wake.decided";

/// Options of the standing question "should the main model look at this?".
pub const NOW: &str = "now";
pub const LATER: &str = "later";
pub const IGNORE: &str = "ignore";
/// Options of a watch's question.
pub const MATCH: &str = "match";
pub const NO_MATCH: &str = "no_match";
/// Name of the standing question; a watch's question is `watch:<id>`.
pub const Q_WAKE: &str = "wake";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WatchArgs {
    /// The condition to wake up for, in plain language, e.g. "a reply from the landlord
    /// about the lease renewal". It is checked against everything that arrives.
    pub condition: String,
    /// When the watch ends, milliseconds since the Unix epoch. Leave out for 7 days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<i64>,
    /// Why it was set, for the user who reads the list later.
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Watch {
    pub id: String,
    pub condition: String,
    pub created: i64,
    pub expires: i64,
    #[serde(default)]
    pub note: String,
    /// `user` or the run that set it.
    #[serde(default)]
    pub by: String,
    /// How many items matched so far.
    #[serde(default)]
    pub hits: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SetLevel {
    /// `quiet`, `standard`, `focused` or `heightened`.
    pub level: String,
    /// Go back to the previous level at this time (milliseconds since the Unix epoch).
    /// Leave out to keep the level until changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LevelState {
    pub level: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    pub thresholds: Thresholds,
    /// Tokens all model calls used in the last day, measured against the level's
    /// `daily_tokens`: past it, nothing is pushed at once, only in the summaries.
    pub spent_today: u64,
    /// Items waiting for the next batch run.
    pub pending: u32,
}

/// One attention level. The two thresholds are the granularity knob. The assistant may
/// tune the thresholds from the user's feedback; the daily budget is the user's alone.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Thresholds {
    /// Wake the model at once when P(now) is at least this.
    #[schemars(extend("x-evolvable" = true))]
    pub immediate: f64,
    /// Otherwise keep the item for the next batch run when P(now) + P(later) is at
    /// least this. Below it the item is only stored.
    #[schemars(extend("x-evolvable" = true))]
    pub batch: f64,
    /// Wake at once when a watch matches with at least this probability.
    #[schemars(extend("x-evolvable" = true))]
    pub watch: f64,
    /// Minutes between batch runs.
    pub batch_minutes: u32,
    /// Tokens per day for all model calls (chat, tasks, reflection, wake). When used up,
    /// immediate wake-ups join the batch instead.
    pub daily_tokens: u64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            immediate: 0.75,
            batch: 0.45,
            watch: 0.6,
            batch_minutes: 240,
            daily_tokens: 1_000_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// The model was woken for this item alone.
    Immediate,
    /// Kept for the next batch run.
    Batch,
    /// Stored, no tokens spent; a later run can still find it.
    #[default]
    Store,
}

/// Why an action was chosen. Stable strings: the log page and the calibration read them.
pub mod reason {
    pub const RULE_BLOCKED: &str = "rule:blocked";
    pub const RULE_VIP: &str = "rule:vip";
    pub const RULE_BULK: &str = "rule:bulk";
    pub const WATCH: &str = "watch";
    pub const NOW: &str = "now";
    pub const LATER: &str = "later";
    pub const BELOW: &str = "below";
    pub const BUDGET: &str = "budget";
    pub const JUDGE_FAILED: &str = "judge:failed";
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Decision {
    pub item: Item,
    pub ts: i64,
    pub level: String,
    pub action: Action,
    pub reason: String,
    /// The judge's answers by question name; empty when a rule decided.
    #[serde(default)]
    pub answers: BTreeMap<String, Answer>,
    /// The run that handled it, once there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// How that run ended for the user: `notified`, `quiet` (the model looked and
    /// decided not to disturb), `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(default)]
    pub tokens: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LogQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}
