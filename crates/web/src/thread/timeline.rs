//! The conversation, from its first loaded row to the messages that wait. Styles:
//! `styles/thread.css`.

use super::agents::Agents;
use super::approval::Requests;
use super::arrange::{Entry, Kind, Situation, Stretch, arrange, lower};
use super::chat::{Block, Chat, Shown, blocks, row_key, same_blocks};
use super::find::Find;
use super::minimap::Minimap;
use super::now::ThreadNow;
use super::part::{Part, draw_selected};
use super::queue::Queue;
use super::rows::row_view;
use super::selection::{ReplyToSelection, copy_source};
use super::turn::{Failure, Footer, TurnHead};
use super::work::{Thinking, Work};
use crate::commands::focus;
use crate::router::Route;
use crate::state::open::Place;
use crate::state::thread::Row;
use crate::ui::{Button, Glyph, Icon, Kind as Look, Size, Spinner};
use leptos::prelude::*;
use rustycrew_proto::*;
use std::collections::HashSet;

/// What the reader sees of a long conversation.
#[derive(Clone, Copy)]
pub struct Window {
    pub all: RwSignal<Vec<Block>>,
    /// Drawn from this ordinal on.
    floor: RwSignal<Option<i64>>,
}

impl Window {
    fn new() -> Self {
        Self {
            all: RwSignal::new(Vec::new()),
            floor: RwSignal::new(None),
        }
    }

    /// The blocks to draw. Tracked.
    pub fn shown(self) -> Vec<Block> {
        let floor = self.floor.get().unwrap_or(i64::MIN);
        self.all.with(|all| {
            let from = all.partition_point(|block| block.ordinal < floor);
            all[from..].to_vec()
        })
    }

    /// Draws the conversation from this block on, if it is not already. Returns whether
    /// there is such a block.
    pub fn reveal(self, key: &str) -> bool {
        let ordinal = self
            .all
            .with_untracked(|all| all.iter().find(|block| block.key == key).map(|b| b.ordinal));
        let Some(ordinal) = ordinal else {
            return false;
        };
        if self
            .floor
            .get_untracked()
            .is_some_and(|floor| ordinal < floor)
        {
            self.floor.set(
                self.all
                    .with_untracked(|all| lower(&ordinals(all), Some(ordinal.saturating_add(1)))),
            );
        }
        true
    }
}

