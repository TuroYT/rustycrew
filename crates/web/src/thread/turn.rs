//! The two ends of a turn: the line that folds its work, and what can be done with its
//! answer. Styles: `styles/thread.css`.

use super::arrange::Head;
use super::chat::Chat;
use super::copy::CopyButton;
use super::tool::Counts;
use crate::clock::{Elapsed, Timestamp, duration, now, timestamp};
use crate::composer::client_key;
use crate::composer::meter::compact;
use crate::panel::Surface;
use crate::router::Route;
use crate::state::thread::Row;
use crate::ui::{
    Badge, BadgeKind, Button, Choice, Glyph, Icon, IconButton, Kind, Mark, MarkState, Question,
    Size,
};
use crate::usage::data::money;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{Delivery, MessageSend, ThreadFork, ThreadRevert};
use rustycrew_proto::*;
use std::sync::Arc;

/// For [`Elapsed`].
pub const NOT_YET: Option<Millis> = None;

/// `Worked for 3m 5s`
fn worked(head: &Head) -> String {
    let took = head.to.map(|end| duration((end - head.from).max(0)));
    let stopped = head.status == TurnStatus::Interrupted;
    match (took, stopped) {
        (Some(took), true) => format!("You stopped after {took}"),
        (None, true) => "You stopped this response".to_owned(),
        (Some(took), false) if head.continued => format!("Continued for {took}"),
        (None, false) if head.continued => "Continued".to_owned(),
        (Some(took), false) => format!("Worked for {took}"),
        (None, false) => "Worked".to_owned(),
    }
}

/// The tooltip of a finished turn.
fn cost(usage: &TokenUsage) -> String {
    let tokens = format!(
        "{} tokens: {} in, {} out, {} from cache",
        compact(usage.total()),
        compact(usage.input + usage.cache_write),
        compact(usage.output),
        compact(usage.cache_read),
    );
    match usage.cost_usd.filter(|cost| *cost > 0.0) {
        Some(cost) => format!("{tokens}. About {} at API prices", money(cost)),
        None => tokens,
    }
}

/// First `Working for`, then `Worked for`: the same line, so that nothing moves when the
/// turn ends.
#[component]
pub fn TurnHead(head: ArcRwSignal<Head>) -> impl IntoView {
    let chat = Chat::expect();
    let head = RwSignal::from(head);
    let usage = Memo::new(move |_| {
        let usage = chat.turn(&head.with(|head| head.turn.clone()))?.usage?;
        (usage.total() > 0).then(|| cost(&usage))
    });
    let rows = RwSignal::from(chat.state().rows);
    // Until the row that tells the steps is there.
    let preparing = Memo::new(move |_| {
        let is_setting_up = chat.thread.with(|thread| {
            thread
                .as_ref()
                .is_some_and(|t| t.reason == Some(StatusReason::SettingUp))
        });
        let is_setup = |body: &ItemBody| matches!(body, ItemBody::Setup { .. }) && body.is_open();
        is_setting_up && !rows.with(|rows| rows.iter().any(|row| row.body.with_untracked(is_setup)))
    });
    let toggle = move |_| {
        let (key, open) = head.with_untracked(|head| (head.key.clone(), head.open));
        chat.fold_turn(&key, !open);
    };
    move || {
        let head = head.get();
        if head.status == TurnStatus::Running {
            let from = head.from;
            return view! {
                <p class="turn-head" role="status">
                    <Mark state=MarkState::Working/>
                    {move || if preparing.get() {
                        view! { <span class="shine" data-text="Setting up worktree…">"Setting up worktree…"</span> }.into_any()
                    } else {
                        // The clock of the server may be ahead of this one.
                        let start = from.min(now());
                        view! { <span>"Working for "<Elapsed start end=NOT_YET/></span> }.into_any()
                    }}
                </p>
            }
            .into_any();
        }
        let label = worked(&head);
        let agents = (head.agents > 0 && !head.open).then(|| match head.agents {
            1 => " · 1 active agent".to_owned(),
            n => format!(" · {n} active agents"),
        });
        if !head.folds {
            return view! { <p class="turn-head" data-tip=usage>{label}{agents}</p> }.into_any();
        }
        let icon = if head.open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        view! {
            <div class="turn-head">
                <button
                    type="button" class="turn-fold" data-tip=usage
                    aria-expanded=if head.open { "true" } else { "false" } on:click=toggle
                >
                    {label}{agents}<Glyph icon/>
                </button>
                <span class="turn-time"><Timestamp at=head.from/></span>
            </div>
        }
        .into_any()
    }
}

