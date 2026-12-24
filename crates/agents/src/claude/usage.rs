//! Tokens, cost and subscription limits.

use rustycrew_proto::*;
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn now() -> Millis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| Millis::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

/// Works out what one turn cost from totals that cover the whole conversation.
#[derive(Debug)]
pub(super) struct Spending {
    /// The last total. `None` when a resumed conversation brings one we never saw.
    total: Option<TokenUsage>,
}

impl Spending {
    pub fn new(resumed: bool) -> Self {
        Self {
            total: (!resumed).then(TokenUsage::default),
        }
    }

    /// Usage since the previous result, subagents included.
    pub fn turn(&mut self, result: &Value) -> TokenUsage {
        let total = sum(&result["modelUsage"], result["total_cost_usd"].as_f64());
        // A failed start reports zeros. The next real total still includes the past.
        let before = if total.total() == 0 && total.cost_usd.unwrap_or_default() == 0.0 {
            self.total
        } else {
            self.total.replace(total)
        };
        if result["model_usage_since_last_result"].is_object() {
            return sum(&result["model_usage_since_last_result"], None);
        }
        let main = main_loop(&result["usage"]);
        match before.map(|before| difference(&total, &before)) {
            // Without a list per model there is only the main conversation to count.
            Some(spent) if spent.total() == 0 => TokenUsage {
                cost_usd: spent.cost_usd,
                ..main
            },
            Some(spent) => spent,
            None => main,
        }
    }
}

fn difference(total: &TokenUsage, before: &TokenUsage) -> TokenUsage {
    let cost = total.cost_usd.unwrap_or_default() - before.cost_usd.unwrap_or_default();
    if cost < 0.0 || total.total() < before.total() {
        // Counting started again from zero.
        return *total;
    }
    TokenUsage {
        input: total.input.saturating_sub(before.input),
        output: total.output.saturating_sub(before.output),
        cache_read: total.cache_read.saturating_sub(before.cache_read),
        cache_write: total.cache_write.saturating_sub(before.cache_write),
        cost_usd: total.cost_usd.map(|_| cost),
    }
}

/// Adds up a map of model name to usage. `cost` replaces the sum of the models' costs.
fn sum(models: &Value, cost: Option<f64>) -> TokenUsage {
    let mut sum = TokenUsage::default();
    for model in models
        .as_object()
        .into_iter()
        .flat_map(|models| models.values())
    {
        let count = |key: &str| model[key].as_u64().unwrap_or_default();
        sum.add(&TokenUsage {
            input: count("inputTokens"),
            output: count("outputTokens"),
            cache_read: count("cacheReadInputTokens"),
            cache_write: count("cacheCreationInputTokens"),
            cost_usd: model["costUSD"].as_f64(),
        });
    }
    sum.cost_usd = cost.or(sum.cost_usd);
    sum
}

fn main_loop(usage: &Value) -> TokenUsage {
    let count = |key: &str| usage[key].as_u64().unwrap_or_default();
    TokenUsage {
        input: count("input_tokens"),
        output: count("output_tokens"),
        cache_read: count("cache_read_input_tokens"),
        cache_write: count("cache_creation_input_tokens"),
        cost_usd: None,
    }
}

/// Subscription windows. The server knows which configured agent this is and may
/// replace `agent`.
pub(super) fn limits(info: &Value, now: Millis) -> Vec<LimitWindow> {
    let window = |name: &str, used: Option<f64>, resets_at: &Value| {
        Some(LimitWindow {
            agent: AgentId::new("claude"),
            label: limit_label(name),
            used: used?.clamp(0.0, 1.0),
            resets_at: resets_at
                .as_i64()
                .map(|seconds| seconds.saturating_mul(1000)),
            updated_at: now,
            window_ms: None,
        })
    };
    if let Some(windows) = info["unifiedWindows"].as_object() {
        return windows
            .iter()
            .filter_map(|(name, limit)| {
                window(name, limit["utilization"].as_f64(), &limit["resetsAt"])
            })
            .collect();
    }
    let rejected = (info["status"] == "rejected").then_some(1.0);
    let used = info["utilization"].as_f64().or(rejected);
    info["rateLimitType"]
        .as_str()
        .and_then(|name| window(name, used, &info["resetsAt"]))
        .into_iter()
        .collect()
}

