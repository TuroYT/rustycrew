//! All the work of a member, as a conversation of its own.

use super::board::Board;
use super::member::Told;
use crate::net::Connection;
use crate::state::open::Memory;
use crate::state::thread::{Phase, ThreadState};
use crate::thread::chat::Chat;
use crate::thread::timeline::Excerpt;
use crate::ui::{Button, Skeleton};
use leptos::prelude::*;
use rustycrew_i18n::{common, t};
use rustycrew_proto::rpc::CrewWorkGet;
use rustycrew_proto::*;
use std::collections::HashSet;
use std::time::Duration;

/// Between two questions while the member works.
const PAUSE: Duration = Duration::from_millis(1500);

/// From which row to ask next: the first that was not complete, or what comes after the last.
fn next_from(items: &[Item], before: i64) -> i64 {
    let open = items.iter().find(|item| item.body.is_open());
    open.map(|item| item.ordinal)
        .or_else(|| items.last().map(|item| item.ordinal + 1))
        .unwrap_or(before)
}

/// The rows of the member itself have it as their parent, which is not one of them.
fn at_the_top(items: Vec<Item>, known: &mut HashSet<ItemId>) -> Vec<Item> {
    known.extend(items.iter().map(|item| item.id.clone()));
    let own = |mut item: Item| {
        item.parent_id = item.parent_id.filter(|parent| known.contains(parent));
        item
    };
    items.into_iter().map(own).collect()
}

/// Where the reading is.
#[derive(Clone, Default)]
struct Read {
    from: i64,
    /// Changes given to the conversation.
    changes: u64,
    known: HashSet<ItemId>,
    is_asking: bool,
}

#[derive(Clone, Copy)]
struct Reader {
    board: Board,
    id: StoredValue<CrewId>,
    state: StoredValue<ThreadState>,
    read: StoredValue<Read>,
    open: RwSignal<bool>,
    cut: RwSignal<bool>,
    prompt: RwSignal<Option<String>>,
}

impl Reader {
    fn ask(self) {
        if self.read.with_value(|read| read.is_asking) {
            return;
        }
        self.read.update_value(|read| read.is_asking = true);
        let call = CrewWorkGet {
            thread_id: self.board.chat.id(),
            id: self.id.get_value(),
            from: self.read.with_value(|read| read.from),
        };
        self.board.app.net.call_then(call, move |reply| {
            // Closed meanwhile.
            if self
                .read
                .try_update_value(|read| read.is_asking = false)
                .is_none()
            {
                return;
            }
            match reply {
                Ok(work) => self.take(work),
                Err(error) => self.state.get_value().fail_sync(error),
            }
        });
    }

    fn take(self, work: CrewWork) {
        let state = self.state.get_value();
        let is_first = state.phase.with_untracked(|phase| *phase != Phase::Ready);
        self.open.set(work.open);
        if is_first {
            self.cut.set(work.cut);
            self.prompt.set(work.prompt);
        }
        let mut changes = Vec::new();
        let mut seq = 0;
        self.read.update_value(|read| {
            read.from = next_from(&work.items, read.from);
            changes = at_the_top(work.items, &mut read.known);
            seq = read.changes;
            read.changes += if is_first { 0 } else { changes.len() as u64 };
        });
        if !is_first {
            for item in changes {
                seq += 1;
                state.apply(seq, ThreadChange::Item { item });
            }
            return;
        }
        let Some(thread) = self.board.chat.thread.get_untracked() else {
            return;
        };
        let crew = state.crew.get_untracked();
        state.snapshot(ThreadView {
            thread,
            seq,
            turns: Vec::new(),
            items: changes,
            has_older: false,
            requests: Vec::new(),
            queue: Vec::new(),
            crew,
        });
    }
}

#[component]
pub fn Whole(id: CrewId) -> impl IntoView {
    let board = Board::expect();
    let member = board.roster.member(&id);
    // A member that is tried again begins a new conversation.
    let attempt = Memo::new(move |_| member.map_or(1, |member| member.with(|m| m.attempt)));
    move || {
        attempt.track();
        view! { <Attempt id=id.clone()/> }
    }
}