/// Every row, oldest first. Only the newest are drawn at first; older ones follow as the
/// reader goes up. Streaming text never comes through here, see [`Row::text`].
#[component]
pub fn Timeline() -> impl IntoView {
    let chat = Chat::expect();
    let scroller = chat.scroller;
    let state = chat.state();
    let rows = RwSignal::from(state.rows.clone());
    let has_older = RwSignal::from(state.has_older.clone());
    let window = Window::new();
    provide_context(window);
    let turns = Memo::new(move |_| {
        chat.turns
            .with(|turns| turns.iter().map(Stretch::of).collect::<Vec<_>>())
    });
    lay_out(chat, window, turns);

    let Window { all, floor } = window;
    let hidden = Memo::new(move |_| {
        let floor = floor.get().unwrap_or(i64::MIN);
        all.with(|all| all.first().is_some_and(|first| first.ordinal < floor))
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
    let first_visit = chat.memory().place().is_none();
    scroller.watch(show_older);
    if first_visit
        && chat
            .app
            .prefs
            .with_untracked(|prefs| prefs.open_at_last_message)
    {
        let last = rows.with_untracked(|rows| last_said(rows).map(|(key, _)| key));
        request_animation_frame(move || {
            if let Some(last) = last {
                scroller.go(&last);
            }
        });
    }
    follow_sent(chat, rows);
    page_keys(chat);
    draw_selected(chat);

    let empty = Memo::new(move |_| {
        rows.with(Vec::is_empty) && turns.with(Vec::is_empty) && !chat.status().is_busy()
    });
    let older = move || hidden.get() || has_older.get();
    view! {
        <div
            class="timeline topbar-fade" node_ref=scroller.view tabindex="-1"
            on:scroll=move |_| scroller.on_scroll(show_older)
            on:copy=move |event| copy_source(&event)
        >
            <div class="timeline-column lane" node_ref=scroller.column>
                <Show when=older fallback=|| view! { <Origin/> }>
                    <Older show_older/>
                </Show>
                <Show when=move || empty.get()><Empty/></Show>
                <For each=move || window.shown() key=|block| block.key.clone() let:block>
                    <Part block draw=block_view/>
                </For>
                <Requests/>
                <ThreadNow/>
                <Queue/>
                // The message field is over the end of the view.
                <div class="timeline-foot" aria-hidden="true"></div>
            </div>
            <div node_ref=scroller.room aria-hidden="true"></div>
        </div>
        <Pill/>
        <Minimap/>
        <Find/>
        <ReplyToSelection/>
    }
}

/// Keeps the blocks up to date with the rows, the turns and what is folded.
fn lay_out(chat: Chat, window: Window, turns: Memo<Vec<Stretch>>) {
    let state = chat.state();
    let rows = RwSignal::from(state.rows.clone());
    let requests = RwSignal::from(state.requests.clone());
    let asked = Memo::new(move |_| requests.with(|requests| !requests.is_empty()));
    let memory = chat.memory();
    let folds = RwSignal::from(memory.turns.clone());
    let display = chat.app.prefs.memo(|prefs| prefs.tool_calls);
    let Window { all, floor } = window;
    let run = move || {
        let next = rows.with(|rows| {
            let layout = turns.with(|turns| {
                let newest = turns.last().map(|turn| &turn.id);
                let entries: Vec<Entry> = rows.iter().map(|row| entry(row, newest)).collect();
                folds.with(|folds| {
                    let situation = Situation {
                        turns,
                        display: display.get(),
                        folds,
                        asked: asked.get(),
                    };
                    arrange(&entries, &situation)
                })
            });
            untrack(|| chat.set_children(layout.children, rows));
            all.with_untracked(|before| blocks(layout.parts, rows, before))
        });
        if floor.with_untracked(Option::is_none) {
            floor.set(first_floor(&next, memory.place()));
        }
        if !all.with_untracked(|before| same_blocks(before, &next)) {
            all.set(next);
        }
    };
    // Now, so that the end is there from the first layout on.
    untrack(&run);
    Effect::new(run);
}

/// From where to draw at first: the newest blocks, and those the reader was at.
fn first_floor(all: &[Block], place: Option<Place>) -> Option<i64> {
    let ordinals = ordinals(all);
    let newest = lower(&ordinals, None)?;
    let left_at = match place {
        Some(Place::At { part, .. }) => all.iter().position(|block| block.key == part),
        _ => None,
    };
    let around = left_at.map(|at| ordinals[at.saturating_sub(10)]);
    Some(around.map_or(newest, |around| around.min(newest)))
}

/// What the layout needs to know of a row. Finished rows of past turns are read once: they
/// do not change, and there may be thousands.
fn entry(row: &Row, newest: Option<&TurnId>) -> Entry {
    let may_change = row.turn_id.as_ref() == newest || row.body.with_untracked(ItemBody::is_open);
    if may_change {
        row.body.track();
        row.blank.track();
    }
    let kind = row
        .body
        .with_untracked(|body| row.text.with_untracked(|text| Kind::of(body, text)));
    Entry {
        id: row.id.clone(),
        turn: row.turn_id.clone(),
        parent: row.parent_id.clone(),
        at: row.created_at,
        kind,
    }
}

fn ordinals(blocks: &[Block]) -> Vec<i64> {
    blocks.iter().map(|block| block.ordinal).collect()
}

/// The last message of the user: the name of its block, and its text.
fn last_said(rows: &[std::sync::Arc<Row>]) -> Option<(String, String)> {
    rows.iter()
        .rev()
        .filter(|row| row.parent_id.is_none())
        .find_map(|row| {
            row.body.with_untracked(|body| match body {
                ItemBody::User { text, .. } => Some((row_key(row), text.clone())),
                _ => None,
            })
        })
}

/// Sending a message goes to it, wherever the reader was. One that came from the queue or
/// from elsewhere leaves them where they are.
fn follow_sent(chat: Chat, rows: RwSignal<Vec<std::sync::Arc<Row>>>) {
    let queue = RwSignal::from(chat.state().queue);
    let queued = StoredValue::new((HashSet::<String>::new(), HashSet::<String>::new()));
    Effect::new(move || {
        let texts = queue.with(|queue| queue.iter().map(|m| m.text.clone()).collect());
        queued.update_value(|(before, now)| *before = std::mem::replace(now, texts));
    });
    Effect::new(move |known: Option<Option<String>>| {
        let last = rows.with(|rows| last_said(rows));
        let key = last.as_ref().map(|(key, _)| key.clone());
        if let (Some(known), Some((key, text))) = (known, last)
            && known.as_ref() != Some(&key)
        {
            let waited =
                queued.with_value(|(before, now)| before.contains(&text) || now.contains(&text));
            if focus().composer_focus && !waited {
                // Once it is drawn.
                request_animation_frame(move || chat.scroller.to_sent(&key));
            }
        }
        key
    });
}

/// Page Up and Page Down in the message field read the conversation.
fn page_keys(chat: Chat) {
    let listener = window_event_listener(leptos::ev::keydown, move |event| {
        let held = event.ctrl_key() || event.meta_key() || event.alt_key() || event.shift_key();
        let down = match event.key().as_str() {
            "PageDown" => true,
            "PageUp" => false,
            _ => return,
        };
        if !held && !event.default_prevented() && focus().composer_focus {
            event.prevent_default();
            chat.scroller.page(down);
        }
    });
    on_cleanup(move || listener.remove());
}

fn block_view(block: Block) -> AnyView {
    match block.shown {
        Shown::Row(row) => row_view(row),
        Shown::Work { rows, live } => view! { <Work id=block.key rows live/> }.into_any(),
        Shown::Agents(rows) => view! { <Agents id=block.key rows/> }.into_any(),
        Shown::Head(head) => view! { <TurnHead head/> }.into_any(),
        Shown::Thinking(agents) => view! { <Thinking agents/> }.into_any(),
        Shown::Failure(turn) => view! { <Failure turn/> }.into_any(),
        Shown::Footer { turn, reply, apart } => view! { <Footer turn reply apart/> }.into_any(),
    }
}

/// The rows of a subagent, wherever they show.
#[component]
pub fn Nested(call: ItemId) -> impl IntoView {
    let blocks = RwSignal::from(Chat::expect().children(&call));
    view! {
        <For each=move || blocks.get() key=|block| block.key.clone() let:block>
            <div class=block.class() data-part=block.key.clone()>{block_view(block.clone())}</div>
        </For>
    }
}

/// A line across the column that does something.
#[component]
fn Rule(
    #[prop(optional, into)] busy: Signal<bool>,
    #[prop(into)] on_press: Callback<()>,
    children: Children,
) -> impl IntoView {
    view! {
        <button type="button" class="rule" disabled=busy on:click=move |_| on_press.run(())>
            <span class="rule-text">{children()}</span>
        </button>
    }
}

/// Turns that are not on screen yet. They come by themselves near the top.
#[component]
fn Older(show_older: Callback<()>) -> impl IntoView {
    let state = Chat::expect().state();
    let loading = RwSignal::from(state.loading_older);
    let problem = RwSignal::from(state.older_problem);
    view! {
        <Rule busy=loading on_press=show_older>
            {move || if loading.get() {
                view! { <Spinner/>"Loading earlier turns…" }.into_any()
            } else if let Some(problem) = problem.get() {
                format!("Earlier turns could not be loaded. {problem} Press to try again.").into_any()
            } else {
                "Load earlier turns".into_any()
            }}
        </Rule>
    }
}

/// Where the conversation comes from, at its very top.
#[component]
fn Origin() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let origin = Memo::new(move |_| {
        let origin = chat
            .thread
            .with(|thread| thread.as_ref().and_then(|t| t.origin.clone()))?;
        let source = origin.thread_id?;
        let title = app.shell.thread(&source)?.title;
        Some((origin.kind, source, title))
    });
    move || {
        origin.get().and_then(|(kind, source, title)| {
            let (icon, text, tip) = match kind {
                OriginKind::Fork => (
                    Icon::GitFork,
                    format!("Forked from {title}"),
                    "Open source conversation",
                ),
                OriginKind::Delegate => (
                    Icon::Bot,
                    format!("Subagent of {title}"),
                    "Open parent thread",
                ),
                _ => return None,
            };
            let open = move |()| app.router.go(Route::Thread(source.clone()));
            Some(view! {
                <div class="part part-event" data-tip=tip>
                    <Rule on_press=open><Glyph icon/><span class="truncate">{text}</span></Rule>
                </div>
            })
        })
    }
}

/// A thread where nothing was said.
#[component]
fn Empty() -> impl IntoView {
    view! {
        <div class="timeline-empty">
            <span class="stacked-tile" aria-hidden="true"><Glyph icon=Icon::MessageSquare/></span>
            <h2>"No messages yet"</h2>
            <p>"Send a message to start the conversation."</p>
        </div>
    }
}

/// Goes back to the end, and says what waits there.
#[component]
fn Pill() -> impl IntoView {
    let chat = Chat::expect();
    let queue = RwSignal::from(chat.state().queue);
    let requests = RwSignal::from(chat.state().requests);
    let waiting = Memo::new(move |_| summary(requests.with(Vec::len), queue.with(Vec::len)));
    view! {
        <Show when=move || !chat.scroller.following.get()>
            <div class="to-end lane">
                <Button
                    kind=Look::Glass size=Size::Xs icon=Icon::ChevronDown
                    // The message field keeps the focus.
                    on:pointerdown=move |event| event.prevent_default()
                    on:click=move |_| chat.scroller.to_end()
                >
                    "Scroll to end"
                    {move || waiting.get().map(|text| view! { <span class="muted">{format!("· {text}")}</span> })}
                </Button>
            </div>
        </Show>
    }
}

fn summary(requests: usize, queued: usize) -> Option<String> {
    let parts: Vec<String> = [
        (requests > 0).then(|| "Waiting for you".to_owned()),
        (queued > 0).then(|| format!("{queued} queued")),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread::arrange::{Part, STEP};
    use crate::thread::chat::tests::rows;

    #[test]
    fn the_pill_says_what_waits() {
        assert_eq!(summary(0, 0), None);
        assert_eq!(summary(1, 0).as_deref(), Some("Waiting for you"));
        assert_eq!(summary(0, 2).as_deref(), Some("2 queued"));
        assert_eq!(summary(2, 1).as_deref(), Some("Waiting for you · 1 queued"));
    }

    #[test]
    fn a_thread_opens_where_it_was_left() {
        let rows = rows(200);
        let all = blocks((0..200).map(Part::Row).collect(), &rows, &[]);
        let newest = Some(201 - STEP as i64);
        assert_eq!(first_floor(&all, None), newest);
        assert_eq!(first_floor(&all, Some(Place::End)), newest);
        let at = |part: &str| {
            Some(Place::At {
                part: part.into(),
                offset: 0.0,
            })
        };
        assert_eq!(first_floor(&all, at("row i50 50")), Some(40));
        assert_eq!(first_floor(&all, at("row i5 5")), Some(1));
        assert_eq!(first_floor(&all, at("row i199 199")), newest);
        assert_eq!(first_floor(&all, at("gone")), newest);
        assert_eq!(first_floor(&[], None), None);
    }
}
