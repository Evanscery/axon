use axon_contracts::wake::Thresholds;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const LEVELS: [&str; 4] = ["quiet", "standard", "focused", "heightened"];

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WakeConfig {
    /// Attention level when nothing overrides it.
    #[schemars(extend("x-level" = "basic", "enum" = ["quiet", "standard", "focused", "heightened"]))]
    pub level: String,
    /// Thresholds per level. An entry may name only the fields it changes; the rest keep
    /// the level's defaults. The assistant may tune the thresholds from the user's
    /// feedback, never the daily budget.
    #[schemars(extend("x-level" = "advanced"))]
    #[serde(deserialize_with = "levels")]
    pub levels: BTreeMap<String, Thresholds>,
    /// What the user currently cares about, in a sentence. The judge reads it.
    #[schemars(extend("x-level" = "basic"))]
    pub focus: String,
    /// Topics whose payload is an item to consider.
    #[schemars(extend("x-level" = "advanced"))]
    pub sources: Vec<String>,
    #[schemars(extend("x-level" = "basic"))]
    pub rules: Rules,
    /// Added to P(now) for senders containing the key. Learned from feedback; kept small.
    #[schemars(extend("x-level" = "advanced", "x-evolvable" = true))]
    pub priors: BTreeMap<String, f64>,
    /// The standing question the judge answers for every item.
    #[schemars(extend("x-level" = "advanced"))]
    pub question: String,
    /// Characters of an item's text the judge reads.
    #[schemars(extend("x-level" = "advanced"))]
    pub state_chars: usize,
    /// Token budget of one wake or batch run.
    #[schemars(extend("x-level" = "advanced"))]
    pub run_tokens: u64,
    /// Items in one batch run at most; the rest wait for the next.
    #[schemars(extend("x-level" = "advanced"))]
    pub batch_items: u32,
    /// Days a watch lasts when no end is given.
    #[schemars(extend("x-level" = "advanced"))]
    pub watch_days: u32,
    #[schemars(extend("x-level" = "advanced"))]
    pub max_watches: usize,
    /// Runs an item may fail in before it is left in the store.
    #[schemars(extend("x-level" = "advanced"))]
    pub max_attempts: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Rules {
    /// Senders that are stored without asking anyone.
    pub blocked: Vec<String>,
    /// Senders the main model always reads at once.
    pub vip: Vec<String>,
    /// Ask the judge about mailing-list mail too. Off: it is stored unread unless a
    /// watch is active.
    pub judge_bulk: bool,
}

impl Default for WakeConfig {
    fn default() -> Self {
        WakeConfig {
            level: "standard".into(),
            levels: default_levels(),
            focus: String::new(),
            sources: vec!["mail.received".into(), "call.ended".into()],
            rules: Rules::default(),
            priors: BTreeMap::new(),
            question: "You screen what arrives for a personal assistant. Should the \
                       assistant's main model read this item on the user's behalf? \
                       now: it needs attention soon, or the user would want to know today. \
                       later: worth a line in the next summary. \
                       ignore: no value to the user (promotion, routine automated notice)."
                .into(),
            state_chars: 1500,
            run_tokens: 30_000,
            batch_items: 30,
            watch_days: 7,
            max_watches: 12,
            max_attempts: 3,
        }
    }
}

/// Levels as configured, each laid over the defaults of the level with that name: a
/// layer that moves one threshold does not have to repeat the others.
fn levels<'de, D: serde::Deserializer<'de>>(de: D) -> Result<BTreeMap<String, Thresholds>, D::Error> {
    use serde::de::Error;
    let given = BTreeMap::<String, serde_json::Map<String, serde_json::Value>>::deserialize(de)?;
    let mut out = default_levels();
    for (name, fields) in given {
        let base = out.get(&name).copied().unwrap_or_default();
        let mut whole = serde_json::to_value(base).map_err(D::Error::custom)?;
        if let Some(map) = whole.as_object_mut() {
            map.extend(fields);
        }
        out.insert(name, serde_json::from_value(whole).map_err(D::Error::custom)?);
    }
    Ok(out)
}

pub fn default_levels() -> BTreeMap<String, Thresholds> {
    let t = |immediate, batch, watch, batch_minutes, daily_tokens| Thresholds {
        immediate,
        batch,
        watch,
        batch_minutes,
        daily_tokens,
    };
    BTreeMap::from([
        // The budgets count every model call of the day, chat included.
        ("quiet".to_string(), t(0.90, 0.60, 0.75, 720, 300_000)),
        ("standard".to_string(), t(0.75, 0.45, 0.60, 240, 1_000_000)),
        ("focused".to_string(), t(0.55, 0.30, 0.45, 60, 2_500_000)),
        ("heightened".to_string(), t(0.35, 0.15, 0.30, 20, 6_000_000)),
    ])
}

/// How far a learned prior may move P(now).
pub const MAX_PRIOR: f64 = 0.3;

impl WakeConfig {
    pub fn knows_level(&self, level: &str) -> bool {
        self.levels.contains_key(level) || LEVELS.contains(&level)
    }

    pub fn level_names(&self) -> Vec<String> {
        let mut names: Vec<String> = LEVELS.iter().map(|s| s.to_string()).collect();
        for k in self.levels.keys() {
            if !names.contains(k) {
                names.push(k.clone());
            }
        }
        names
    }

    /// Thresholds of a level, kept inside sane bounds whatever the config (or the
    /// assistant's own tuning) says.
    pub fn thresholds(&self, level: &str) -> Thresholds {
        let defaults = default_levels();
        let mut t = self
            .levels
            .get(level)
            .or_else(|| defaults.get(level))
            .copied()
            .unwrap_or_default();
        t.immediate = t.immediate.clamp(0.05, 0.99);
        t.batch = t.batch.clamp(0.02, t.immediate);
        t.watch = t.watch.clamp(0.05, 0.99);
        t.batch_minutes = t.batch_minutes.clamp(5, 24 * 60);
        t
    }

    pub fn prior(&self, from_lower: &str) -> f64 {
        if from_lower.is_empty() {
            return 0.0;
        }
        self.priors
            .iter()
            .filter(|(k, _)| !k.trim().is_empty() && from_lower.contains(&k.trim().to_lowercase()))
            .map(|(_, v)| *v)
            .sum::<f64>()
            .clamp(-MAX_PRIOR, MAX_PRIOR)
    }
}
