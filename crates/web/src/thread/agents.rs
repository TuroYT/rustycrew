//! Agents that the agent started: a line each, and their work behind it. Styles:
//! `styles/thread.css`.

use super::chat::{Chat, FoldState};
use super::markdown::Markdown;
use super::timeline::Nested;
use super::tool::Prose;
use super::turn::NOT_YET;
use super::words::flat;
use super::work::{Rows, call_of};
use crate::clock::Elapsed;
use crate::composer::meter::compact;
use crate::state::thread::Row;
use crate::ui::{AgentLogo, Button, Glyph, HoverCard, Icon, Kind, Size, Spinner};
use leptos::prelude::*;
use rustycrew_proto::*;
use std::sync::Arc;

/// Shown before asking.
const FIRST: usize = 3;

/// What is known of a subagent, without its output.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Helper {
    title: String,
    model: Option<String>,
    tokens: Option<u64>,
    progress: Option<String>,
    prompt: Option<String>,
    status: ToolStatus,
    ended_at: Option<Millis>,
}

impl Helper {
    fn of(call: &ToolCall) -> Self {
        let info = call.agent.clone().unwrap_or_default();
        let title = if info.title.trim().is_empty() {
            call.title.clone()
        } else {
            info.title
        };
        let prompt = call.input.get("prompt").and_then(|text| text.as_str());
        Self {
            title: flat(&title),
            model: info.model,
            tokens: info.tokens.filter(|tokens| *tokens > 0),
            progress: info.progress.filter(|text| !text.trim().is_empty()),
            prompt: prompt
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned),
            status: call.status,
            ended_at: call.ended_at,
        }
    }

    fn state(&self) -> &'static str {
        match self.status {
            ToolStatus::Running => "Running",
            ToolStatus::Completed => "Completed",
            ToolStatus::Failed => "Failed",
            ToolStatus::Cancelled => "Stopped",
            ToolStatus::Unknown => "Unknown state",
        }
    }
}

/// Subagents started one after the other.
#[component]
pub fn Agents(id: String, rows: ArcRwSignal<Vec<Arc<Row>>>) -> impl IntoView {
    let rows = Rows::from(rows);
    let fold = Chat::expect().fold(&id, false);
    let hidden = Memo::new(move |_| rows.with(Vec::len).saturating_sub(FIRST));
    let shown = move || {
        let mut rows = rows.get();
        if !fold.open.get() {
            rows.truncate(FIRST);
        }
        rows
    };
    view! {
        <For each=shown key=|row| row.id.clone() let:row><Agent row/></For>
        <Show when=move || { hidden.get() > 0 }>
            <span class="agents-more">
                <Button
                    kind=Kind::GhostMuted size=Size::Xs
                    attr:aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
                >
                    {move || if fold.open.get() {
                        "Show less".to_owned()
                    } else {
                        format!("Show {} more", hidden.get())
                    }}
                    <span class="chevron" class:open=move || fold.open.get()><Glyph icon=Icon::ChevronDown/></span>
                </Button>
            </span>
        </Show>
    }
}

#[component]
fn Agent(row: Arc<Row>) -> impl IntoView {
    let chat = Chat::expect();
    let body = RwSignal::from(row.body.clone());
    let output = RwSignal::from(row.text.clone());
    let helper = Memo::new(move |_| body.with(|body| call_of(body, Helper::of)));
    let status = Memo::new(move |_| helper.with(|helper| helper.as_ref().map(|h| h.status)));
    let agent = Memo::new(move |_| {
        let id = chat
            .thread
            .with(|thread| thread.as_ref().map(|t| t.config.agent.clone()))?;
        chat.app.shell.agent(&id)
    });
    let title = Memo::new(move |_| {
        helper.with(|helper| helper.as_ref().map(|h| h.title.clone()).unwrap_or_default())
    });
    let failed = Memo::new(move |_| status.get() == Some(ToolStatus::Failed));
    let detail = Memo::new(move |_| {
        if status.get() == Some(ToolStatus::Running) {
            return helper.with(|helper| helper.as_ref().and_then(|h| h.progress.clone()));
        }
        let result = output.with(|text| {
            let line = text.lines().find(|line| !line.trim().is_empty())?;
            Some(flat(line.trim_start_matches(['#', '*', ' '])))
        });
        result.filter(|line| !line.is_empty())
    });
    let fold = chat.fold(&format!("call {}", row.id), false);
    let started = row.created_at;
    let id = StoredValue::new(row.id.clone());
    view! {
        <HoverCard content=move || view! { <About helper started output/> }>
            <button
                type="button" class="line agent-line" class:line-failed=failed
                aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()
            >
                <span class="line-icon"><AgentLogo agent/></span>
                <span class="line-label" dir="auto">
                    <strong>{title}</strong>
                    <span class="agent-detail">{detail}</span>
                </span>
                <Outcome helper started/>
            </button>
        </HoverCard>
        <Show when=move || fold.open.get()>
            <Inside id=id.get_value() helper output fold/>
        </Show>
    }
}

