//! Tokens, subscription limits and errors, as Codex reports them.

use crate::{
    Failure,
    text::{cut, plain},
};
use rustycrew_proto::*;
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

/// Longest extra detail added to an error.
const DETAILS_CHARS: usize = 500;

pub(super) fn now() -> Millis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| Millis::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

/// One count of tokens, as Codex's `TokenUsageBreakdown` has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    total: u64,
    input: u64,
    cached: u64,
    cache_written: u64,
    output: u64,
}

impl Counts {
    fn read(breakdown: &Value) -> Self {
        let count = |key: &str| breakdown[key].as_u64().unwrap_or_default();
        Self {
            total: count("totalTokens"),
            input: count("inputTokens"),
            cached: count("cachedInputTokens"),
            cache_written: count("cacheWriteInputTokens"),
            output: count("outputTokens"),
        }
    }

    fn since(self, before: Self) -> Self {
        Self {
            total: self.total.saturating_sub(before.total),
            input: self.input.saturating_sub(before.input),
            cached: self.cached.saturating_sub(before.cached),
            cache_written: self.cache_written.saturating_sub(before.cache_written),
            output: self.output.saturating_sub(before.output),
        }
    }

    /// Codex counts cached tokens inside the input.
    fn usage(self) -> TokenUsage {
        TokenUsage {
            input: self.input.saturating_sub(self.cached),
            output: self.output,
            cache_read: self.cached,
            cache_write: self.cache_written,
            cost_usd: None,
        }
    }
}

/// Works out what each turn used from totals that cover the whole conversation.
#[derive(Debug, Default)]
pub(super) struct Meter {
    /// The last total. `None` until one is seen: a resumed conversation brings a total
    /// that includes its past.
    total: Option<Counts>,
    /// The last gauge sent.
    context: Option<ContextUsage>,
}

/// What a `thread/tokenUsage/updated` adds.
#[derive(Debug, PartialEq)]
pub(super) struct Reading {
    pub spent: TokenUsage,
    /// Set when it differs from the previous one.
    pub context: Option<ContextUsage>,
}

impl Meter {
    /// Tokens in the context, as last reported.
    pub fn used(&self) -> Option<u64> {
        self.context.map(|context| context.used)
    }

    pub fn read(&mut self, usage: &Value) -> Reading {
        let total = Counts::read(&usage["total"]);
        let last = Counts::read(&usage["last"]);
        let spent = match self.total.replace(total) {
            // Counting started again from zero, e.g. after a compaction.
            Some(before) if total.total >= before.total => total.since(before),
            _ => last,
        };
        let context = ContextUsage {
            used: last.total,
            window: usage["modelContextWindow"]
                .as_u64()
                .filter(|window| *window > 0),
            auto_compact_at: None,
        };
        Reading {
            spent: spent.usage(),
            context: (self.context.replace(context) != Some(context)).then_some(context),
        }
    }
}

