//! What the agent does and what it has left: its tasks, its plan, its context.

use crate::app::use_app;
use crate::clock::{now, until};
use crate::composer::meter::{compact, describe, percent};
use crate::thread::rows::{current, steps_view};
use crate::ui::{AgentLogo, Glyph, Icon};
use crate::usage::data::{LimitState, limit_state, percent as share};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::UsageGet;
use rustycrew_proto::*;

#[component]
pub fn Tasks(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    let rows = RwSignal::from(app.open.open(&id.get_value()).rows);
    let steps = Memo::new(move |_| {
        let latest = rows.with(|rows| {
            let is_todo = |body: &ItemBody| matches!(body, ItemBody::Todo { .. });
            let mut own = rows.iter().rev().filter(|row| row.parent_id.is_none());
            own.find(|row| row.body.with_untracked(is_todo)).cloned()
        });
        latest.map_or_else(Vec::new, |row| {
            row.body.with(|body| match body {
                ItemBody::Todo { steps } => steps.clone(),
                _ => Vec::new(),
            })
        })
    });
    let open = RwSignal::new(false);
    let done = move || {
        steps.with(|steps| {
            let done = steps.iter().filter(|step| step.status == StepStatus::Done);
            (done.count(), steps.len())
        })
    };
    let shown = move || {
        steps.with(|steps| match open.get() {
            true => steps.clone(),
            false => current(steps).cloned().into_iter().collect(),
        })
    };
    view! {
        <Show when=move || !steps.with(Vec::is_empty)>
            <button
                type="button" class="details-heading details-toggle"
                aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|open| *open = !*open)
            >
                "Tasks"
                <span class="details-end" class:all-done=move || { let (done, all) = done(); done == all }>
                    {move || { let (done, all) = done(); format!("{done}/{all}") }}
                </span>
                <span class="chevron" class:open=open><Glyph icon=Icon::ChevronRight/></span>
            </button>
            <div class="details-tasks">
                {move || {
                    let shown = shown();
                    if shown.is_empty() {
                        view! { <p>"All done"</p> }.into_any()
                    } else {
                        steps_view(shown).into_any()
                    }
                }}
            </div>
        </Show>
    }
}

/// The tone of what is left, in percent.
fn tone(left: u32, is_ahead: bool) -> &'static str {
    match left {
        0..=10 => "meter-error",
        11..=20 => "meter-warning",
        _ if is_ahead => "meter-warning",
        _ => "",
    }
}

/// How much of a window is behind, in percent.
fn elapsed(window: &LimitWindow, now: Millis) -> Option<u32> {
    let length = window.window_ms.filter(|length| *length > 0)?;
    let left = (window.resets_at? - now).clamp(0, length);
    Some(((length - left) * 100 / length) as u32)
}

/// One window of the plan of an agent.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Limit {
    label: String,
    left: u32,
    elapsed: Option<u32>,
    /// At this rate it will not last until the reset.
    is_ahead: bool,
    resets: Option<String>,
}

impl Limit {
    fn of(window: &LimitWindow, now: Millis) -> Self {
        let used = match limit_state(window.resets_at, now) {
            LimitState::Reported => share(window.used),
            // It ended since the report.
            LimitState::Reset => 0,
        };
        let elapsed = elapsed(window, now);
        Self {
            label: window.label.clone(),
            left: 100 - used,
            // Not on the first few percent, which say nothing.
            is_ahead: elapsed.is_some_and(|elapsed| used > elapsed && used >= 20),
            elapsed,
            resets: window
                .resets_at
                .filter(|at| *at > now)
                .map(|at| format!("Resets {}", until(now, at))),
        }
    }
}

/// The one to show alone: the longest window, whose end hurts the most, unless another is
/// nearly out.
fn main_limit(limits: &[Limit]) -> Option<&Limit> {
    limits
        .iter()
        .filter(|limit| limit.left <= 10)
        .min_by_key(|limit| limit.left)
        .or_else(|| limits.last())
}

#[component]
pub fn Usage(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    // Read again when a turn ends.
    let asked = Memo::new(move |_| {
        let thread = id.with_value(|id| app.shell.thread(id))?;
        Some((thread.config.agent, thread.last_turn_ended_at))
    });
    let agent = Signal::derive(move || asked.get().and_then(|(agent, _)| app.shell.agent(&agent)));
    let limits = RwSignal::new(Vec::<Limit>::new());
    Effect::new(move || {
        let Some((agent, _)) = asked.get() else {
            return;
        };
        let reply = app.net.call(UsageGet {
            // Only the limits are wanted, and they come whatever the period.
            since: now(),
            utc_offset_minutes: 0,
            bucket: UsageBucket::Day,
        });
        spawn_local(async move {
            // Without an answer there is nothing to show.
            if let Ok(usage) = reply.await {
                let own = usage.limits.iter().filter(|window| window.agent == agent);
                let own = own.map(|window| Limit::of(window, now())).collect();
                limits.try_set(own);
            }
        });
    });
    let open = RwSignal::new(false);
    let main = Memo::new(move |_| limits.with(|limits| main_limit(limits).cloned()));
    view! {
        <Show when=move || main.with(Option::is_some)>
            <button
                type="button" class="details-row"
                aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|open| *open = !*open)
            >
                <AgentLogo agent/>
                <span class="truncate">{move || agent.get().map(|agent| agent.name)}</span>
                {move || main.get().map(|limit| view! {
                    <span class=format!("details-end {}", tone(limit.left, limit.is_ahead))>
                        {limit.is_ahead.then(|| view! { <Glyph icon=Icon::TrendingUp/> })}
                        {format!("{}%", limit.left)}
                    </span>
                })}
                <span class="chevron" class:open=open><Glyph icon=Icon::ChevronRight/></span>
            </button>
            <Show when=move || open.get()>
                <ul class="details-limits">
                    {move || limits.get().into_iter().map(chip).collect_view()}
                </ul>
            </Show>
        </Show>
    }
}