/// Under the last answer of a finished turn.
#[component]
pub fn Footer(turn: TurnId, reply: Option<Arc<Row>>, apart: bool) -> impl IntoView {
    let chat = Chat::expect();
    let id = StoredValue::new(turn);
    let turn = Memo::new(move |_| chat.turn(&id.get_value()));
    let text = StoredValue::new(reply.map(|row| row.text.clone()));
    let read = move || {
        text.with_value(|text| text.as_ref().map(|text| text.get_untracked()))
            .unwrap_or_default()
    };
    let has_text = !read().trim().is_empty();
    let forking = RwSignal::new(false);
    let status = move || {
        turn.with(|turn| turn.as_ref().map(|turn| turn.status))
            .and_then(|status| match status {
                TurnStatus::Interrupted => Some(("Stopped", BadgeKind::Secondary)),
                TurnStatus::Failed => Some(("Failed", BadgeKind::Error)),
                TurnStatus::Completed | TurnStatus::Running | TurnStatus::Unknown => None,
            })
            .map(|(word, kind)| view! { <Badge kind small=true>{word}</Badge> })
    };
    view! {
        <footer class="turn-footer" class:always=apart>
            <Changed turn/>
            {has_text.then_some(status)}
            {has_text.then(|| view! {
                <span class="quiet">
                    <CopyButton label="Copy message" text=read/>
                    <Show when=move || chat.can_act()>
                        <IconButton
                            icon=Icon::GitFork label="Fork from this response" kind=Kind::GhostMuted size=Size::Xs
                            disabled=forking attr:aria-busy=move || forking.get().then_some("true")
                            on:click=move |_| fork(chat, id.get_value(), forking)
                        />
                        <IconButton
                            icon=Icon::Reply label="Reply to this response" kind=Kind::GhostMuted size=Size::Xs
                            on:click=move |_| quote(chat, &read())
                        />
                    </Show>
                </span>
            })}
            <span class="quiet">
                {move || turn.with(|turn| turn.as_ref().and_then(|turn| turn.ended_at)).map(|at| view! {
                    <Timestamp at/>
                })}
            </span>
        </footer>
    }
}

/// `3 files +12 -4`: opens what the turn changed.
#[component]
fn Changed(turn: Memo<Option<Turn>>) -> impl IntoView {
    let chat = Chat::expect();
    let changed = Memo::new(move |_| {
        turn.with(|turn| match turn.as_ref()?.checkpoint {
            Checkpoint::Ready {
                files,
                additions,
                deletions,
            } if files > 0 => Some((files, additions, deletions)),
            _ => None,
        })
    });
    let open = move |_| {
        if let Some(turn) = turn.get_untracked() {
            let scope = Some(DiffScope::Turn { turn_id: turn.id });
            crate::panel::open(chat.app, Surface::Diff { scope, path: None });
        }
    };
    move || {
        changed.get().map(|(files, added, removed)| {
            let count = match files {
                1 => "1 file".to_owned(),
                n => format!("{n} files"),
            };
            view! {
                <button type="button" class="turn-files" data-tip="Show what this turn changed" on:click=open>
                    <Glyph icon=Icon::FileDiff/>{count}<Counts added removed/>
                </button>
            }
        })
    }
}

/// Starts the next message with what is answered to.
pub fn quote(chat: Chat, text: &str) {
    crate::composer::insert(chat.app, &quoted(text));
}

fn quoted(text: &str) -> String {
    let lines: Vec<String> = text
        .trim()
        .lines()
        .map(|line| format!("> {line}").trim_end().to_owned())
        .collect();
    format!("{}\n\n", lines.join("\n"))
}

/// A new thread with the conversation up to and including this turn. It opens unless the
/// user went elsewhere meanwhile.
pub fn fork(chat: Chat, turn_id: TurnId, busy: RwSignal<bool>) {
    let (app, id) = (chat.app, chat.id());
    busy.set(true);
    let reply = app.net.call(ThreadFork {
        id: id.clone(),
        turn_id,
    });
    spawn_local(async move {
        match reply.await {
            Ok(thread) => {
                app.shell.put_thread(thread.clone());
                if app.router.thread_untracked() == Some(id) {
                    app.router.go(Route::Thread(thread.id));
                }
            }
            Err(error) => app
                .ui
                .toasts
                .error(format!("Failed to fork this response. {}", error.message)),
        }
        busy.try_set(false);
    });
}

