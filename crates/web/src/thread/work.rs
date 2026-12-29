//! The agent at work: one line while it goes on, one line once done, and the calls and
//! thoughts behind it. Styles: `styles/thread.css`.

use super::chat::{Chat, FoldState};
use super::markdown::Markdown;
use super::tool::{Counts, Details};
use super::words::{Deed, done, flat, group_icon, icon, live, summary, thought};
use crate::clock::Timestamp;
use crate::state::thread::Row;
use crate::ui::float::on_resize;
use crate::ui::{Glyph, Icon, ScrollFade};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::*;
use std::sync::Arc;

pub type Rows = RwSignal<Vec<Arc<Row>>>;

pub fn call_of<T>(body: &ItemBody, read: impl FnOnce(&ToolCall) -> T) -> Option<T> {
    match body {
        ItemBody::Tool(call) => Some(read(call)),
        _ => None,
    }
}

/// How a group shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// One line that changes as the work goes on.
    Live,
    /// The only row, as itself.
    Alone,
    /// What was done, in a few words.
    Summary,
}

/// The line of a group that is still growing.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Now {
    icon: Icon,
    label: String,
    /// What the agent thinks meanwhile.
    thought: Option<String>,
}

/// What the live line needs of a row.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Thought(String),
    Call {
        status: ToolStatus,
        /// Over before anyone could read it.
        brief: bool,
        icon: Icon,
        label: String,
    },
}

fn step(row: &Row) -> Step {
    let call = row.body.with(|body| {
        call_of(body, |call| Step::Call {
            status: call.status,
            brief: matches!(call.kind, ToolKind::Read | ToolKind::Search),
            icon: icon(call),
            label: if call.is_running() {
                live(call)
            } else {
                done(call)
            },
        })
    });
    call.unwrap_or_else(|| Step::Thought(row.text.with(|text| thought(text))))
}

