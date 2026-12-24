//! Where messages are written. Styles: `styles/composer.css`.
//!
//! [`Composer`] is the field of an open thread and [`crate::new_thread::NewThread`] the one
//! of the start screen. Both are the same editor over a different destination.

pub mod attachments;
pub mod blocker;
pub mod draft;
pub mod editor;
pub mod files;
pub mod gate;
pub mod input;
pub mod mentions;
pub mod meter;
pub mod pickers;
pub mod recall;
pub mod text;
pub mod upload;

use crate::app::{App, use_app};
use crate::router::Route;
use crate::state::thread::ThreadState;
use blocker::Facts;
use draft::{Draft, EditEnd, Pending, SendState};
use editor::Editor;
use input::AppCommand;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{MessageSend, QueueEdit, ThreadFork, ThreadPatch, TurnInterrupt};
use rustycrew_proto::{
    Attachment, ItemBody, QueuedId, QueuedMessage, ReviewComment, RunConfig, ThreadId, TurnStatus,
};

/// A key that makes a retried `MessageSend` harmless.
pub fn client_key() -> String {
    let part = || (js_sys::Math::random() * f64::from(u32::MAX)) as u32;
    format!("{:x}-{:08x}{:08x}", crate::clock::now(), part(), part())
}

/// Puts a queued message in the field of its thread, to change it there. What was being
/// written comes back when the edit is saved or cancelled.
pub fn edit_queued(app: App, thread_id: &ThreadId, message: &QueuedMessage) {
    Draft::of_thread(thread_id.as_str()).edit_queued(message);
    app.commands.run("composer.focus");
}

/// The queued message the field of a thread holds now, if any.
pub fn queued_edit(thread_id: &ThreadId) -> Signal<Option<QueuedId>> {
    let editing = Draft::of_thread(thread_id.as_str()).editing;
    Signal::derive(move || editing.with(|edit| edit.as_ref().map(|edit| edit.id.clone())))
}

/// Gives up a change to a queued message.
pub fn cancel_queued_edit(thread_id: &ThreadId) {
    Draft::of_thread(thread_id.as_str()).stop_editing();
}

/// Puts a whole message back in the field of a thread, after what is written there: one the
/// user takes back from the conversation, for instance.
pub fn restore(
    app: App,
    thread_id: &ThreadId,
    text: &str,
    attachments: Vec<Attachment>,
    comments: Vec<ReviewComment>,
) {
    Draft::of_thread(thread_id.as_str()).restore(text, attachments, comments);
    app.commands.run("composer.focus");
}

/// Adds text to the message being written in a thread, on a line of its own.
pub fn append_text(thread_id: &ThreadId, text: &str) {
    Draft::of_thread(thread_id.as_str()).append_text(text);
}

/// Whether files are being dragged over the page. The composer takes them wherever they
/// are dropped.
pub fn dropping() -> ArcRwSignal<bool> {
    thread_local! {
        static DROPPING: ArcRwSignal<bool> = ArcRwSignal::new(false);
    }
    DROPPING.with(Clone::clone)
}

/// Adds a mention, a quote or any other text to the message being written on screen, in a
/// thread or for a new one, and goes to it.
pub fn insert(app: App, text: &str) {
    let draft = match app.router.workspace.get_untracked() {
        Route::Thread(id) => Draft::of_thread(id.as_str()),
        _ => match untrack(|| app.current_project()) {
            Some(project) => Draft::of_new_thread(&project),
            None => return,
        },
    };
    draft.insert_text(text);
    app.commands.run("composer.focus");
}

