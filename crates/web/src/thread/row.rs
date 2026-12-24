//! The rows of a conversation that are not tool calls. Styles: `styles/thread.css`.

use super::chat::{Block, Chat};
use super::export::answered;
use super::groups::Kind;
use super::markdown::Markdown;
use super::message::Said;
use super::tool::Work;
use super::turn::TurnEnd;
use crate::state::thread::Row;
use crate::ui::{Glyph, Icon, IconButton, copy};
use leptos::prelude::*;
use rustycrew_proto::*;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Rows of a subagent nest their own blocks, hence the erased type.
pub fn block_view(block: Block) -> AnyView {
    match block {
        Block::Row(row) => row_view(row),
        Block::Work { id, rows, .. } => view! { <Work id rows/> }.into_any(),
        Block::TurnEnd { turn, .. } => view! { <TurnEnd turn/> }.into_any(),
    }
}

/// What a row is never changes, its content does.
fn row_view(row: Arc<Row>) -> AnyView {
    let body = RwSignal::from(row.body.clone());
    match body.with_untracked(Kind::of) {
        Kind::User => (move || match body.get() {
            ItemBody::User {
                text,
                attachments,
                comments,
                state,
            } => {
                let steered = state.is_steer();
                let id = row.id.to_string();
                Some(view! { <Said id text attachments comments steered/> })
            }
            _ => None,
        })
        .into_any(),
        Kind::Assistant => view! { <Answer row/> }.into_any(),
        Kind::Reasoning => view! { <div class="item"><Reasoning row/></div> }.into_any(),
        // Tool calls always come in groups.
        Kind::Tool(_) => {
            view! { <Work id=row.id.clone() rows=ArcRwSignal::new(vec![row])/> }.into_any()
        }
        Kind::Todo => view! { <Todo row/> }.into_any(),
        Kind::Plan => view! { <Plan row/> }.into_any(),
        Kind::Notice => (move || match body.get() {
            ItemBody::Notice { level, text } => Some(notice(level, text)),
            _ => None,
        })
        .into_any(),
        Kind::Answered => (move || match body.get() {
            ItemBody::Answered { questions, answers } => Some(given(questions, answers)),
            _ => None,
        })
        .into_any(),
        Kind::Setup => (move || match body.get() {
            ItemBody::Setup { steps, .. } => Some(setup(steps)),
            _ => None,
        })
        .into_any(),
        Kind::Compacted => view! {
            <p class="item divider">"Earlier messages were summarised to make room"</p>
        }
        .into_any(),
    }
}

fn is_streaming(body: &ItemBody) -> bool {
    matches!(
        body,
        ItemBody::Assistant {
            streaming: true,
            ..
        } | ItemBody::Reasoning {
            streaming: true,
            ..
        }
    )
}

#[component]
fn Answer(row: Arc<Row>) -> impl IntoView {
    let body = RwSignal::from(row.body.clone());
    let text = RwSignal::from(row.text.clone());
    let streaming = Memo::new(move |_| body.with(is_streaming));
    view! { <article class="item answer"><Markdown text streaming/></article> }
}

/// The thoughts of the agent, folded to one word.
#[component]
pub fn Reasoning(row: Arc<Row>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let text = RwSignal::from(row.text.clone());
    let streaming = Memo::new(move |_| body.with(is_streaming));
    let empty = Memo::new(move |_| text.with(|text| text.trim().is_empty()));
    let fold = chat.fold(format!("reasoning {}", row.id), false);
    view! {
        <Show when=move || streaming.get() || !empty.get()>
            <div class="reasoning">
                <button
                    type="button" class="line" disabled=empty
                    aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
                >
                    <Glyph icon=Signal::derive(move || if fold.open.get() { Icon::ChevronDown } else { Icon::ChevronRight })/>
                    <span class="line-title">{move || if streaming.get() { "Thinking" } else { "Thought" }}</span>
                </button>
                <Show when=move || fold.open.get() && !empty.get()>
                    <div class="details"><Markdown text streaming/></div>
                </Show>
            </div>
        </Show>
    }
}

/// `3 of 5 steps done`
fn progress(steps: &[PlanStep]) -> String {
    let done = steps
        .iter()
        .filter(|s| s.status == StepStatus::Done)
        .count();
    match steps.len() {
        1 => format!("{done} of 1 step done"),
        all => format!("{done} of {all} steps done"),
    }
}

