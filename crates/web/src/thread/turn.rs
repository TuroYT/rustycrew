//! The end of a turn: what it took, what it changed, and what can be done with it.
//! Styles: `styles/thread.css`.

use super::chat::Chat;
use super::tool::Counts;
use crate::clock::duration;
use crate::composer::client_key;
use crate::composer::meter::compact;
use crate::panel::Surface;
use crate::router::Route;
use crate::state::thread::Row;
use crate::ui::{Button, Choice, Glyph, Icon, IconButton, Question, copy};
use crate::usage::data::money;
use leptos::prelude::*;
use rustycrew_proto::rpc::{Delivery, MessageSend, ThreadFork, ThreadRevert};
use rustycrew_proto::*;

/// `Worked for 3m 5s`
fn summary(turn: &Turn) -> String {
    let took = turn.ended_at.map(|end| duration(end - turn.started_at));
    let (verb, alone) = match turn.status {
        TurnStatus::Interrupted => ("Stopped after", "Stopped"),
        TurnStatus::Failed => ("Failed after", "Failed"),
        TurnStatus::Completed | TurnStatus::Running => ("Worked for", "Done"),
    };
    took.map_or_else(|| alone.to_owned(), |took| format!("{verb} {took}"))
}

/// The lines of the tooltip on the tokens.
fn tokens(usage: &TokenUsage) -> String {
    format!(
        "Input {}, output {}, read from cache {}, written to cache {}",
        compact(usage.input),
        compact(usage.output),
        compact(usage.cache_read),
        compact(usage.cache_write),
    )
}

/// The row under a finished turn. Empty while it runs.
#[component]
pub fn TurnEnd(turn: TurnId) -> impl IntoView {
    let chat = Chat::expect();
    let turn = Memo::new(move |_| {
        chat.turns
            .with(|turns| turns.iter().find(|known| known.id == turn).cloned())
            .filter(|turn| turn.status != TurnStatus::Running)
    });
    move || {
        turn.get().map(|turn| {
            view! {
                <footer class="item turn-end">
                    {(turn.status == TurnStatus::Failed).then(|| view! { <Failure turn=turn.clone()/> })}
                    <Facts turn/>
                </footer>
            }
        })
    }
}

#[component]
fn Facts(turn: Turn) -> impl IntoView {
    let chat = Chat::expect();
    let id = StoredValue::new(turn.id.clone());
    let usage = turn.usage.filter(|usage| usage.total() > 0);
    let cost = usage
        .and_then(|usage| usage.cost_usd)
        .filter(|cost| *cost > 0.0);
    let changed = match turn.checkpoint {
        Checkpoint::Ready {
            files,
            additions,
            deletions,
        } if files > 0 => Some((files, additions, deletions)),
        _ => None,
    };
    let show_changes = move |_| {
        let scope = Some(DiffScope::Turn {
            turn_id: id.get_value(),
        });
        crate::panel::open(chat.app, Surface::Diff { scope, path: None });
    };
    let can_restore = matches!(turn.checkpoint, Checkpoint::Ready { .. });
    let answer = move |_| match last_answer(&chat, &id.get_value()) {
        Some(text) => copy(chat.app, text, "Answer"),
        None => chat.app.ui.toasts.info("This turn has no answer to copy"),
    };
    let idle = Memo::new(move |_| chat.can_act() && !chat.status().is_busy());
    view! {
        <span class="facts">
            <span>{summary(&turn)}</span>
            {usage.map(|usage| view! {
                <span data-tip=tokens(&usage)>{format!("{} tokens", compact(usage.total()))}</span>
            })}
            {cost.map(|cost| view! { <span data-tip="Estimate at API prices">{money(cost)}</span> })}
            {changed.map(|(files, added, removed)| view! {
                <button type="button" class="facts-files" data-tip="Show what this turn changed" on:click=show_changes>
                    <Glyph icon=Icon::FileDiff/>
                    {if files == 1 { "1 file".to_owned() } else { format!("{files} files") }}
                    " "
                    <Counts added removed/>
                </button>
            })}
        </span>
        <span class="turn-actions">
            <IconButton icon=Icon::Copy label="Copy the answer" on:click=answer/>
            <Show when=move || chat.can_act()>
                <IconButton
                    icon=Icon::GitFork label="Fork from here"
                    on:click=move |_| fork(&chat, id.get_value())
                />
            </Show>
            <Show when=move || idle.get()>
                <IconButton
                    icon=Icon::Undo2 label="Go back to before this turn"
                    on:click=move |_| ask_revert(chat, id.get_value(), can_restore)
                />
            </Show>
        </span>
    }
}

/// A new thread with the conversation up to and including this turn.
pub fn fork(chat: &Chat, turn_id: TurnId) {
    let app = chat.app;
    let call = ThreadFork {
        id: chat.id(),
        turn_id,
    };
    app.run_then(call, move |thread| {
        app.shell.put_thread(thread.clone());
        app.router.go(Route::Thread(thread.id));
    });
}

