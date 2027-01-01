//! The conversation, from its first loaded row to the messages that wait. Styles:
//! `styles/thread.css`.

use super::approval::Requests;
use super::arrange::{Entry, Kind, Situation, Stretch, arrange, excerpt, lower};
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
use crate::crew::Group;
use crate::router::Route;
use crate::state::open::Place;
use crate::state::thread::Row;
use crate::ui::{Button, Glyph, Icon, Kind as Look, Size, Spinner};
use leptos::prelude::*;
use rustycrew_i18n::{t, tf};
use rustycrew_proto::*;
use std::collections::HashSet;

/// What the reader sees of a long conversation.
#[derive(Clone, Copy)]
pub struct Window {
    pub all: RwSignal<Vec<Block>>,
    /// The first ordinal of each page shown, oldest first. Each time older blocks are shown they
    /// are a page of their own: `<For>` takes out and puts back all that is under several new
    /// elements, but not under a single one.
    pages: RwSignal<Vec<i64>>,
}

impl Window {
    fn new() -> Self {
        Self {
            all: RwSignal::new(Vec::new()),
            pages: RwSignal::new(Vec::new()),
        }
    }

    /// Subscribes to the blocks shown.
    pub fn track(self) {
        self.pages.track();
        self.all.track();
    }

    fn floor(self) -> Option<i64> {
        self.pages.with(|pages| pages.first().copied())
    }

    /// Shows the blocks from this ordinal on too.
    fn lower_to(self, floor: Option<i64>) {
        let now = untrack(|| self.floor());
        if let Some(floor) = floor.filter(|floor| now.is_none_or(|now| *floor < now)) {
            self.pages.update(|pages| pages.insert(0, floor));
        }
    }

    /// Shows the conversation from this block on, if it is not already. Returns whether
    /// there is such a block.
    pub fn reveal(self, key: &str) -> bool {
        let ordinal = self
            .all
            .with_untracked(|all| all.iter().find(|block| block.key == key).map(|b| b.ordinal));
        let Some(ordinal) = ordinal else {
            return false;
        };
        if untrack(|| self.floor()).is_some_and(|floor| ordinal < floor) {
            self.lower_to(
                self.all
                    .with_untracked(|all| lower(&ordinals(all), Some(ordinal.saturating_add(1)))),
            );
        }
        true
    }
}

/// The pages from their first ordinals: where each starts, and where the next one does.
fn bounds(pages: &[i64]) -> Vec<(i64, i64)> {
    let next = pages.iter().skip(1).copied().chain([i64::MAX]);
    pages.iter().copied().zip(next).collect()
}

/// The blocks of a page.
fn page(all: &[Block], (from, until): (i64, i64)) -> Vec<Block> {
    let from = all.partition_point(|block| block.ordinal < from);
    let until = all.partition_point(|block| block.ordinal < until);
    all[from..until].to_vec()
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

    let Window { all, pages } = window;
    let hidden = Memo::new(move |_| {
        let floor = window.floor().unwrap_or(i64::MIN);
        all.with(|all| all.first().is_some_and(|first| first.ordinal < floor))
    });
    let show_older = Callback::new(move |()| {
        if hidden.get_untracked() {
            let floor = untrack(|| window.floor());
            window.lower_to(all.with_untracked(|all| lower(&ordinals(all), floor)));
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
                <For each=move || pages.with(|pages| bounds(pages)) key=|page| page.0 let:bounds>
                    <For
                        each=move || all.with(|all| page(all, bounds))
                        key=|block| block.key.clone() let:block
                    >
                        <Part block draw=block_view/>
                    </For>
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
    let all = window.all;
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
            all.with_untracked(|before| blocks(layout, rows, before))
        });
        if untrack(|| window.floor()).is_none() {
            window.lower_to(first_floor(&next, memory.place()));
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
            if focus().composer_focus && chat.app.commands.have_focus() && !waited {
                // Once it is drawn, and before a frame can show it at its place.
                queue_microtask(move || {
                    if !chat.scroller.to_sent(&key) {
                        request_animation_frame(move || {
                            chat.scroller.to_sent(&key);
                        });
                    }
                });
            }
        }
        key
    });
}