#[component]
fn Attempt(id: CrewId) -> impl IntoView {
    let board = Board::expect();
    let app = board.app;
    let mut state = ThreadState::new(board.chat.id());
    // The subagents it called are members of the same crew.
    state.crew = board.chat.state().crew;
    let phase = RwSignal::from(state.phase.clone());
    // not translated
    let key = StoredValue::new(format!("crew {} whole prompt", super::board::name_of(&id)));
    let reader = Reader {
        board,
        id: StoredValue::new(id),
        state: StoredValue::new(state.clone()),
        read: StoredValue::default(),
        open: RwSignal::new(true),
        cut: RwSignal::new(false),
        prompt: RwSignal::new(None),
    };
    Chat::with(state, Memory::default());
    reader.ask();
    let is_live = move || app.net.status.get_untracked() == Connection::Live;
    let look = move || {
        let is_ready = phase.with_untracked(|phase| *phase == Phase::Ready);
        if is_ready && reader.open.get_untracked() && is_live() && !document().hidden() {
            reader.ask();
        }
    };
    if let Ok(timer) = set_interval_with_handle(look, PAUSE) {
        on_cleanup(move || timer.clear());
    }
    let retry = move |_| {
        phase.set(Phase::Loading);
        reader.ask();
    };
    let is_empty = {
        let rows = RwSignal::from(reader.state.get_value().rows);
        Memo::new(move |_| rows.with(Vec::is_empty))
    };
    move || {
        match phase.get() {
        Phase::Loading => view! {
            <div class="crew-waits" role="status">
                <span class="unseen">{t!("Loading its work", "Chargement de son travail")}</span>
                <Skeleton width="60%"/><Skeleton/><Skeleton width="80%"/>
            </div>
        }
        .into_any(),
        Phase::Failed(error) => view! {
            <div class="empty" role="alert">
                <h2>{t!("Could not load its work", "Impossible de charger son travail")}</h2>
                <p>{error.message}</p>
                <Button on:click=retry>{common::TRY_AGAIN.get()}</Button>
            </div>
        }
        .into_any(),
        Phase::Ready => view! {
            <Excerpt live=reader.open>
                {move || reader.prompt.get().map(|text| {
                    view! { <Told title={t!("What it was asked", "Sa consigne")} text key=key.get_value()/> }
                })}
                <Show when=move || reader.cut.get()>
                    <p class="crew-cut muted">{t!("It did so much that its first steps are left out.", "Il a tant fait que ses premières étapes sont omises.")}</p>
                </Show>
                <Show when=move || is_empty.get()>
                    <p class="muted">
                        {move || if reader.open.get() { t!("Nothing to show yet.", "Rien à montrer pour l’instant.") } else { t!("It left nothing to show.", "Il n’a rien laissé à montrer.") }}
                    </p>
                </Show>
            </Excerpt>
        }
        .into_any(),
    }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, ordinal: i64, parent: Option<&str>, streaming: bool) -> Item {
        Item {
            id: id.into(),
            turn_id: None,
            parent_id: parent.map(Into::into),
            ordinal,
            created_at: 0,
            ended_at: None,
            body: ItemBody::Assistant {
                text: "é".into(),
                streaming,
            },
        }
    }

    #[test]
    fn the_next_question_starts_at_the_first_open_row() {
        assert_eq!(next_from(&[], 4), 4);
        let done = item("a", 5, None, false);
        assert_eq!(next_from(std::slice::from_ref(&done), 0), 6);
        let rows = [done, item("b", 6, None, true), item("c", 7, None, false)];
        assert_eq!(next_from(&rows, 0), 6);
    }

    #[test]
    fn only_the_rows_of_its_subagents_have_a_parent() {
        let mut known = HashSet::new();
        let first = at_the_top(vec![item("a", 1, Some("me"), false)], &mut known);
        assert_eq!(first[0].parent_id, None);
        let next = vec![
            item("b", 2, Some("a"), false),
            item("c", 3, Some("me"), false),
        ];
        let next = at_the_top(next, &mut known);
        assert_eq!(next[0].parent_id, Some("a".into()));
        assert_eq!(next[1].parent_id, None);
    }
}
