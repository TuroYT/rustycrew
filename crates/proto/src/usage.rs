use crate::{AgentId, Millis};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TokenUsage {
    /// Fresh input, cache excluded.
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// API-equivalent estimate reported by the agent.
    pub cost_usd: Option<f64>,
}

impl TokenUsage {
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    pub fn add(&mut self, other: &Self) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.cost_usd = match (self.cost_usd, other.cost_usd) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        };
    }
}

/// How finely [`UsageRow`]s split time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageBucket {
    #[default]
    Day,
    /// For one day: the rows from `since` on are cut by local hour.
    Hour,
}

/// One model's usage on one local day, or in one local hour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    /// `YYYY-MM-DD` in the client's time zone, or `YYYY-MM-DDTHH` for hourly buckets.
    pub day: String,
    pub agent: AgentId,
    pub model: String,
    pub turns: u32,
    pub usage: TokenUsage,
    /// Some turns used tokens but reported no cost, so `usage.cost_usd` is too low.
    #[serde(default)]
    pub unpriced: bool,
}

/// A subscription limit reported by an agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LimitWindow {
    pub agent: AgentId,
    /// e.g. `5 hours`, `Week`.
    pub label: String,
    /// 0.0 to 1.0.
    pub used: f64,
    pub resets_at: Option<Millis>,
    pub updated_at: Millis,
    /// Length of the window, when the label tells it. With `resets_at` it gives the time left
    /// in proportion.
    #[serde(default)]
    pub window_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageReport {
    pub rows: Vec<UsageRow>,
    pub limits: Vec<LimitWindow>,
}
