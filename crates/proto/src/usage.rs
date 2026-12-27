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

/// The rate limit resets that the subscription of an agent holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Resets {
    /// They are not looked for: Claude Code's are only with `claude_resets` in the settings.
    pub off: bool,
    pub options: Vec<ResetOption>,
    /// Why there is none to use, in words for the person.
    pub none: Option<String>,
}

/// One kind of reset to use.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResetOption {
    /// Names it to `usage_reset`. Empty when the agent picks one itself.
    pub credit: String,
    pub label: String,
    pub description: String,
    /// How many of this kind are left.
    pub count: u32,
    pub expires_at: Option<Millis>,
}

/// What became of a reset that was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResetOutcome {
    Reset,
    /// No limit is in a state to be reset: nothing was spent.
    NothingToReset,
    NoCredit,
    /// This request was already answered with a reset.
    AlreadyRedeemed,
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

impl LimitWindow {
    /// The length of a window as its label tells it: `5 hours`, `Week`, `Week (opus)`,
    /// `Plan: 2 days`, `30 minutes`. `None` when the label says nothing about time.
    pub fn length_of_label(label: &str) -> Option<i64> {
        const MINUTE: i64 = 60_000;
        let label = label.rsplit_once(": ").map_or(label, |(_, label)| label);
        let mut words = label.split_whitespace();
        let first = words.next()?;
        let (count, unit) = match first.parse::<i64>() {
            Ok(count) => (count, words.next()?),
            Err(_) => (1, first),
        };
        let unit = unit.to_ascii_lowercase();
        let unit = unit.trim_end_matches('s');
        let minutes = match unit {
            "minute" | "min" => 1,
            "hour" | "hr" => 60,
            "day" => 24 * 60,
            "week" => 7 * 24 * 60,
            _ => return None,
        };
        count
            .checked_mul(minutes)
            .and_then(|minutes| minutes.checked_mul(MINUTE))
            .filter(|length| *length > 0)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageReport {
    pub rows: Vec<UsageRow>,
    pub limits: Vec<LimitWindow>,
    /// Set while past conversations are still being read: the figures are not all there.
    #[serde(default)]
    pub history: Option<HistoryProgress>,
}

/// How much of the files of past conversations is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryProgress {
    pub done_bytes: u64,
    pub total_bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_tells_how_long_the_window_is() {
        let hour = 3_600_000;
        for (label, length) in [
            ("5 hours", Some(5 * hour)),
            ("1 hour", Some(hour)),
            ("Week", Some(168 * hour)),
            ("Week (opus)", Some(168 * hour)),
            ("Codex: 2 days", Some(48 * hour)),
            ("Plan: Week", Some(168 * hour)),
            ("30 minutes", Some(hour / 2)),
            ("Day", Some(24 * hour)),
            ("Extra usage", None),
            ("Primary", None),
            ("", None),
            ("0 hours", None),
            ("-3 hours", None),
            ("5", None),
            ("9223372036854775807 weeks", None),
        ] {
            assert_eq!(LimitWindow::length_of_label(label), length, "{label}");
        }
    }
}