/// The to-do list of the agent: open while its turn runs, then one line.
#[component]
fn Todo(row: Arc<Row>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let turn = row.turn_id.clone();
    let running = Memo::new(move |_| {
        chat.turns.with(|turns| {
            let own = turns
                .iter()
                .rev()
                .find(|known| Some(&known.id) == turn.as_ref());
            own.is_some_and(|turn| turn.status == TurnStatus::Running)
        })
    });
    let fold = chat.fold(format!("todo {}", row.id), running);
    let steps = Memo::new(move |_| {
        body.with(|body| match body {
            ItemBody::Todo { steps } => steps.clone(),
            _ => Vec::new(),
        })
    });
    let list = move || {
        steps
            .get()
            .into_iter()
            .map(|step| {
                let (class, mark, state) = match step.status {
                    StepStatus::Done => ("step step-done", Some(Icon::Check), "Done"),
                    StepStatus::Active => {
                        ("step step-active", Some(Icon::ChevronRight), "In progress")
                    }
                    StepStatus::Pending => ("step", None, "To do"),
                };
                view! {
                    <li class=class>
                        <span class="step-mark" role="img" aria-label=state>
                            {mark.map(|icon| view! { <Glyph icon/> })}
                        </span>
                        <span dir="auto">{step.text}</span>
                    </li>
                }
            })
            .collect_view()
    };
    view! {
        <Show when=move || steps.with(|steps| !steps.is_empty())>
            <section class="item todo" aria-label="Steps">
                <button
                    type="button" class="line"
                    aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
                >
                    <Glyph icon=Icon::ListTodo/>
                    <span class="line-title">{move || steps.with(|steps| progress(steps))}</span>
                </button>
                <Show when=move || fold.open.get()><ol class="steps">{list}</ol></Show>
            </section>
        </Show>
    }
}

/// A plan submitted for approval.
#[component]
fn Plan(row: Arc<Row>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let markdown = Memo::new(move |_| {
        body.with(|body| match body {
            ItemBody::Plan { markdown } => markdown.clone(),
            _ => String::new(),
        })
    });
    let fold = chat.fold(format!("plan {}", row.id), true);
    view! {
        <section class="item plan" aria-label="Plan">
            <header class="plan-head">
                <button
                    type="button" class="line"
                    aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
                >
                    <Glyph icon=Icon::ListTodo/>
                    <span class="line-title">"Plan"</span>
                </button>
                <IconButton
                    icon=Icon::Copy label="Copy plan"
                    on:click=move |_| copy(chat.app, markdown.get_untracked(), "Plan")
                />
            </header>
            <Show when=move || fold.open.get()>
                <div class="plan-body"><Markdown text=markdown streaming=false/></div>
            </Show>
        </section>
    }
}

/// Questions of the agent, with what the user answered.
fn given(questions: Vec<Question>, answers: BTreeMap<String, Vec<String>>) -> impl IntoView {
    let text = Signal::stored(answered(&questions, &answers));
    view! {
        <section class="item answered" aria-label="Answered questions">
            <Markdown text streaming=false/>
        </section>
    }
}

/// How far the worktree of the thread is.
fn setup(steps: Vec<SetupStep>) -> impl IntoView {
    let line = |step: SetupStep| {
        let (icon, state) = match step.state {
            SetupState::Pending => (None, "To do"),
            SetupState::Running => (Some(Icon::ChevronRight), "In progress"),
            SetupState::Done => (Some(Icon::Check), "Done"),
            SetupState::Failed => (Some(Icon::TriangleAlert), "Failed"),
            SetupState::Skipped => (None, "Skipped"),
        };
        view! {
            <li class="step">
                <span class="step-mark" role="img" aria-label=state>
                    {icon.map(|icon| view! { <Glyph icon/> })}
                </span>
                <span dir="auto">{step.label}</span>
            </li>
        }
    };
    view! {
        <section class="item todo" aria-label="Worktree setup">
            <ol class="steps">{steps.into_iter().map(line).collect_view()}</ol>
        </section>
    }
}

fn notice(level: NoticeLevel, text: String) -> impl IntoView {
    let (class, icon) = match level {
        NoticeLevel::Info => ("item notice", Icon::Info),
        NoticeLevel::Warning => ("item notice", Icon::TriangleAlert),
        NoticeLevel::Error => ("item notice notice-error", Icon::TriangleAlert),
    };
    view! {
        <p class=class><Glyph icon/><span dir="auto"><super::markdown::Linked text/></span></p>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_counted() {
        let step = |status| PlanStep {
            text: "é".into(),
            status,
        };
        assert_eq!(progress(&[]), "0 of 0 steps done");
        assert_eq!(progress(&[step(StepStatus::Done)]), "1 of 1 step done");
        let some = [
            step(StepStatus::Done),
            step(StepStatus::Active),
            step(StepStatus::Pending),
        ];
        assert_eq!(progress(&some), "1 of 3 steps done");
    }
}