/// Subscription windows. The server knows which configured agent this is and may
/// replace `agent`.
pub(super) fn limits(snapshot: &Value, now: Millis) -> Vec<LimitWindow> {
    // Buckets of one model carry their own name.
    let scope = snapshot["limitId"]
        .as_str()
        .filter(|id| !id.is_empty() && *id != "codex")
        .map(|id| snapshot["limitName"].as_str().unwrap_or(id));
    let window = |window: &Value, fallback: &str| {
        let used = window["usedPercent"].as_f64()?;
        let label = window["windowDurationMins"]
            .as_i64()
            .filter(|minutes| *minutes > 0)
            .map_or_else(|| fallback.to_owned(), duration_label);
        Some(LimitWindow {
            agent: AgentId::new("codex"),
            label: match scope {
                Some(scope) => format!("{scope}: {label}"),
                None => label,
            },
            used: (used / 100.0).clamp(0.0, 1.0),
            resets_at: window["resetsAt"]
                .as_i64()
                .map(|seconds| seconds.saturating_mul(1000)),
            updated_at: now,
            window_ms: None,
        })
    };
    [
        window(&snapshot["primary"], "Primary"),
        window(&snapshot["secondary"], "Secondary"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn duration_label(minutes: i64) -> String {
    const HOUR: i64 = 60;
    const DAY: i64 = 24 * HOUR;
    const WEEK: i64 = 7 * DAY;
    let plural = |count: i64, unit: &str| {
        let s = if count == 1 { "" } else { "s" };
        format!("{count} {unit}{s}")
    };
    match minutes {
        WEEK => "Week".to_owned(),
        m if m % WEEK == 0 => plural(m / WEEK, "week"),
        m if m % DAY == 0 => plural(m / DAY, "day"),
        m if m % HOUR == 0 => plural(m / HOUR, "hour"),
        m => plural(m, "minute"),
    }
}

/// What the user reads when a turn fails: Codex's own sentence, or ours where the
/// advice matters more.
pub(super) fn error_text(error: &Value) -> String {
    let message = plain(error["message"].as_str().unwrap_or_default());
    let message = message.trim();
    let kind = error_kind(error);
    let known = match kind {
        Some("unauthorized") => {
            Some("Codex is signed out. Run `codex login` in a terminal, then try again.".to_owned())
        }
        Some("contextWindowExceeded") => Some(
            "The conversation no longer fits in the model's context window. Start a new thread."
                .to_owned(),
        ),
        Some("usageLimitExceeded") if message.is_empty() => {
            Some("You reached your Codex usage limit.".to_owned())
        }
        _ => None,
    };
    let mut text = known.unwrap_or_else(|| match (message, kind) {
        ("", Some(kind)) => format!("Codex failed ({kind})."),
        ("", None) => "Codex reported an error.".to_owned(),
        (message, _) => message.to_owned(),
    });
    let details = plain(error["additionalDetails"].as_str().unwrap_or_default());
    let details = details.trim();
    if !details.is_empty() && !text.contains(details) {
        text.push('\n');
        text.push_str(cut(details, DETAILS_CHARS));
    }
    text
}

pub(super) fn failure(error: &Value) -> Failure {
    let class = match error_kind(error) {
        Some("usageLimitExceeded") => FailureClass::UsageLimit,
        Some("unauthorized") => FailureClass::Auth,
        Some(
            "serverOverloaded"
            | "internalServerError"
            | "httpConnectionFailed"
            | "responseStreamConnectionFailed"
            | "responseStreamDisconnected"
            | "responseTooManyFailedAttempts",
        ) => FailureClass::Network,
        _ => FailureClass::Other,
    };
    Failure::new(class, error_text(error))
}

/// Codex names a kind of error, or wraps its details in an object of that name.
fn error_kind(error: &Value) -> Option<&str> {
    let info = &error["codexErrorInfo"];
    info.as_str()
        .or_else(|| info.as_object()?.keys().next().map(String::as_str))
}

/// Whether a failed turn hit a limit of the account, which the limits should show.
pub(super) fn is_usage_limit(error: &Value) -> bool {
    error["codexErrorInfo"] == "usageLimitExceeded"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn usage(total: u64, last: u64, window: Value) -> Value {
        let counts = |n: u64| {
            json!({"totalTokens": n + 5, "inputTokens": n, "cachedInputTokens": n / 2,
                "cacheWriteInputTokens": 0, "outputTokens": 5, "reasoningOutputTokens": 1})
        };
        json!({"total": counts(total), "last": counts(last), "modelContextWindow": window})
    }

    #[test]
    fn totals_become_turns() {
        let mut meter = Meter::default();
        // A conversation that was resumed: only the last request is known.
        let first = meter.read(&usage(1000, 40, json!(258_400)));
        assert_eq!(
            (
                first.spent.input,
                first.spent.cache_read,
                first.spent.output
            ),
            (20, 20, 5)
        );
        assert_eq!(
            first.context,
            Some(ContextUsage {
                used: 45,
                window: Some(258_400),
                auto_compact_at: None,
            })
        );
        let second = meter.read(&usage(1100, 100, json!(258_400)));
        assert_eq!((second.spent.input, second.spent.cache_read), (50, 50));
        assert_eq!(second.context.map(|context| context.used), Some(105));
        // The same report twice counts once, and the gauge does not repeat.
        let again = meter.read(&usage(1100, 100, json!(258_400)));
        assert_eq!(
            again,
            Reading {
                spent: TokenUsage::default(),
                context: None
            }
        );
        // Counting started again from zero.
        let fresh = meter.read(&usage(30, 30, Value::Null));
        assert_eq!((fresh.spent.input, fresh.spent.output), (15, 5));
        assert_eq!(
            fresh.context,
            Some(ContextUsage {
                used: 35,
                window: None,
                auto_compact_at: None,
            })
        );
    }

    #[test]
    fn odd_reports_do_not_panic() {
        let mut meter = Meter::default();
        assert_eq!(meter.read(&Value::Null).spent, TokenUsage::default());
        let odd = json!({"total": {"totalTokens": -4, "cachedInputTokens": 9}, "last": {},
            "modelContextWindow": 0});
        let reading = meter.read(&odd);
        assert_eq!(
            reading.spent.input, 0,
            "cached tokens never exceed the input"
        );
        assert_eq!(reading.spent.cache_read, 9);
    }

    #[test]
    fn limit_windows() {
        let snapshot = json!({
            "limitId": "codex",
            "primary": {"usedPercent": 25, "windowDurationMins": 300, "resetsAt": 1_798_042_200},
            "secondary": {"usedPercent": 120, "windowDurationMins": 10_080},
        });
        let limits = limits(&snapshot, 7);
        assert_eq!(limits.len(), 2);
        assert_eq!(limits[0].label, "5 hours");
        assert!((limits[0].used - 0.25).abs() < 1e-9);
        assert_eq!(limits[0].resets_at, Some(1_798_042_200_000));
        assert_eq!(
            (limits[1].label.as_str(), limits[1].resets_at),
            ("Week", None)
        );
        assert!((limits[1].used - 1.0).abs() < 1e-9, "clamped");
        assert_eq!(limits[0].updated_at, 7);
    }

    #[test]
    fn limit_labels_and_scopes() {
        for (minutes, label) in [
            (60, "1 hour"),
            (90, "90 minutes"),
            (1, "1 minute"),
            (1440, "1 day"),
            (2880, "2 days"),
            (20_160, "2 weeks"),
        ] {
            assert_eq!(duration_label(minutes), label);
        }
        let named = json!({"limitId": "codex_spark", "limitName": "Spark",
            "primary": {"usedPercent": 1, "windowDurationMins": 300}});
        assert_eq!(limits(&named, 0)[0].label, "Spark: 5 hours");
        let unnamed = json!({"limitId": "other", "secondary": {"usedPercent": 1}});
        assert_eq!(limits(&unnamed, 0)[0].label, "other: Secondary");
        assert!(limits(&json!({"primary": {"windowDurationMins": 300}}), 0).is_empty());
        assert!(limits(&Value::Null, 0).is_empty());
        assert!(
            limits(
                &json!({"primary": {"usedPercent": 1, "windowDurationMins": -5}}),
                0
            )[0]
            .label
                == "Primary"
        );
    }

    #[test]
    fn errors_read_well() {
        let error =
            |message: &str, info: Value| json!({"message": message, "codexErrorInfo": info});
        assert!(error_text(&error("401", json!("unauthorized"))).contains("`codex login`"));
        assert!(error_text(&error("", json!("contextWindowExceeded"))).contains("context window"));
        assert_eq!(
            error_text(&error(
                "You've hit your usage limit.",
                json!("usageLimitExceeded")
            )),
            "You've hit your usage limit."
        );
        assert_eq!(
            error_text(&error("", json!("usageLimitExceeded"))),
            "You reached your Codex usage limit."
        );
        assert_eq!(
            error_text(&error(
                "",
                json!({"httpConnectionFailed": {"httpStatusCode": 502}})
            )),
            "Codex failed (httpConnectionFailed)."
        );
        assert_eq!(error_text(&json!({})), "Codex reported an error.");
        assert_eq!(
            error_text(&error("\u{1b}[31mbad\u{1b}[0m ", Value::Null)),
            "bad"
        );
        let detailed = json!({"message": "Bad", "additionalDetails": "x".repeat(900)});
        assert_eq!(error_text(&detailed).chars().count(), 3 + 1 + DETAILS_CHARS);
        let repeated = json!({"message": "Bad thing happened", "additionalDetails": "Bad thing"});
        assert_eq!(error_text(&repeated), "Bad thing happened");
        assert!(is_usage_limit(&error("", json!("usageLimitExceeded"))));
        assert!(!is_usage_limit(&json!({})));
    }
}