/// The commands that change what the next turn uses, shared by both screens. Gives the
/// command back when it is not one of them.
pub(crate) fn tune(
    app: App,
    command: AppCommand,
    config: Signal<RunConfig>,
    on_config: Callback<RunConfig>,
) -> Option<AppCommand> {
    let current = config.get_untracked();
    let agent = app.shell.agent_untracked(&current.agent);
    match command {
        AppCommand::Plan => {
            match agent {
                Some(agent) if agent.capabilities.plan => on_config.run(RunConfig {
                    plan: !current.plan,
                    ..current
                }),
                Some(agent) => app
                    .ui
                    .toasts
                    .info(format!("{} has no plan mode.", agent.name)),
                None => app.ui.toasts.info("Choose an agent first."),
            }
            None
        }
        AppCommand::Model(None) => {
            if !app.commands.run("composer.model") {
                app.ui
                    .toasts
                    .info("Choose the model with the picker below.");
            }
            None
        }
        AppCommand::Model(Some(query)) => {
            let found = agent.as_ref().and_then(|agent| {
                pickers::find_model(agent, &query)
                    .map(|model| pickers::with_model(&current, agent, Some(model.id.clone())))
            });
            match found {
                Some(next) => on_config.run(next),
                None => app
                    .ui
                    .toasts
                    .error(format!("No model matches \"{query}\".")),
            }
            None
        }
        other => Some(other),
    }
}

/// The message field of a thread. The root carries `data-keys="composer"`, which is how
/// shortcuts know where the focus is.
#[component]
pub fn Composer(state: ThreadState) -> impl IntoView {
    let app = use_app();
    let id = state.id.clone();
    let draft = Draft::of_thread(id.as_str());
    let thread = Memo::new({
        let id = id.clone();
        move |_| app.shell.thread(&id)
    });

    // What the next turn uses. The server has the last word: when it changes, so does this.
    let config = RwSignal::new(thread.get_untracked().map_or_else(
        || app.shell.settings.get_untracked().default_config,
        |t| t.config,
    ));
    Effect::new(move |_| {
        if let Some(thread) = thread.get() {
            config.set(thread.config);
        }
    });
    let on_config = Callback::new({
        let id = id.clone();
        move |next: RunConfig| {
            config.set(next.clone());
            app.prefs
                .update(|prefs| prefs.last_config = Some(next.clone()));
            app.patch(
                &id,
                ThreadPatch {
                    config: Some(next),
                    ..ThreadPatch::default()
                },
            );
        }
    });

    // Notes left on the diff move into the draft, which keeps them across reloads.
    Effect::new({
        let id = id.clone();
        move |_| {
            let waiting = app.review.comments(&id);
            if !waiting.is_empty() {
                let draft = Draft::of_thread(id.as_str());
                waiting
                    .iter()
                    .for_each(|comment| draft.add_comment(comment.clone()));
                app.review.sent(&id, &waiting);
            }
        }
    });

    let blocker = Memo::new(move |_| {
        let thread = thread.get();
        let project = thread
            .as_ref()
            .and_then(|thread| app.shell.project(&thread.project_id));
        let agent = config.with(|config| config.agent.clone());
        app.shell.agents.with(|agents| {
            blocker::find(&Facts {
                full_access: app.shell.full_access(),
                archived: thread.as_ref().is_some_and(|t| t.archived_at.is_some()),
                needs_project: false,
                project: project.as_ref(),
                agents,
                agent: &agent,
            })
        })
    });
    let running = Memo::new(move |_| thread.get().is_some_and(|thread| thread.status.is_busy()));
    let context = Signal::derive(move || thread.get().and_then(|thread| thread.context));
    let project_id = Signal::derive(move || thread.get().map(|thread| thread.project_id));

    // The message being changed can leave the queue: it was sent, or removed elsewhere.
    Effect::new({
        let (draft, queue) = (draft.clone(), state.queue.clone());
        move |_| {
            let editing = draft
                .editing
                .with(|edit| edit.as_ref().map(|edit| edit.id.clone()));
            let sending = draft.send.with(|state| *state == SendState::Sending);
            let gone = editing
                .is_some_and(|id| queue.with(|queue| queue.iter().all(|queued| queued.id != id)));
            if gone && !sending && draft.outlive_edit() == Some(EditEnd::Kept) {
                app.ui.toasts.info(
                    "That message left the queue before your change. Your version is still in the field.",
                );
            }
        }
    });

    let rows = state.rows.clone();
    let history = Callback::new(move |()| {
        rows.with_untracked(|rows| {
            rows.iter()
                .filter_map(|row| match row.body.get_untracked() {
                    ItemBody::User { text, .. } => Some(text),
                    _ => None,
                })
                .collect()
        })
    });

    let submit = Callback::new({
        let id = id.clone();
        move |pending: Pending| send(app, &id, pending)
    });
    let stop = Callback::new({
        let id = id.clone();
        move |()| {
            app.run(TurnInterrupt {
                thread_id: id.clone(),
            });
        }
    });

    let turns = state.turns;
    let command = Callback::new({
        let id = id.clone();
        move |command: AppCommand| {
            let Some(command) = tune(app, command, config.into(), on_config) else {
                return;
            };
            match command {
                AppCommand::New => {
                    let project = thread.get_untracked().map(|thread| thread.project_id);
                    app.router.go(Route::New { project });
                }
                AppCommand::Fork => fork(app, &id, &turns),
                AppCommand::Plan | AppCommand::Model(_) => {}
            }
        }
    });

    view! {
        <Editor
            draft project_id thread_id=Some(id) config on_config
            blocker running history context
            on_submit=submit on_stop=stop on_command=command
            send_label="Send"
        />
    }
}

