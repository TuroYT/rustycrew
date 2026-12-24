//! The rows of a conversation, grouped by turn. Styles: `styles/thread.css`.

use super::chat::{Block, Chat, blocks, same_blocks};
use super::groups::{Entry, Kind, arrange, lower};
use super::row::block_view;
use super::tool::{NOT_YET, Spinner};
use crate::clock::{Elapsed, now};
use crate::commands::focus;
use crate::prefs::ToolCalls;
use crate::state::thread::Row;
use crate::ui::{Button, Glyph, Icon};
use leptos::prelude::*;
use rustycrew_proto::*;

/// Every row, oldest first. Only the newest are drawn at first; older ones follow as the
/// reader goes up. Streaming text never comes through here, see [`Row::text`].
#[component]
pub fn Timeline() -> impl IntoView {
    let chat = Chat::expect();
    let scroller = chat.scroller;
    let state = chat.state();
    let rows = RwSignal::from(state.rows.clone());
    let has_older = RwSignal::from(state.has_older.clone());
    let loading = RwSignal::from(state.loading_older.clone());

    let all = RwSignal::new(Vec::<Block>::new());
    // Drawn from this ordinal on.
    let floor = RwSignal::new(None::<i64>);
    let turns = Memo::new(move |_| {
        chat.turns
            .with(|turns| turns.iter().map(|turn| turn.id.clone()).collect::<Vec<_>>())
    });
    let tool_calls = chat.app.prefs.memo(|prefs| prefs.tool_calls);
    let lay_out = move || {
        let next = rows.with(|rows| {
            let display = tool_calls.get();
            let entries: Vec<Entry> = rows.iter().map(|row| entry(row, display)).collect();
            let layout = turns.with(|turns| arrange(&entries, turns, display));
            untrack(|| chat.set_children(layout.children, rows));
            all.with_untracked(|before| blocks(layout.parts, rows, before))
        });
        if floor.with_untracked(Option::is_none) {
            floor.set(lower(&ordinals(&next), None));
        }
        if !all.with_untracked(|before| same_blocks(before, &next)) {
            all.set(next);
        }
    };
    // Now, so that the end is there from the first layout on.
    untrack(lay_out);
    Effect::new(lay_out);

    let shown = move || {
        let floor = floor.get().unwrap_or(i64::MIN);
        all.with(|all| {
            let from = all.partition_point(|block| block.ordinal() < floor);
            all[from..].to_vec()
        })
    };
    let hidden = Memo::new(move |_| {
        let floor = floor.get().unwrap_or(i64::MIN);
        all.with(|all| all.first().is_some_and(|first| first.ordinal() < floor))
    });
    let show_older = Callback::new(move |()| {
        if hidden.get_untracked() {
            floor.set(all.with_untracked(|all| lower(&ordinals(all), floor.get_untracked())));
        } else {
            chat.app.open.load_older(&chat.state());
        }
    });
    // A page that came is still hidden, and changes no size: ask again. Not when nothing
    // came, which would ask a failing server for ever.
    Effect::new(move |known: Option<Option<i64>>| {
        let first = rows.with(|rows| rows.first().map(|row| row.ordinal));
        if known.is_some_and(|known| first < known) {
            scroller.ask_for_more(show_older);
        }
        first
    });
    scroller.watch(show_older);
    // Sending a message goes to it, wherever the reader was. A turn started by the queue
    // or from elsewhere leaves them where they are.
    Effect::new(move |known: Option<Option<TurnId>>| {
        let last = turns.with(|turns| turns.last().cloned());
        let is_new = known.is_some_and(|known| known != last) && last.is_some();
        if is_new && focus().composer_focus {
            scroller.to_end();
        }
        last
    });

    let empty = Memo::new(move |_| {
        rows.with(Vec::is_empty) && turns.with(Vec::is_empty) && !chat.status().is_busy()
    });
    view! {
        <div class="timeline-frame">
            <div
                class="timeline" node_ref=scroller.view tabindex="-1"
                on:scroll=move |_| scroller.on_scroll(show_older)
            >
                <div class="timeline-column lane" node_ref=scroller.column>
                    <Show when=move || hidden.get() || has_older.get()>
                        <div class="timeline-older">
                            <Button busy=loading on:click=move |_| show_older.run(())>
                                "Show earlier messages"
                            </Button>
                        </div>
                    </Show>
                    <Show when=move || empty.get()>
                        <p class="timeline-empty">"Nothing here yet. Write what you want done below."</p>
                    </Show>
                    <For each=shown key=Block::key let:block>
                        {block_view(block)}
                    </For>
                    <Working/>
                </div>
            </div>
            <Show when=move || !scroller.following.get()>
                <div class="jump">
                    <Button icon=Icon::ArrowDown on:click=move |_| scroller.to_end()>"Jump to latest"</Button>
                </div>
            </Show>
        </div>
    }
}

/// What the layout needs to know of a row. Tracks the content of tool calls only where
/// it decides whether they show.
fn entry(row: &Row, display: ToolCalls) -> Entry {
    let mut kind = row.body.with_untracked(Kind::of);
    if display == ToolCalls::Failures && matches!(kind, Kind::Tool(_)) {
        kind = row.body.with(Kind::of);
    }
    Entry {
        turn: row.turn_id.clone(),
        parent: row.parent_id.clone(),
        kind,
    }
}

fn ordinals(blocks: &[Block]) -> Vec<i64> {
    blocks.iter().map(Block::ordinal).collect()
}

/// What the agent is up to, last in the conversation while it works.
#[component]
fn Working() -> impl IntoView {
    let chat = Chat::expect();
    let running = Memo::new(move |_| {
        chat.turns.with(|turns| {
            let turn = turns
                .iter()
                .rev()
                .find(|turn| turn.status == TurnStatus::Running);
            turn.map(|turn| turn.started_at)
        })
    });
    let status = Memo::new(move |_| chat.status());
    move || {
        let (label, busy) = match status.get() {
            ThreadStatus::Starting => (format!("Starting {}", chat.agent_name()), true),
            ThreadStatus::Running => ("Working".to_owned(), true),
            ThreadStatus::NeedsApproval => ("Waiting for your approval".to_owned(), false),
            ThreadStatus::NeedsAnswer => ("Waiting for your answer".to_owned(), false),
            ThreadStatus::Idle | ThreadStatus::Failed => return None,
        };
        // The clock of the server may be ahead of this one.
        let start = running.get().unwrap_or_else(now);
        Some(view! {
            <p class="item working">
                {if busy { view! { <Spinner/> }.into_any() } else { view! { <Glyph icon=Icon::Clock/> }.into_any() }}
                <span role="status">{label}</span>
                <span class="tool-time"><Elapsed start end=NOT_YET/></span>
            </p>
        })
    }
}