/// Page Up and Page Down in the message field read the conversation.
fn page_keys(chat: Chat) {
    let commands = chat.app.commands;
    let listener = window_event_listener(leptos::ev::keydown, move |event| {
        let held = event.ctrl_key() || event.meta_key() || event.alt_key() || event.shift_key();
        let down = match event.key().as_str() {
            "PageDown" => true,
            "PageUp" => false,
            _ => return,
        };
        if !held && !event.default_prevented() && focus().composer_focus && commands.take(&event) {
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
        Shown::Agents(rows) => view! { <Group id=block.key rows/> }.into_any(),
        Shown::Head(head) => view! { <TurnHead head/> }.into_any(),
        Shown::Thinking(agents) => view! { <Thinking agents/> }.into_any(),
        Shown::Failure(turn) => view! { <Failure turn/> }.into_any(),
        Shown::Footer { turn, reply, apart } => view! { <Footer turn reply apart/> }.into_any(),
    }
}

/// The rows of a conversation without turns: what one subagent did. `children` come first.
#[component]
pub fn Excerpt(
    /// It is at it.
    #[prop(into)]
    live: Signal<bool>,
    children: Children,
) -> impl IntoView {
    let chat = Chat::expect();
    let scroller = chat.scroller;
    let rows = RwSignal::from(chat.state().rows);
    let all = RwSignal::new(Vec::<Block>::new());
    let run = move || {
        let next = rows.with(|rows| {
            let entries: Vec<Entry> = rows.iter().map(|row| entry(row, None)).collect();
            let parts = excerpt(&entries, live.get());
            all.with_untracked(|before| blocks(parts, rows, before))
        });
        if !all.with_untracked(|before| same_blocks(before, &next)) {
            all.set(next);
        }
    };
    untrack(run);
    Effect::new(run);
    let nothing_older = Callback::new(|()| {});
    scroller.watch(nothing_older);
    draw_selected(chat);
    view! {
        <div
            class="timeline" node_ref=scroller.view tabindex="-1"
            on:scroll=move |_| scroller.on_scroll(nothing_older)
            on:copy=move |event| copy_source(&event)
        >
            <div class="timeline-column" node_ref=scroller.column>
                {children()}
                <For each=move || all.get() key=|block| block.key.clone() let:block>
                    <Part block draw=block_view/>
                </For>
            </div>
            <div node_ref=scroller.room aria-hidden="true"></div>
        </div>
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
                view! { <Spinner/>{t!("Loading earlier turns…", "Chargement des tours précédents…")} }.into_any()
            } else if let Some(problem) = problem.get() {
                tf!("Earlier turns could not be loaded. {problem} Press to try again.", "Impossible de charger les tours précédents. {problem} Appuyez pour réessayer.").into_any()
            } else {
                t!("Load earlier turns", "Charger les tours précédents").into_any()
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
                    tf!("Forked from {title}", "Fork de {title}"),
                    t!(
                        "Open source conversation",
                        "Ouvrir la conversation d’origine"
                    ),
                ),
                OriginKind::Delegate => (
                    Icon::Bot,
                    tf!("Subagent of {title}", "Sous-agent de {title}"),
                    t!("Open parent thread", "Ouvrir le fil parent"),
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
    if Chat::expect().app.commands.is_beside() {
        return view! { <crate::panel::side::EmptySide/> }.into_any();
    }
    view! {
        <div class="timeline-empty">
            <h2 class="cut-lg">{t!("No messages yet", "Aucun message pour l’instant")}</h2>
            <p>{t!("Send a message to start the conversation.", "Envoyez un message pour commencer la conversation.")}</p>
        </div>
    }
    .into_any()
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
                    kind=Look::Floating size=Size::Xs icon=Icon::ChevronDown
                    // The message field keeps the focus.
                    on:pointerdown=move |event| event.prevent_default()
                    on:click=move |_| chat.scroller.to_end()
                >
                    {t!("Scroll to end", "Aller à la fin")}
                    {move || waiting.get().map(|text| view! { <span class="muted">{format!("· {text}")}</span> })}
                </Button>
            </div>
        </Show>
    }
}

fn summary(requests: usize, queued: usize) -> Option<String> {
    let parts: Vec<String> = [
        (requests > 0).then(|| t!("Waiting for you", "En attente de vous").to_owned()),
        (queued > 0).then(|| tf!("{queued} queued", "{queued} en file")),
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
    fn pages_share_out_the_blocks() {
        assert_eq!(bounds(&[]), []);
        assert_eq!(bounds(&[4]), [(4, i64::MAX)]);
        assert_eq!(bounds(&[1, 4, 9]), [(1, 4), (4, 9), (9, i64::MAX)]);
        let rows = rows(10);
        let all = blocks((0..10).map(Part::Row).collect(), &rows, &[]);
        let ordinals = |bounds| ordinals(&page(&all, bounds));
        assert_eq!(ordinals((1, 4)), [1, 2, 3]);
        assert_eq!(ordinals((9, i64::MAX)), [9, 10]);
        assert_eq!(ordinals((11, i64::MAX)), [0; 0]);
        assert_eq!(super::page(&[], (1, 4)).len(), 0);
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