/// How long it took, and how it went.
#[component]
fn Outcome(helper: Memo<Option<Helper>>, started: Millis) -> impl IntoView {
    let state = Memo::new(move |_| {
        helper.with(|helper| helper.as_ref().map(|h| (h.status, h.ended_at, h.state())))
    });
    move || {
        state.get().map(|(status, ended_at, word)| {
            let mark = match status {
                ToolStatus::Running => view! { <Spinner label="Running"/> }.into_any(),
                ToolStatus::Completed => view! { <Glyph icon=Icon::Check/> }.into_any(),
                ToolStatus::Failed => view! { <Glyph icon=Icon::X/> }.into_any(),
                ToolStatus::Cancelled => view! { <Glyph icon=Icon::CircleStop/> }.into_any(),
                ToolStatus::Unknown => view! { <Glyph icon=Icon::CircleHelp/> }.into_any(),
            };
            let time = match (status, ended_at) {
                (ToolStatus::Running, _) => {
                    Some(view! { <Elapsed start=started end=NOT_YET short=true/> }.into_any())
                }
                (_, Some(end)) => {
                    Some(view! { <Elapsed start=started end=Some(end) short=true/> }.into_any())
                }
                _ => None,
            };
            let class = match status {
                ToolStatus::Completed => "agent-end agent-done",
                ToolStatus::Failed => "agent-end agent-failed",
                _ => "agent-end",
            };
            view! {
                <span class=class>{time}{mark}<span class="unseen">{word}</span></span>
            }
        })
    }
}

/// Everything about a subagent, on hover.
#[component]
fn About(helper: Memo<Option<Helper>>, started: Millis, output: RwSignal<String>) -> impl IntoView {
    move || {
        helper.get().map(|helper| {
            let facts: Vec<String> = [
                Some(helper.state().to_owned()),
                helper.model.clone(),
                helper.tokens.map(|tokens| format!("{} tokens", compact(tokens))),
            ]
            .into_iter()
            .flatten()
            .collect();
            let result = output.with(|text| flat(text));
            let running = helper.status == ToolStatus::Running;
            view! {
                <div class="agent-card">
                    <strong dir="auto">{helper.title.clone()}</strong>
                    <p class="muted">
                        {facts.join(" · ")}
                        {(running || helper.ended_at.is_some()).then(|| view! {
                            " · "<Elapsed start=started end=helper.ended_at short=true/>
                        })}
                    </p>
                    {helper.prompt.map(|prompt| view! { <p class="agent-text" dir="auto">{flat(&prompt)}</p> })}
                    {(!running && !result.is_empty()).then(|| view! { <p class="agent-text" dir="auto">{result}</p> })}
                </div>
            }
        })
    }
}

/// What it was asked, what it does, and what it answered.
#[component]
fn Inside(
    id: ItemId,
    helper: Memo<Option<Helper>>,
    output: RwSignal<String>,
    fold: FoldState,
) -> impl IntoView {
    let chat = Chat::expect();
    let children = RwSignal::from(chat.children(&id));
    let instructions = chat.fold(&format!("prompt {id}"), false);
    let prompt = Memo::new(move |_| helper.with(|helper| helper.as_ref()?.prompt.clone()));
    let running = Memo::new(move |_| {
        helper.with(|h| h.as_ref().is_some_and(|h| h.status == ToolStatus::Running))
    });
    let empty = move || children.with(Vec::is_empty) && output.with(|text| text.trim().is_empty());
    view! {
        <div class="agent-inside">
            <Show when=move || prompt.with(Option::is_some)>
                <button
                    type="button" class="line"
                    aria-expanded=move || instructions.expanded() on:click=move |_| instructions.toggle()
                >
                    <span class="line-icon"><Glyph icon=Icon::MessageSquareText/></span>
                    <span class="line-label">"Its instructions"</span>
                    <span class="line-end">
                        <span class="chevron" class:open=move || instructions.open.get()><Glyph icon=Icon::ChevronRight/></span>
                    </span>
                </button>
                <Show when=move || instructions.open.get()>
                    <div class="line-details thought">
                        <Markdown text=prompt.get().unwrap_or_default() streaming=false/>
                    </div>
                </Show>
            </Show>
            <Nested call=id/>
            <Prose text=output/>
            <Show when=empty>
                <p class="aside">
                    {move || if running.get() { "Nothing to show yet." } else { "It left nothing to show." }}
                </p>
            </Show>
            <Button kind=Kind::GhostMuted size=Size::Xs on:click=move |_| fold.toggle()>"Close"</Button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_subagent_is_named_with_what_is_known() {
        let mut call = ToolCall::new("Task", ToolKind::Subagent, "Look at é");
        let helper = Helper::of(&call);
        assert_eq!((helper.title.as_str(), helper.prompt), ("Look at é", None));
        call.input = json!({ "prompt": " do it " });
        call.agent = Some(SubagentInfo {
            title: "Reviewer".into(),
            tokens: Some(0),
            progress: Some(" ".into()),
            ..SubagentInfo::default()
        });
        call.status = ToolStatus::Cancelled;
        let helper = Helper::of(&call);
        assert_eq!(helper.title, "Reviewer");
        assert_eq!(helper.prompt.as_deref(), Some(" do it "));
        assert_eq!((helper.tokens, helper.progress.clone()), (None, None));
        assert_eq!(helper.state(), "Stopped");
    }
}
