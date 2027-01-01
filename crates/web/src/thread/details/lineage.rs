//! The threads around this one: the one it comes from, those it started, and the scheduled
//! tasks that write to it.

use crate::app::use_app;
use crate::clock::{Elapsed, now, until};
use crate::router::{Route, Section};
use crate::state::sidebar::Label;
use crate::ui::{AgentLogo, Glyph, Icon};
use leptos::prelude::*;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::*;

/// Shown before "Show more".
const FIRST: usize = 6;

/// How a thread is related to the one on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tie {
    Parent,
    Child,
    Fork,
}

/// A related thread.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Relative {
    tie: Tie,
    id: ThreadId,
    title: String,
    agent: AgentId,
    label: Option<Label>,
    since: Option<Millis>,
    /// Put away: listed apart.
    is_past: bool,
    active_at: Millis,
}

impl Relative {
    fn of(thread: &Thread, tie: Tie) -> Self {
        let label = Label::of(thread);
        Self {
            tie,
            id: thread.id.clone(),
            title: thread.title.clone(),
            agent: thread.config.agent.clone(),
            since: label
                .filter(|label| label.is_timed())
                .and(thread.turn_started_at),
            label,
            is_past: tie != Tie::Parent
                && (thread.archived_at.is_some() || thread.settled_at.is_some()),
            active_at: thread.last_activity_at,
        }
    }

    /// A row is drawn again when what it says changes.
    fn key(&self) -> (ThreadId, String, Option<&'static str>, Option<Millis>) {
        let label = self.label.map(Label::text);
        (self.id.clone(), self.title.clone(), label, self.since)
    }

    fn is_working(&self) -> bool {
        self.since.is_some()
    }
}

/// The parent, then those at work, then the latest.
fn sort(relatives: &mut [Relative]) {
    relatives.sort_by(|a, b| {
        let rank = |of: &Relative| (of.tie != Tie::Parent, !of.is_working());
        rank(a)
            .cmp(&rank(b))
            .then(b.active_at.cmp(&a.active_at))
            .then(a.id.cmp(&b.id))
    });
}

fn heading(running: usize) -> String {
    match running {
        0 => t!("Lineage", "Filiation").to_owned(),
        _ => tf!(
            "Lineage · {running} running",
            "Filiation · {running} en cours"
        ),
    }
}

#[component]
pub fn Lineage(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    let relatives = Memo::new(move |_| {
        let own = id.get_value();
        let mut found = Vec::new();
        let origin = app.shell.thread(&own).and_then(|thread| thread.origin);
        if let Some(parent) = origin.and_then(|origin| app.shell.thread(&origin.thread_id?)) {
            found.push(Relative::of(&parent, Tie::Parent));
        }
        app.shell.threads.with(|threads| {
            for thread in threads.values() {
                // Where a thread comes from never changes: only the related ones are followed.
                let tie = thread.with_untracked(|thread| {
                    let origin = thread.origin.as_ref()?;
                    if origin.thread_id.as_ref() != Some(&own) {
                        return None;
                    }
                    Some(match origin.kind {
                        OriginKind::Fork => Tie::Fork,
                        OriginKind::Delegate | OriginKind::Schedule => Tie::Child,
                        // Those beside it have a list of their own.
                        OriginKind::Side | OriginKind::Unknown => return None,
                    })
                });
                if let Some(tie) = tie {
                    found.push(thread.with(|thread| Relative::of(thread, tie)));
                }
            }
        });
        sort(&mut found);
        found
    });
    let all = RwSignal::new(false);
    let past_open = RwSignal::new(false);
    let split = move |past: bool| {
        relatives.with(|relatives| {
            let of = relatives.iter().filter(|relative| relative.is_past == past);
            of.cloned().collect::<Vec<_>>()
        })
    };
    let current = Memo::new(move |_| split(false));
    let past = Memo::new(move |_| split(true));
    let hidden = Memo::new(move |_| match all.get() {
        true => 0,
        false => current.with(Vec::len).saturating_sub(FIRST),
    });
    let shown = move || {
        let mut shown = current.get();
        shown.truncate(shown.len() - hidden.get().min(shown.len()));
        shown
    };
    let running =
        move || relatives.with(|relatives| relatives.iter().filter(|r| r.is_working()).count());
    let row = |relative: Relative| view! { <Row relative/> };
    view! {
        <Show when=move || !relatives.with(Vec::is_empty)>
            <h3 class="details-heading">{move || heading(running())}</h3>
            <ul class="details-list">
                <For each=shown key=Relative::key children=row/>
            </ul>
            <Show when=move || { hidden.get() > 0 }>
                <button type="button" class="details-row details-fold" on:click=move |_| all.set(true)>
                    {move || tf!("Show {} more", "Afficher {} de plus", hidden.get())}
                </button>
            </Show>
            <Show when=move || !past.with(Vec::is_empty)>
                <button
                    type="button" class="details-row details-fold"
                    aria-expanded=move || past_open.get().to_string()
                    on:click=move |_| past_open.update(|open| *open = !*open)
                >
                    {t!("Previous agents", "Agents précédents")}
                    <span class="details-end">{move || past.with(Vec::len)}</span>
                    <span class="chevron" class:open=past_open><Glyph icon=Icon::ChevronRight/></span>
                </button>
                <Show when=move || past_open.get()>
                    <ul class="details-list">
                        <For each=move || past.get() key=Relative::key children=row/>
                    </ul>
                </Show>
            </Show>
        </Show>
    }
}

