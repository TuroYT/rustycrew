//! How full the context of the conversation is.

use leptos::prelude::*;
use rustycrew_proto::ContextUsage;

/// From this share on, the meter warns that the agent will soon have to forget.
const NEARLY_FULL: u8 = 90;

/// Used share of the window, 0 to 100. `None` when the window is unknown or empty.
pub fn percent(used: u64, window: Option<u64>) -> Option<u8> {
    let window = window.filter(|window| *window > 0)?;
    let share = u128::from(used) * 100 / u128::from(window);
    Some(u8::try_from(share.min(100)).unwrap_or(100))
}

/// `850`, `12.3k`, `120k`, `1.5M`: three figures at most.
pub fn compact(tokens: u64) -> String {
    let value = tokens as f64;
    match tokens {
        0..=999 => tokens.to_string(),
        1_000..=999_499 => short(value / 1_000.0, "k"),
        _ => short(value / 1_000_000.0, "M"),
    }
}

fn short(value: f64, unit: &str) -> String {
    if value < 9.95 {
        format!("{value:.1}{unit}")
    } else {
        format!("{value:.0}{unit}")
    }
}

/// The words for the tooltip and screen readers.
pub fn describe(used: u64, window: Option<u64>) -> String {
    match percent(used, window) {
        Some(share) => {
            let window = window.unwrap_or_default();
            let tail = if share >= NEARLY_FULL {
                " The agent will soon summarise earlier messages to make room."
            } else {
                ""
            };
            format!(
                "Context: {share}% used, {} of {} tokens.{tail}",
                compact(used),
                compact(window)
            )
        }
        None => format!("Context: {} tokens used.", compact(used)),
    }
}

/// A small ring and the share used. Absent until the agent has reported something.
#[component]
pub fn Meter(
    #[prop(into)] usage: Signal<Option<ContextUsage>>,
    /// Window of the model, when the usage does not say.
    #[prop(into)]
    fallback_window: Signal<Option<u64>>,
) -> impl IntoView {
    move || {
        let usage = usage.get().filter(|usage| usage.used > 0)?;
        let window = usage.window.or(fallback_window.get());
        let share = percent(usage.used, window);
        let text = describe(usage.used, window);
        let fill = f64::from(share.unwrap_or(0)) / 100.0;
        let full = share.is_some_and(|share| share >= NEARLY_FULL);
        Some(view! {
            <span
                class="meter" class:meter-full=full role="meter" tabindex="0"
                aria-label="Context used"
                aria-valuemin="0" aria-valuemax="100"
                aria-valuenow=share.map(|share| share.to_string())
                aria-valuetext=text.clone()
                data-tip=text
            >
                <svg class="meter-ring" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
                    <circle class="meter-track" cx="8" cy="8" r="6" pathLength="1"/>
                    <circle class="meter-fill" cx="8" cy="8" r="6" pathLength="1"
                        stroke-dasharray=format!("{fill} 1")/>
                </svg>
                <span class="meter-text">
                    {match share {
                        Some(share) => format!("{share}%"),
                        None => compact(usage.used),
                    }}
                </span>
            </span>
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_share_is_clamped_and_needs_a_window() {
        assert_eq!(percent(0, Some(200_000)), Some(0));
        assert_eq!(percent(100_000, Some(200_000)), Some(50));
        assert_eq!(percent(199_999, Some(200_000)), Some(99));
        assert_eq!(percent(200_000, Some(200_000)), Some(100));
        assert_eq!(percent(900_000, Some(200_000)), Some(100));
        assert_eq!(percent(5, Some(0)), None);
        assert_eq!(percent(5, None), None);
        assert_eq!(percent(u64::MAX, Some(1)), Some(100));
    }

    #[test]
    fn token_counts_stay_short() {
        for (tokens, shown) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1.0k"),
            (1_234, "1.2k"),
            (9_940, "9.9k"),
            (9_950, "10k"),
            (120_000, "120k"),
            (999_499, "999k"),
            (999_500, "1.0M"),
            (1_500_000, "1.5M"),
            (25_000_000, "25M"),
        ] {
            assert_eq!(compact(tokens), shown, "{tokens}");
        }
    }

    #[test]
    fn the_description_warns_only_near_the_end() {
        assert_eq!(
            describe(50_000, Some(200_000)),
            "Context: 25% used, 50k of 200k tokens."
        );
        assert!(describe(180_000, Some(200_000)).contains("summarise"));
        assert!(!describe(179_999, Some(200_000)).contains("summarise"));
        assert_eq!(describe(1_200, None), "Context: 1.2k tokens used.");
    }
}