fn chip(limit: Limit) -> impl IntoView {
    let mut tip = format!("{}: {}% left", limit.label, limit.left);
    if let Some(resets) = &limit.resets {
        tip.push_str(&format!("\n{resets}"));
    }
    if limit.is_ahead {
        tip.push_str("\nUsed faster than time passes");
    }
    view! {
        <li
            class=format!("details-limit {}", tone(limit.left, limit.is_ahead))
            style=format!("--fill: {}%", 100 - limit.left) data-tip=tip
        >
            {limit.elapsed.map(|elapsed| view! {
                <i class="details-tick" style=format!("left: {elapsed}%")></i>
            })}
            <span class="truncate">{limit.label}</span>
            <span class="details-end">{format!("{}%", limit.left)}</span>
        </li>
    }
}

#[component]
pub fn Context(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    let usage = Memo::new(move |_| {
        let thread = id.with_value(|id| app.shell.thread(id))?;
        let usage = thread.context.filter(|usage| usage.used > 0)?;
        let model = || {
            let agent = app.shell.agent(&thread.config.agent)?;
            let mut models = agent.models.into_iter();
            models
                .find(|model| Some(&model.id) == thread.config.model.as_ref())?
                .context_window
        };
        let window = usage.window.or_else(model);
        Some((usage, window))
    });
    move || {
        usage.get().map(|(usage, window)| {
            let share = percent(usage.used, window);
            let tone = match share {
                Some(90..) => "meter-error",
                Some(80..) => "meter-warning",
                _ => "",
            };
            let text = match window {
                Some(window) => format!("{} / {}", compact(usage.used), compact(window)),
                None => compact(usage.used),
            };
            let tick = usage.auto_compact_at.and_then(|at| percent(at, window));
            view! {
                <div class=format!("details-row details-context {tone}") data-tip=describe(usage.used, window)>
                    <span>"Context"</span>
                    <span class="details-bar" style=format!("--fill: {}%", share.unwrap_or(0))>
                        {tick.map(|at| view! { <i class="details-tick" style=format!("left: {at}%")></i> })}
                    </span>
                    <span class="details-end">{text}</span>
                </div>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(
        label: &str,
        used: f64,
        resets_at: Option<Millis>,
        length: Option<i64>,
    ) -> LimitWindow {
        LimitWindow {
            agent: "a".into(),
            label: label.into(),
            used,
            resets_at,
            updated_at: 0,
            window_ms: length,
        }
    }

    #[test]
    fn a_window_tells_whether_it_will_last() {
        let half = Limit::of(&window("Week", 0.6, Some(150), Some(100)), 100);
        assert_eq!(
            (half.left, half.elapsed, half.is_ahead),
            (40, Some(50), true)
        );
        let slow = Limit::of(&window("Week", 0.5, Some(150), Some(100)), 100);
        assert!(!slow.is_ahead);
        // Reset since the report.
        let over = Limit::of(&window("Week", 1.0, Some(100), Some(100)), 100);
        assert_eq!((over.left, over.is_ahead, over.resets), (100, false, None));
        // A clock that is late, a length of nothing.
        assert_eq!(elapsed(&window("a", 0.0, Some(900), Some(100)), 0), Some(0));
        assert_eq!(elapsed(&window("a", 0.0, Some(900), Some(0)), 0), None);
        assert_eq!(elapsed(&window("a", 0.0, None, Some(100)), 0), None);
    }

    #[test]
    fn the_window_that_is_nearly_out_shows_first() {
        let limit = |label: &str, used| Limit::of(&window(label, used, None, None), 0);
        assert_eq!(main_limit(&[]), None);
        let calm = [limit("5 hours", 0.2), limit("Week", 0.4)];
        assert_eq!(
            main_limit(&calm).map(|limit| limit.label.as_str()),
            Some("Week")
        );
        let tight = [limit("5 hours", 0.9), limit("Week", 0.4)];
        assert_eq!(
            main_limit(&tight).map(|limit| limit.label.as_str()),
            Some("5 hours")
        );
    }

    #[test]
    fn what_is_left_has_a_tone() {
        assert_eq!(tone(10, false), "meter-error");
        assert_eq!(tone(11, false), "meter-warning");
        assert_eq!(tone(20, false), "meter-warning");
        assert_eq!(tone(21, false), "");
        assert_eq!(tone(80, true), "meter-warning");
    }
}