/// Hands a frozen message to the server and follows it to the end, even if the thread is
/// left meanwhile: the draft is found again by its thread.
fn send(app: App, id: &ThreadId, pending: Pending) {
    let draft = Draft::of_thread(id.as_str());
    if let Some(queued) = draft
        .editing
        .with_untracked(|edit| edit.as_ref().map(|edit| edit.id.clone()))
    {
        save_queued(app, id, draft, queued, pending);
        return;
    }
    let reply = app.net.call(MessageSend {
        thread_id: id.clone(),
        client_key: pending.key.clone(),
        message: pending.message.clone(),
        delivery: pending.delivery,
    });
    let id = id.clone();
    spawn_local(async move {
        match reply.await {
            Ok(()) => draft.succeed(&pending),
            Err(error) => {
                draft.fail(&pending, &error);
                if !draft.is_shown() {
                    let title = app.shell.thread_untracked(&id).map_or_else(
                        || "a thread".to_owned(),
                        |thread| format!("\"{}\"", thread.title),
                    );
                    app.ui.toasts.error(format!(
                        "A message to {title} was not sent: {} It is kept in the thread.",
                        error.message
                    ));
                }
            }
        }
    });
}

/// Writes a changed message back into the queue.
fn save_queued(app: App, id: &ThreadId, draft: Draft, queued: QueuedId, pending: Pending) {
    let reply = app.net.call(QueueEdit {
        thread_id: id.clone(),
        id: queued,
        message: pending.message.clone(),
    });
    spawn_local(async move {
        match reply.await {
            Ok(_) => {
                draft.succeed(&pending);
                draft.stop_editing();
            }
            Err(error) => draft.fail(&pending, &error),
        }
    });
}

/// A new thread with the conversation up to the last finished turn.
fn fork(app: App, id: &ThreadId, turns: &leptos::prelude::ArcRwSignal<Vec<rustycrew_proto::Turn>>) {
    let last = turns.with_untracked(|turns| {
        turns
            .iter()
            .rev()
            .find(|turn| turn.status == TurnStatus::Completed)
            .map(|turn| turn.id.clone())
    });
    let Some(turn_id) = last else {
        app.ui
            .toasts
            .info("Nothing to fork yet: the thread has no finished turn.");
        return;
    };
    app.run_then(
        ThreadFork {
            id: id.clone(),
            turn_id,
        },
        move |thread| {
            app.shell.put_thread(thread.clone());
            app.router.go(Route::Thread(thread.id));
        },
    );
}