#[component]
fn Row(relative: Relative) -> impl IntoView {
    let app = use_app();
    let Relative {
        tie,
        id,
        title,
        agent,
        label,
        since,
        ..
    } = relative;
    let mark = match tie {
        Tie::Parent => view! { <Glyph icon=Icon::CornerLeftUp/> }.into_any(),
        Tie::Fork => view! { <Glyph icon=Icon::GitFork/> }.into_any(),
        Tie::Child => {
            view! { <AgentLogo agent=Signal::derive(move || app.shell.agent(&agent))/> }.into_any()
        }
    };
    let tie = match tie {
        Tie::Parent => t!("Parent: ", "Parent : "),
        Tie::Fork => t!("Fork: ", "Fork : "),
        Tie::Child => t!("Subagent: ", "Sous-agent : "),
    };
    let state = match (since, label) {
        (Some(start), _) => view! { <Elapsed start/> }.into_any(),
        (None, Some(label)) => label.text().into_any(),
        (None, None) => ().into_any(),
    };
    let class = match label {
        Some(Label::Approval | Label::Input) => "details-end needs-you",
        Some(Label::Failed) => "details-end failed",
        Some(Label::Limited) => "details-end limited",
        _ => "details-end",
    };
    view! {
        <li>
            <button
                type="button" class="details-row"
                on:click=move |_| app.router.go(Route::Thread(id.clone()))
            >
                {mark}
                <span class="unseen">{tie}</span>
                <span class="truncate" dir="auto">{title}</span>
                <span class=class>{state}</span>
            </button>
        </li>
    }
}

/// When a schedule runs next.
fn next_run(schedule: &Schedule, now: Millis) -> String {
    match (schedule.spec.enabled, schedule.next_run_at) {
        (false, _) => t!("Paused", "En pause").to_owned(),
        (true, Some(at)) => until(now, at),
        (true, None) => common::DONE.get().to_owned(),
    }
}

fn is_of(schedule: &Schedule, id: &ThreadId) -> bool {
    matches!(&schedule.spec.target, ScheduleTarget::Thread { thread_id } if thread_id == id)
        || schedule.last_thread_id.as_ref() == Some(id)
}

#[component]
pub fn Automations(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    let schedules = Memo::new(move |_| {
        app.shell.schedules.with(|schedules| {
            let of = schedules
                .iter()
                .filter(|known| id.with_value(|id| is_of(known, id)));
            of.cloned().collect::<Vec<_>>()
        })
    });
    let open = move |_| app.router.go(Route::Settings(Section::ScheduledTasks));
    let row = move |schedule: Schedule| {
        let when = next_run(&schedule, now());
        view! {
            <li>
                <button type="button" class="details-row" data-tip=schedule.spec.prompt.clone() on:click=open>
                    <Glyph icon=Icon::CalendarClock/>
                    <span class="truncate" dir="auto">{schedule.spec.name}</span>
                    <span class="details-end">{when}</span>
                </button>
            </li>
        }
    };
    view! {
        <Show when=move || !schedules.with(Vec::is_empty)>
            <h3 class="details-heading">{t!("Scheduled tasks", "Tâches planifiées")}</h3>
            <ul class="details-list">
                <For each=move || schedules.get() key=|schedule| schedule.id.clone() children=row/>
            </ul>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::thread;

    fn relative(id: &str, tie: Tie, change: impl FnOnce(&mut Thread)) -> Relative {
        let mut thread = thread(id, "p");
        change(&mut thread);
        Relative::of(&thread, tie)
    }

    #[test]
    fn the_parent_then_those_at_work_then_the_latest() {
        let mut found = [
            relative("old", Tie::Child, |thread| thread.last_activity_at = 1),
            relative("new", Tie::Fork, |thread| thread.last_activity_at = 9),
            relative("busy", Tie::Child, |thread| {
                thread.last_activity_at = 0;
                thread.status = ThreadStatus::Running;
                thread.turn_started_at = Some(0);
            }),
            relative("parent", Tie::Parent, |thread| {
                thread.last_activity_at = 0;
                thread.settled_at = Some(1);
            }),
        ];
        sort(&mut found);
        let ids: Vec<&str> = found.iter().map(|relative| relative.id.as_str()).collect();
        assert_eq!(ids, ["parent", "busy", "new", "old"]);
        assert!(found.iter().all(|relative| !relative.is_past));
        assert!(relative("a", Tie::Child, |thread| thread.settled_at = Some(1)).is_past);
        sort(&mut []);
    }

    #[test]
    fn the_heading_counts_those_at_work() {
        assert_eq!(heading(0), "Lineage");
        assert_eq!(heading(2), "Lineage · 2 running");
    }
}