/// Offers to go back to before a message, which returns to the message field.
pub fn ask_revert(chat: Chat, turn_id: TurnId) {
    let can_restore = chat.turns.with_untracked(|turns| {
        let turn = turns.iter().find(|turn| turn.id == turn_id);
        turn.is_some_and(|turn| matches!(turn.checkpoint, Checkpoint::Ready { .. }))
    });
    let go = move |restore_files: bool| {
        let turn_id = turn_id.clone();
        move || revert(chat, turn_id.clone(), restore_files)
    };
    let start =
        "Rewind chat to before this message. Your prompt and attachments return to the composer.";
    let (rest, mut choices) = if can_restore {
        (
            "“Revert files too” also undoes your own edits.",
            vec![Choice::quiet_danger("Revert files too", go(true))],
        )
    } else {
        (
            "The files stay as they are: there is no snapshot of them from before it.",
            Vec::new(),
        )
    };
    choices.push(Choice::primary("Revert and keep changes", go(false)));
    let question = Question::new("Edit from here?", format!("{start} {rest}"));
    chat.app.ui.ask(question, choices);
}

fn revert(chat: Chat, turn_id: TurnId, restore_files: bool) {
    let app = chat.app;
    let id = chat.id();
    // Before the rows go.
    let message = first_message(&chat, &turn_id);
    chat.rewinding.set(true);
    let reply = app.net.call(ThreadRevert {
        thread_id: id.clone(),
        turn_id,
        restore_files,
    });
    spawn_local(async move {
        match reply.await {
            Ok(()) => {
                if let Some(Said {
                    text,
                    attachments,
                    comments,
                    fresh,
                }) = message
                {
                    if fresh {
                        crate::composer::start_fresh(&id);
                    }
                    crate::composer::restore(app, &id, &text, attachments, comments);
                }
            }
            Err(error) => app.ui.toasts.error(error.message),
        }
        chat.rewinding.try_set(false);
    });
}

