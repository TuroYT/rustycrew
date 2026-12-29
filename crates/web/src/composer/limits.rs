//! What is left of the plan of the agent, over the composer. Styles: `styles/composer.css`.

use super::banner::Banner;
use crate::app::use_app;
use crate::clock;
use crate::ui::Icon;
use crate::usage::data::{LimitState, limit_state, percent};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::UsageGet;
use rustycrew_proto::{AgentId, AgentInfo, LimitWindow, Millis, UsageBucket};

/// Used share from which a bar warns.
const TIGHT: u32 = 80;

/// One line of the banner.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Line {
    label: String,
    /// `12% left` or `88% used`.
    figure: String,
    /// How much of the bar is filled, and its tone.
    fill: u32,
    tone: &'static str,
    resets: Option<String>,
}

/// `40m`, `3h 5m`, `2d 4h`: the two largest units.
fn resets_in(millis: i64) -> String {
    let minutes = (millis / 60_000).max(1);
    let (hours, days) = (minutes / 60, minutes / 1440);
    match (days, hours) {
        (0, 0) => t!(format!("{minutes}m"), format!("{minutes} min")),
        (0, _) => t!(
            format!("{hours}h {}m", minutes % 60),
            format!("{hours} h {} min", minutes % 60)
        ),
        _ => t!(
            format!("{days}d {}h", hours % 24),
            format!("{days} j {} h", hours % 24)
        ),
    }
}

fn line(window: &LimitWindow, now: Millis, show_used: bool) -> Line {
    let used = match limit_state(window.resets_at, now) {
        LimitState::Reported => percent(window.used),
        // It ended since the report: nothing of the new one is used as far as we know.
        LimitState::Reset => 0,
    };
    let left = 100 - used;
    Line {
        label: window.label.clone(),
        figure: if show_used {
            t!(format!("{used}% used"), format!("{used} % utilisés"))
        } else {
            t!(format!("{left}% left"), format!("{left} % restants"))
        },
        fill: if show_used { used } else { left },
        tone: match used {
            100.. => "limit-out",
            TIGHT.. => "limit-tight",
            _ => "",
        },
        resets: window.resets_at.filter(|at| *at > now).map(|at| {
            t!(
                format!("resets in {}", resets_in(at - now)),
                format!("réinitialisation dans {}", resets_in(at - now))
            )
        }),
    }
}

/// Where the lines of the banner stand.
#[derive(Clone, Debug, PartialEq)]
enum Report {
    Loading,
    Ready(Vec<LimitWindow>),
    Failed(String),
}

/// The limits of one agent, read once when it opens.
#[component]
pub fn LimitsBanner(agent: Memo<Option<AgentInfo>>, on_dismiss: Callback<()>) -> impl IntoView {
    let app = use_app();
    let report = RwSignal::new(Report::Loading);
    let id = Memo::new(move |_| agent.with(|agent| agent.as_ref().map(|agent| agent.id.clone())));
    let reply = app.net.call(UsageGet {
        // Only the limits are wanted, and they come whatever the period.
        since: clock::now(),
        utc_offset_minutes: 0,
        bucket: UsageBucket::Day,
    });
    spawn_local(async move {
        let _ = report.try_set(match reply.await {
            Ok(usage) => Report::Ready(usage.limits),
            Err(error) => Report::Failed(error.message),
        });
    });
    let about = move || agent.with(|agent| agent.as_ref().map(|agent| agent.name.clone()));
    let of = |limits: &[LimitWindow], id: Option<&AgentId>| -> Vec<LimitWindow> {
        let own = limits.iter().filter(|limit| Some(&limit.agent) == id);
        own.cloned().collect()
    };
    let more = move || {
        match report.get() {
        Report::Loading => None,
        Report::Failed(why) => Some(
            view! { <p class="limits-note">{t!(format!("They could not be read: {why}"), format!("Impossible de les lire : {why}"))}</p> }
                .into_any(),
        ),
        Report::Ready(limits) => {
            let limits = id.with(|id| of(&limits, id.as_ref()));
            if limits.is_empty() {
                let note = t!("This agent has not reported any limit yet. It does when it works.", "Cet agent n’a encore indiqué aucune limite. Il le fait en travaillant.");
                return Some(view! { <p class="limits-note">{note}</p> }.into_any());
            }
            let show_used = app.prefs.with(|prefs| prefs.usage_show_used);
            let now = app.clock.now.get();
            let lines = limits.iter().map(|window| line(window, now, show_used));
            let rows = lines.map(|line| view! {
                <li>
                    <span class="limit-label">{line.label.clone()}</span>
                    <span
                        class=format!("limit-bar {}", line.tone) role="meter" aria-label=line.label
                        aria-valuemin="0" aria-valuemax="100" aria-valuenow=line.fill.to_string()
                        aria-valuetext=line.figure.clone()
                    >
                        <span style:width=format!("{}%", line.fill)></span>
                    </span>
                    <span class="limit-figure">{line.figure}</span>
                    <span class="limit-resets">{line.resets}</span>
                </li>
            });
            Some(view! { <ul class="limits">{rows.collect_view()}</ul> }.into_any())
        }
    }
    };
    view! {
        <Banner
            icon=Icon::Gauge title={t!("Usage limits", "Limites d’utilisation")} about=Signal::derive(about)
            dismiss=(t!("Dismiss usage limits", "Fermer les limites d’utilisation"), on_dismiss) more
        />
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;

    fn window(used: f64, resets_at: Option<Millis>) -> LimitWindow {
        LimitWindow {
            agent: "claude".into(),
            label: "5 hours".into(),
            used,
            resets_at,
            updated_at: 0,
            window_ms: None,
        }
    }

    #[test]
    fn the_time_left_shows_its_two_largest_units() {
        for (millis, said) in [
            (0, "1m"),
            (59 * MINUTE, "59m"),
            (60 * MINUTE, "1h 0m"),
            (1439 * MINUTE, "23h 59m"),
            (1440 * MINUTE, "1d 0h"),
            (52 * 60 * MINUTE, "2d 4h"),
        ] {
            assert_eq!(resets_in(millis), said);
        }
    }

    #[test]
    fn a_line_tells_what_is_left_or_used() {
        let left = line(&window(0.25, Some(90 * MINUTE)), 0, false);
        assert_eq!((left.figure.as_str(), left.fill), ("75% left", 75));
        assert_eq!(left.resets.as_deref(), Some("resets in 1h 30m"));
        let used = line(&window(0.25, None), 0, true);
        assert_eq!((used.figure.as_str(), used.fill), ("25% used", 25));
        assert_eq!(used.resets, None);
    }

    #[test]
    fn the_tone_follows_the_share_used() {
        let tone = |used| line(&window(used, None), 0, false).tone;
        assert_eq!(tone(0.79), "");
        assert_eq!(tone(0.8), "limit-tight");
        assert_eq!(tone(1.0), "limit-out");
        assert_eq!(tone(7.0), "limit-out");
    }

    #[test]
    fn a_window_that_ended_is_whole_again() {
        let ended = line(&window(1.0, Some(10)), 10, false);
        assert_eq!((ended.figure.as_str(), ended.resets), ("100% left", None));
    }
}