fn limit_label(name: &str) -> String {
    match name {
        "five_hour" => "5 hours".to_owned(),
        "seven_day" => "Week".to_owned(),
        "overage" => "Extra usage".to_owned(),
        _ => match name.strip_prefix("seven_day_") {
            Some(scope) => format!("Week ({})", scope.replace('_', " ")),
            None => name.replace('_', " "),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn total(output: u64, cost: f64) -> Value {
        json!({
            "total_cost_usd": cost,
            "usage": {"input_tokens": 1, "output_tokens": 5},
            "modelUsage": {"m": {"inputTokens": 0, "outputTokens": output, "costUSD": cost}},
        })
    }

    fn close(cost: Option<f64>, expected: f64) -> bool {
        cost.is_some_and(|cost| (cost - expected).abs() < 1e-9)
    }

    #[test]
    fn totals_become_turns() {
        let mut spending = Spending::new(false);
        let first = spending.turn(&total(10, 0.5));
        assert!(first.output == 10 && close(first.cost_usd, 0.5));
        let second = spending.turn(&total(25, 0.75));
        assert!(second.output == 15 && close(second.cost_usd, 0.25));
        // A crash reports zeros without forgetting the past.
        assert_eq!(spending.turn(&json!({"total_cost_usd": 0.0})).output, 0);
        let third = spending.turn(&total(30, 1.0));
        assert!(third.output == 5 && close(third.cost_usd, 0.25));
        // `/clear` starts counting again.
        let fresh = spending.turn(&total(3, 0.1));
        assert!(fresh.output == 3 && close(fresh.cost_usd, 0.1));
    }

    #[test]
    fn a_resumed_total_is_not_charged_to_the_first_turn() {
        let mut spending = Spending::new(true);
        let first = spending.turn(&total(1000, 9.0));
        assert_eq!((first.output, first.cost_usd), (5, None));
        let second = spending.turn(&total(1010, 9.5));
        assert!(second.output == 10 && close(second.cost_usd, 0.5));
    }

    #[test]
    fn an_exact_count_wins() {
        let mut result = total(1000, 9.0);
        result["model_usage_since_last_result"] = json!({
            "a": {"outputTokens": 1, "costUSD": 0.1},
            "b": {"outputTokens": 2, "cacheReadInputTokens": 7, "costUSD": 0.2},
        });
        let turn = Spending::new(true).turn(&result);
        assert_eq!((turn.output, turn.cache_read), (3, 7));
        assert!(close(turn.cost_usd, 0.3));
        result["model_usage_since_last_result"] = json!({});
        assert_eq!(Spending::new(true).turn(&result), TokenUsage::default());
    }

    #[test]
    fn limit_windows() {
        let info = json!({"unifiedWindows": {
            "five_hour": {"utilization": 0.84, "resetsAt": 1_798_042_200},
            "seven_day_opus": {"utilization": 1.2},
            "seven_day": {"status": "allowed"},
        }});
        let limits = limits_by_label(&info);
        assert_eq!(limits.len(), 2);
        assert_eq!(limits["5 hours"].resets_at, Some(1_798_042_200_000));
        assert!((limits["Week (opus)"].used - 1.0).abs() < f64::EPSILON);

        let old = json!({"status": "rejected", "rateLimitType": "seven_day", "resetsAt": 5});
        assert!((limits_by_label(&old)["Week"].used - 1.0).abs() < f64::EPSILON);
        assert!(limits_by_label(&json!({"status": "allowed"})).is_empty());
        assert!(limits_by_label(&Value::Null).is_empty());
    }

    fn limits_by_label(info: &Value) -> std::collections::HashMap<String, LimitWindow> {
        let limits = limits(info, 0).into_iter();
        limits.map(|limit| (limit.label.clone(), limit)).collect()
    }
}