/// The agent could not go on: why, and a way to try again.
#[component]
pub fn Failure(turn: TurnId) -> impl IntoView {
    let chat = Chat::expect();
    let id = StoredValue::new(turn);
    let turn = Memo::new(move |_| chat.turn(&id.get_value()));
    let newest = Memo::new(move |_| {
        let last = chat
            .turns
            .with(|turns| turns.last().map(|turn| turn.id.clone()));
        chat.can_act() && !chat.status().is_busy() && last == Some(id.get_value())
    });
    // Not twice for one press: the thread takes a moment to become busy.
    let sent = RwSignal::new(false);
    let retry = move |_| match first_message(&chat, &id.get_value()) {
        Some(message) => send_again(&chat, message, sent),
        None => chat.app.ui.toasts.error(
            "The message of this turn is no longer loaded. Send it again from the field below.",
        ),
    };
    let format = chat.app.prefs.memo(|prefs| prefs.time_format);
    move || {
        turn.get().map(|turn| {
            let at = |at| timestamp(now(), at, format.get());
            let Trouble { title, text, look } = trouble(&turn, at);
            view! {
                <section class=format!("failure {}", look.class()) role="status">
                    <header>
                        {match look.mark() {
                            Some(state) => view! { <Mark state/> }.into_any(),
                            None => view! { <Glyph icon=Icon::CircleStop/> }.into_any(),
                        }}
                        <strong dir="auto">{title}</strong>
                        {turn.ended_at.map(|at| view! { <span class="failure-time"><Timestamp at/></span> })}
                    </header>
                    {text.map(|text| view! { <p dir="auto">{text}</p> })}
                    <Show when=move || newest.get()>
                        <Button kind=Kind::Outline size=Size::Xs icon=Icon::RotateCcw busy=sent on:click=retry>
                            "Retry"
                        </Button>
                    </Show>
                </section>
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Error,
    Warning,
    Quiet,
}

impl Look {
    fn class(self) -> &'static str {
        match self {
            Self::Error => "failure-error",
            Self::Warning => "failure-warning",
            Self::Quiet => "",
        }
    }

    /// The same as that of the thread in the list.
    fn mark(self) -> Option<MarkState> {
        match self {
            Self::Error => Some(MarkState::Failed),
            Self::Warning => Some(MarkState::Limited),
            Self::Quiet => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Trouble {
    title: String,
    text: Option<String>,
    look: Look,
}

fn trouble(turn: &Turn, at: impl Fn(Millis) -> String) -> Trouble {
    let text = turn.error.clone().filter(|error| !error.trim().is_empty());
    if turn.status == TurnStatus::Interrupted {
        return Trouble {
            title: "Run interrupted".to_owned(),
            text,
            look: Look::Quiet,
        };
    }
    let class = turn.failure.as_ref().map(|failure| failure.class);
    let title = match class {
        Some(FailureClass::UsageLimit) => {
            let retry_at = turn.failure.as_ref().and_then(|failure| failure.retry_at);
            let title = match retry_at {
                Some(time) => format!("Usage limit reached. Retry after {}.", at(time)),
                None => "Usage limit reached.".to_owned(),
            };
            return Trouble {
                title,
                text,
                look: Look::Warning,
            };
        }
        Some(FailureClass::Auth) => "The agent is not signed in",
        Some(FailureClass::Network) => "Connection to the provider failed",
        Some(FailureClass::Other) | None => "The agent stopped on an error",
    };
    Trouble {
        title: title.to_owned(),
        text: text.or_else(|| Some("It did not say why.".to_owned())),
        look: Look::Error,
    }
}

fn send_again(chat: &Chat, message: Said, busy: RwSignal<bool>) {
    busy.set(true);
    let reply = chat.app.net.call(MessageSend {
        thread_id: chat.id(),
        client_key: client_key(),
        message: MessageInput {
            text: message.text,
            attachments: message.attachments.into_iter().map(|f| f.id).collect(),
            comments: message.comments,
            fresh: message.fresh,
        },
        delivery: Delivery::Queue,
    });
    let toasts = chat.app.ui.toasts;
    spawn_local(async move {
        if let Err(error) = reply.await {
            toasts.error(error.message);
        }
        busy.try_set(false);
    });
}

/// A message of the user, as it can be written again.
struct Said {
    text: String,
    attachments: Vec<Attachment>,
    comments: Vec<ReviewComment>,
    fresh: bool,
}

/// The message that started a turn.
fn first_message(chat: &Chat, turn: &TurnId) -> Option<Said> {
    chat.state().rows.with_untracked(|rows| {
        rows.iter()
            .filter(|row| row.turn_id.as_ref() == Some(turn) && row.parent_id.is_none())
            .find_map(|row| match row.body.get_untracked() {
                ItemBody::User {
                    text,
                    attachments,
                    comments,
                    fresh,
                    ..
                } => Some(Said {
                    text,
                    attachments,
                    comments,
                    fresh,
                }),
                _ => None,
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(status: TurnStatus, to: Option<Millis>, continued: bool) -> Head {
        Head {
            key: String::new(),
            turn: "a".into(),
            status,
            continued,
            from: 1_000,
            to,
            folds: true,
            open: false,
            agents: 0,
        }
    }

    #[test]
    fn a_turn_says_how_long_it_took() {
        use TurnStatus::*;
        for (status, to, continued, expected) in [
            (Completed, Some(4_000), false, "Worked for 3.0s"),
            (Completed, None, false, "Worked"),
            (Failed, Some(66_000), false, "Worked for 1m 5s"),
            (Completed, Some(66_000), true, "Continued for 1m 5s"),
            (Interrupted, Some(1_000), false, "You stopped after 0ms"),
            (Interrupted, None, false, "You stopped this response"),
            // A clock that went backwards.
            (Completed, Some(0), false, "Worked for 0ms"),
        ] {
            assert_eq!(worked(&head(status, to, continued)), expected);
        }
    }

    #[test]
    fn quotes_keep_their_lines() {
        assert_eq!(quoted(" a\n\né \n"), "> a\n>\n> é\n\n");
    }

    fn failed(class: Option<FailureClass>, retry_at: Option<Millis>, error: &str) -> Turn {
        Turn {
            id: "a".into(),
            thread_id: "t".into(),
            ordinal: 1,
            status: TurnStatus::Failed,
            error: Some(error.to_owned()),
            failure: class.map(|class| TurnFailure { class, retry_at }),
            config: Settings::default().default_config,
            started_at: 0,
            ended_at: None,
            usage: None,
            checkpoint: Checkpoint::Pending,
        }
    }

    #[test]
    fn failures_say_what_to_expect() {
        let at = |at: Millis| format!("<{at}>");
        let limit = trouble(&failed(Some(FailureClass::UsageLimit), Some(5), "é"), at);
        assert_eq!(limit.title, "Usage limit reached. Retry after <5>.");
        assert_eq!(
            (limit.text.as_deref(), limit.look),
            (Some("é"), Look::Warning)
        );
        let limit = trouble(&failed(Some(FailureClass::UsageLimit), None, ""), at);
        assert_eq!(limit.title, "Usage limit reached.");
        assert_eq!(limit.text, None);
        let other = trouble(&failed(None, None, " "), at);
        assert_eq!(other.look, Look::Error);
        assert_eq!(other.text.as_deref(), Some("It did not say why."));
        let mut stopped = failed(None, None, "");
        stopped.status = TurnStatus::Interrupted;
        assert_eq!(trouble(&stopped, at).title, "Run interrupted");
    }
}