fn ask_revert(chat: Chat, turn_id: TurnId, can_restore: bool) {
    let go = move |restore_files: bool| {
        let turn_id = turn_id.clone();
        move || revert(chat, turn_id.clone(), restore_files)
    };
    let gone = "This message and everything after it leave the conversation for good. Your message goes back to the field below.";
    if can_restore {
        let body = format!(
            "{gone} The files can also return to how they were before this turn, which undoes every later change in the folder, yours included. Commits stay."
        );
        let choices = vec![
            Choice::secondary("Go back, keep files", go(false)),
            Choice::danger("Go back and restore files", go(true)),
        ];
        chat.app
            .ui
            .ask(Question::new("Go back to before this turn?", body), choices);
    } else {
        let body = format!(
            "{gone} The files stay as they are: there is no snapshot of them from before this turn."
        );
        let choices = vec![Choice::danger("Go back, keep files", go(false))];
        chat.app
            .ui
            .ask(Question::new("Go back to before this turn?", body), choices);
    }
}

fn revert(chat: Chat, turn_id: TurnId, restore_files: bool) {
    let app = chat.app;
    // Before the rows go.
    let asked = first_message(&chat, &turn_id).map(|message| message.text);
    let id = chat.id();
    let call = ThreadRevert {
        thread_id: id.clone(),
        turn_id,
        restore_files,
    };
    app.run_then(call, move |()| {
        if let Some(text) = asked.filter(|text| !text.trim().is_empty()) {
            crate::composer::append_text(&id, &text);
        }
        app.ui.toasts.info(if restore_files {
            "Back to before that turn, files included"
        } else {
            "Back to before that turn"
        });
    });
}

/// The agent could not go on: why, and a way to try again.
#[component]
fn Failure(turn: Turn) -> impl IntoView {
    let chat = Chat::expect();
    let id = StoredValue::new(turn.id.clone());
    let error = turn
        .error
        .filter(|error| !error.trim().is_empty())
        .unwrap_or_else(|| "The agent stopped without saying why.".to_owned());
    let newest = Memo::new(move |_| {
        let last = chat
            .turns
            .with(|turns| turns.last().map(|turn| turn.id.clone()));
        chat.can_act() && !chat.status().is_busy() && last == Some(id.get_value())
    });
    // Not twice for one press: the thread takes a moment to become busy.
    let sent = RwSignal::new(false);
    let retry = move |_| {
        if let Some(message) = first_message(&chat, &id.get_value()) {
            sent.set(true);
            send_again(&chat, message, sent);
        } else {
            chat.app.ui.toasts.error(
                "The message of this turn is no longer loaded. Send it again from the field below.",
            );
        }
    };
    view! {
        <div class="failure">
            <Glyph icon=Icon::TriangleAlert/>
            <p dir="auto">{error}</p>
            <Show when=move || newest.get()>
                <Button icon=Icon::RefreshCw busy=sent on:click=retry>"Send the message again"</Button>
            </Show>
        </div>
    }
}

fn send_again(chat: &Chat, message: MessageInput, busy: RwSignal<bool>) {
    let reply = chat.app.net.call(MessageSend {
        thread_id: chat.id(),
        client_key: client_key(),
        message,
        delivery: Delivery::Queue,
    });
    let toasts = chat.app.ui.toasts;
    leptos::task::spawn_local(async move {
        if let Err(error) = reply.await {
            toasts.error(error.message);
        }
        busy.try_set(false);
    });
}

/// The rows of a turn that belong to the main agent, oldest first.
fn rows_of(chat: &Chat, turn: &TurnId) -> Vec<std::sync::Arc<Row>> {
    chat.state().rows.with_untracked(|rows| {
        rows.iter()
            .filter(|row| row.turn_id.as_ref() == Some(turn) && row.parent_id.is_none())
            .cloned()
            .collect()
    })
}

/// The message that started a turn.
fn first_message(chat: &Chat, turn: &TurnId) -> Option<MessageInput> {
    rows_of(chat, turn)
        .iter()
        .find_map(|row| match row.body.get_untracked() {
            ItemBody::User {
                text,
                attachments,
                comments,
                ..
            } => Some(MessageInput {
                text,
                attachments: attachments.into_iter().map(|file| file.id).collect(),
                comments,
            }),
            _ => None,
        })
}

/// The last thing the agent wrote in a turn.
fn last_answer(chat: &Chat, turn: &TurnId) -> Option<String> {
    rows_of(chat, turn).iter().rev().find_map(|row| {
        let answer = row
            .body
            .with_untracked(|body| matches!(body, ItemBody::Assistant { .. }));
        let text = row.text.get_untracked();
        (answer && !text.trim().is_empty()).then_some(text)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(status: TurnStatus, ended_at: Option<Millis>) -> Turn {
        Turn {
            id: "a".into(),
            thread_id: "t".into(),
            ordinal: 1,
            status,
            error: None,
            config: RunConfig {
                agent: "claude".into(),
                model: None,
                effort: None,
                mode: PermissionMode::default(),
                plan: false,
            },
            started_at: 1_000,
            ended_at,
            usage: None,
            checkpoint: Checkpoint::Pending,
            failure: None,
        }
    }

    #[test]
    fn a_turn_says_how_it_ended() {
        for (status, ended, expected) in [
            (TurnStatus::Completed, Some(4_000), "Worked for 3.0s"),
            (TurnStatus::Interrupted, Some(1_000), "Stopped after 0ms"),
            (TurnStatus::Failed, Some(66_000), "Failed after 1m 5s"),
            (TurnStatus::Failed, None, "Failed"),
            // A clock that went backwards.
            (TurnStatus::Completed, Some(0), "Worked for 0ms"),
        ] {
            assert_eq!(summary(&turn(status, ended)), expected);
        }
    }
}