/// Between two calls the last one that worked stays, so that the line does not flicker.
fn current(steps: &[Step]) -> Now {
    let mut calls = steps
        .iter()
        .rev()
        .filter(|step| matches!(step, Step::Call { .. }));
    let is_running = |step: &&Step| {
        matches!(
            step,
            Step::Call {
                status: ToolStatus::Running,
                ..
            }
        )
    };
    let lasts = |step: &&Step| is_running(step) && matches!(step, Step::Call { brief: false, .. });
    let last = calls.clone().next();
    let shown = calls
        .clone()
        .find(lasts)
        .or_else(|| calls.find(is_running))
        .or(last);
    let thinking = || (Icon::Brain, t!("Thinking", "Réflexion en cours").to_owned());
    let (icon, label) = match shown {
        Some(Step::Call {
            status: ToolStatus::Running | ToolStatus::Completed,
            icon,
            label,
            ..
        }) => (*icon, label.clone()),
        _ => thinking(),
    };
    let thought = match steps.last() {
        Some(Step::Thought(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    };
    Now {
        icon,
        label,
        thought,
    }
}

fn look(count: usize, live: bool, last: Option<ToolStatus>) -> Look {
    match (live, count) {
        (true, 1) if matches!(last, Some(ToolStatus::Running | ToolStatus::Completed)) => {
            Look::Alone
        }
        (true, _) => Look::Live,
        (false, 1) => Look::Alone,
        (false, _) => Look::Summary,
    }
}

/// Calls in a row, and the thoughts between them.
#[component]
pub fn Work(
    id: String,
    rows: ArcRwSignal<Vec<Arc<Row>>>,
    live: ArcRwSignal<bool>,
) -> impl IntoView {
    let chat = Chat::expect();
    let rows = RwSignal::from(rows);
    let live = RwSignal::from(live);
    let fold = chat.fold(&id, false);
    let look = Memo::new(move |_| {
        rows.with(|rows| {
            let last = rows
                .last()
                .and_then(|row| row.body.with(|body| call_of(body, |call| call.status)));
            look(rows.len(), live.get(), last)
        })
    });
    let id = StoredValue::new(id);
    let line = move || match look.get() {
        Look::Live => view! { <Live rows fold/> }.into_any(),
        Look::Summary => view! { <Summary rows fold/> }.into_any(),
        Look::Alone => rows
            .with(|rows| rows.first().cloned())
            .map(|row| view! { <Line row live/> })
            .into_any(),
    };
    view! {
        {line}
        <Show when=move || look.get() != Look::Alone && fold.open.get()>
            <Group id=id.get_value() rows/>
        </Show>
    }
}

#[component]
fn Live(rows: Rows, fold: FoldState) -> impl IntoView {
    let steps = Memo::new(move |_| {
        let steps: Vec<Step> = rows.with(|rows| rows.iter().map(|row| step(row)).collect());
        current(&steps)
    });
    let thought = Memo::new(move |_| steps.with(|now| now.thought.clone()));
    let line = Memo::new(move |_| steps.with(|now| (now.icon, now.label.clone())));
    view! {
        <button
            type="button" class="work-live"
            aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
        >
            {move || thought.get().filter(|_| !fold.open.get()).map(|text| view! {
                <span class="line line-wraps">
                    <span class="line-icon"><Glyph icon=Icon::Brain/></span>
                    <span class="line-label" dir="auto">{text}</span>
                </span>
            })}
            <span class="line" role="status">
                <span class="line-icon"><Glyph icon=Signal::derive(move || line.get().0)/></span>
                <span class="line-label" dir="auto">
                    <span class="shine" data-text=move || line.get().1>{move || line.get().1}</span>
                </span>
            </span>
        </button>
    }
}

#[component]
fn Summary(rows: Rows, fold: FoldState) -> impl IntoView {
    let deeds = Memo::new(move |_| {
        rows.with(|rows| {
            rows.iter()
                .filter_map(|row| row.body.with(|body| call_of(body, Deed::of)))
                .collect::<Vec<_>>()
        })
    });
    let label = Memo::new(move |_| {
        deeds.with(|deeds| {
            let thoughts = rows.with(Vec::len) - deeds.len();
            summary(deeds, thoughts)
        })
    });
    let failed = Memo::new(move |_| {
        deeds.with(|deeds| {
            deeds
                .last()
                .is_some_and(|deed| deed.status == ToolStatus::Failed)
        })
    });
    let at = rows.with_untracked(|rows| rows.first().map(|row| row.created_at));
    view! {
        <button
            type="button" class="line" class:line-failed=failed
            aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
        >
            <LineIcon icon=Signal::derive(move || deeds.with(|deeds| group_icon(deeds))) failed/>
            <span class="line-label">{label}</span>
            {at.map(|at| view! { <span class="line-end"><Timestamp at/></span> })}
        </button>
    }
}

/// The icon of a line, which also tells that something failed.
#[component]
fn LineIcon(#[prop(into)] icon: Signal<Icon>, #[prop(into)] failed: Signal<bool>) -> impl IntoView {
    view! {
        <span class="line-icon">
            <Glyph icon/>
            <Show when=move || failed.get()><span class="unseen">{t!("Failed: ", "Échec : ")}</span></Show>
        </span>
    }
}

/// Room at the end within which new rows are followed.
const NEAR: i32 = 4;

/// The rows of an open group, in a box of their own when they are many.
#[component]
fn Group(id: String, rows: Rows) -> impl IntoView {
    let memory = Chat::expect().memory();
    let node = NodeRef::<html::Div>::new();
    let inner = NodeRef::<html::Div>::new();
    let left_at = memory.scroll(&id);
    let following = StoredValue::new(left_at.is_none());
    let start = StoredValue::new(left_at);
    let settle = move || {
        let Some(node) = node.try_get_untracked().flatten() else {
            return;
        };
        if let Some(top) = start.try_update_value(Option::take).flatten() {
            node.set_scroll_top(top);
        } else if following.try_get_value() == Some(true) {
            node.set_scroll_top(node.scroll_height());
        }
    };
    on_resize(inner, settle);
    let scrolled = move |_| {
        let Some(node) = node.get_untracked() else {
            return;
        };
        let top = node.scroll_top();
        let at_end = node.scroll_height() - top - node.client_height() <= NEAR;
        following.set_value(at_end);
        memory.set_scroll(&id, (!at_end).then_some(top));
    };
    let never = Signal::stored(false);
    view! {
        <div role="region" aria-label=t!("Tool calls", "Appels d’outils") on:scroll:capture=scrolled>
            <ScrollFade class="work-group" node>
                <div node_ref=inner>
                    <For each=move || rows.get() key=|row| row.id.clone() let:row>
                        <Line row live=never/>
                    </For>
                </div>
            </ScrollFade>
        </div>
    }
}

/// One call or one thought, and what is behind it once pressed.
#[component]
pub fn Line(
    row: Arc<Row>,
    /// The agent is at it, or about to go on after it.
    #[prop(into)]
    live: Signal<bool>,
) -> impl IntoView {
    let is_call = row
        .body
        .with_untracked(|body| matches!(body, ItemBody::Tool(_)));
    if is_call {
        view! { <Call row live/> }.into_any()
    } else {
        view! { <Thought row live/> }.into_any()
    }
}

/// What the line of a call shows.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Head {
    icon: Icon,
    label: String,
    status: ToolStatus,
    changes: (u32, u32),
}

impl Head {
    fn of(call: &ToolCall) -> Self {
        Self {
            icon: icon(call),
            label: if call.is_running() {
                live(call)
            } else {
                done(call)
            },
            status: call.status,
            changes: super::patch::total(&call.changes),
        }
    }
}

#[component]
fn Call(row: Arc<Row>, live: Signal<bool>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let output = RwSignal::from(row.text.clone());
    let head = Memo::new(move |_| body.with(|body| call_of(body, Head::of)));
    let failed = Memo::new(move |_| {
        head.with(|head| {
            head.as_ref()
                .is_some_and(|h| h.status == ToolStatus::Failed)
        })
    });
    let shining = Memo::new(move |_| {
        let running = head.with(|head| {
            head.as_ref()
                .is_some_and(|h| h.status == ToolStatus::Running)
        });
        running || (live.get() && !failed.get())
    });
    let fold = chat.fold(&format!("call {}", row.id), false);
    let glyph = Signal::derive(move || {
        head.with(|head| head.as_ref().map_or(Icon::Wrench, |head| head.icon))
    });
    let label = Memo::new(move |_| {
        head.with(|head| {
            head.as_ref()
                .map(|head| head.label.clone())
                .unwrap_or_default()
        })
    });
    let changes = Memo::new(move |_| head.with(|head| head.as_ref().map_or((0, 0), |h| h.changes)));
    let at = row.created_at;
    let turn = StoredValue::new(row.turn_id.clone());
    view! {
        <button
            type="button" class="line" class:line-failed=failed
            aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
        >
            <LineIcon icon=glyph failed/>
            <span class="line-label" dir="auto">
                <span class:shine=shining data-text=label>{label}</span>
                <Show when=move || changes.with(|(added, removed)| added + removed > 0)>
                    <Counts
                        added=Signal::derive(move || changes.get().0)
                        removed=Signal::derive(move || changes.get().1)
                    />
                </Show>
            </span>
            <LineEnd at fold/>
        </button>
        {move || fold.open.get().then(|| body.get()).and_then(|body| match body {
            ItemBody::Tool(call) => {
                let details = Details { turn: turn.get_value(), call, output };
                Some(view! { <div class="line-details">{details.view()}</div> })
            }
            _ => None,
        })}
    }
}

#[component]
fn LineEnd(at: Millis, fold: FoldState) -> impl IntoView {
    view! {
        <span class="line-end">
            <Timestamp at/>
            <span class="chevron" class:open=move || fold.open.get()><Glyph icon=Icon::ChevronRight/></span>
        </span>
    }
}

#[component]
fn Thought(row: Arc<Row>, live: Signal<bool>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let text = RwSignal::from(row.text.clone());
    let streaming = Memo::new(move |_| body.with(ItemBody::is_open));
    let label = Memo::new(move |_| {
        let about = text.with(|text| thought(text));
        match (about.is_empty(), streaming.get()) {
            (false, _) => about,
            (true, true) => t!("Thinking", "Réflexion en cours").to_owned(),
            (true, false) => t!("Thought", "Réflexion").to_owned(),
        }
    });
    let fold = chat.fold(&format!("call {}", row.id), false);
    let shining = Memo::new(move |_| streaming.get() || live.get());
    view! {
        <button
            type="button" class="line"
            aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
        >
            <LineIcon icon=Icon::Brain failed=false/>
            <span class="line-label" dir="auto">
                <span class="unseen">{t!("Thought: ", "Réflexion : ")}</span>
                <span class:shine=shining data-text=label>{label}</span>
            </span>
            <LineEnd at=row.created_at fold/>
        </button>
        <Show when=move || fold.open.get()>
            <div class="line-details thought"><Markdown text streaming/></div>
        </Show>
    }
}

/// The last line while the agent works and nothing else shows it.
#[component]
pub fn Thinking(
    /// Subagents it waits for.
    agents: ArcRwSignal<usize>,
) -> impl IntoView {
    let chat = Chat::expect();
    let agents = RwSignal::from(agents);
    let label = Memo::new(move |_| {
        let starting = chat.status() == ThreadStatus::Starting;
        waiting(agents.get(), starting.then(|| chat.agent_name()))
    });
    let icon = Signal::derive(move || {
        if agents.get() > 0 {
            Icon::Bot
        } else {
            Icon::Brain
        }
    });
    view! {
        <p class="line" role="status">
            <span class="line-icon"><Glyph icon/></span>
            <span class="line-label"><span class="shine" data-text=label>{label}</span></span>
        </p>
    }
}

fn waiting(agents: usize, starting: Option<String>) -> String {
    match (starting, agents) {
        (Some(agent), _) => t!(
            format!("Starting {}", flat(&agent)),
            format!("Démarrage de {}", flat(&agent))
        ),
        (None, 0) => t!("Thinking", "Réflexion en cours").to_owned(),
        (None, 1) => t!("Waiting on a subagent", "En attente d’un sous-agent").to_owned(),
        (None, n) => t!(
            format!("Waiting on {n} subagents"),
            format!("En attente de {n} sous-agents")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ToolStatus::*;

    fn call(status: ToolStatus, brief: bool, label: &str) -> Step {
        Step::Call {
            status,
            brief,
            icon: Icon::Terminal,
            label: label.into(),
        }
    }

    fn label(steps: &[Step]) -> String {
        current(steps).label
    }

    #[test]
    fn the_live_line_shows_what_lasts() {
        assert_eq!(label(&[]), "Thinking");
        assert_eq!(label(&[call(Running, false, "é")]), "é");
        // A read does not hide the command that goes on.
        let both = [call(Running, false, "build"), call(Running, true, "read")];
        assert_eq!(label(&both), "build");
        let reads = [call(Running, true, "a"), call(Running, true, "b")];
        assert_eq!(label(&reads), "b");
        // Between two calls.
        let between = [call(Running, false, "a"), call(Completed, false, "b")];
        assert_eq!(label(&between), "a");
        assert_eq!(label(&[call(Completed, true, "a")]), "a");
        // Nothing is claimed after a failure.
        assert_eq!(label(&[call(Failed, false, "a")]), "Thinking");
        assert_eq!(
            label(&[call(Completed, false, "a"), call(Failed, false, "b")]),
            "Thinking"
        );
    }

    #[test]
    fn a_thought_shows_until_the_next_call() {
        let thinks = Step::Thought("é".into());
        let now = current(&[call(Completed, false, "a"), thinks.clone()]);
        assert_eq!(
            (now.label.as_str(), now.thought.as_deref()),
            ("a", Some("é"))
        );
        let now = current(&[thinks.clone(), call(Running, false, "a")]);
        assert_eq!(now.thought, None);
        let now = current(std::slice::from_ref(&thinks));
        assert_eq!((now.label.as_str(), now.icon), ("Thinking", Icon::Brain));
        assert_eq!(current(&[Step::Thought(String::new())]).thought, None);
    }

    #[test]
    fn a_lone_call_shows_as_itself() {
        assert_eq!(look(1, false, Some(Failed)), Look::Alone);
        assert_eq!(look(1, true, Some(Running)), Look::Alone);
        assert_eq!(look(1, true, Some(Completed)), Look::Alone);
        // The line says that the agent goes on.
        assert_eq!(look(1, true, Some(Failed)), Look::Live);
        assert_eq!(look(1, true, None), Look::Live);
        assert_eq!(look(2, true, Some(Running)), Look::Live);
        assert_eq!(look(2, false, Some(Running)), Look::Summary);
    }

    #[test]
    fn waiting_says_for_whom() {
        assert_eq!(waiting(0, None), "Thinking");
        assert_eq!(waiting(1, None), "Waiting on a subagent");
        assert_eq!(waiting(2, None), "Waiting on 2 subagents");
        assert_eq!(waiting(0, Some("Codex".into())), "Starting Codex");
    }
}
