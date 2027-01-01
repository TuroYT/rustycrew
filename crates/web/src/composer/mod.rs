//! Where messages are written. Styles: `styles/composer.css`.
//!
//! [`Composer`] is the field of an open thread and [`crate::new_thread::NewThread`] the one
//! of the start screen. Both are the same editor over a different destination.

pub mod attachments;
mod banner;
pub mod blocker;
mod branches;
pub mod config;
pub mod desk;
mod dictate;
mod dock;
pub mod draft;
pub mod editor;
mod effort;
pub mod field;
pub mod files;
pub mod gate;
mod guard;
pub mod input;
mod intake;
mod keys;
mod limits;
pub mod markup;
mod mentions;
mod menu;
pub mod meter;
mod models;
mod permissions;
mod question;
pub mod recall;
mod send;
mod shelf;
mod shrink;
mod stash;
pub mod strip;
pub mod text;
mod ultracode;
pub mod upload;

pub use branches::{BranchButton, FromRemote};
pub use desk::After;
pub use dock::{arrive_focused, remember_place};

use crate::app::{App, use_app};
use crate::router::Route;
use crate::state::thread::ThreadState;
use blocker::Facts;
use desk::Answering;
use draft::{Draft, EditEnd, Pending, SendState};
use editor::{Editor, InThread, Wanted};
use input::AppCommand;
use leptos::prelude::*;
use leptos::task::spawn_local;
use question::{Asked, Quiz};
use rustycrew_i18n::{t, tf};
use rustycrew_proto::rpc::{
    MessageSend, QueueEdit, QueueResume, RequestRespond, ThreadFork, ThreadPatch, TurnInterrupt,
};
use rustycrew_proto::{
    Attachment, ItemBody, QueuedId, QueuedMessage, Request, RequestAnswer, RequestBody, RequestId,
    ReviewComment, RunConfig, Thread, ThreadId, Turn, TurnStatus,
};
use send::Stopper;
use strip::ThreadStrip;
use wasm_bindgen::JsCast;

/// Gives the focus to the first element of the page that matches.
fn focus_first(selector: &str) {
    let found = document().query_selector(selector).ok().flatten();
    let found = found.and_then(|found| found.dyn_into().ok());
    crate::ui::refocus(found.as_ref());
}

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

/// The next message of the thread starts a new session of its agent.
pub fn start_fresh(thread_id: &ThreadId) {
    Draft::of_thread(thread_id.as_str()).fresh.set(true);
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
        Route::New { project } => match crate::new_thread::project_of(app, project.as_ref()) {
            Some(project) => Draft::of_new_thread(&project.id),
            None => return,
        },
        _ => return,
    };
    draft.insert_text(text);
    app.commands.run("composer.focus");
}

/// Adds text to the message being written in a thread, and goes to it. The field that takes the
/// focus is that of the conversation `app` belongs to.
pub fn insert_in(app: App, thread_id: &ThreadId, text: &str) {
    Draft::of_thread(thread_id.as_str()).insert_text(text);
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
                Some(agent) => app.ui.toasts.info(tf!(
                    "{} has no plan mode.",
                    "{} n’a pas de mode plan.",
                    agent.name
                )),
                None => app
                    .ui
                    .toasts
                    .info(t!("Choose an agent first.", "Choisissez d’abord un agent.")),
            }
            None
        }
        AppCommand::Model(None) => {
            app.commands.run("composer.model");
            None
        }
        AppCommand::Model(Some(query)) => {
            let found = agent.as_ref().and_then(|agent| {
                config::find_model(agent, &query)
                    .map(|model| config::with_model(&current, agent, Some(model.id.clone())))
            });
            match found {
                Some(next) => on_config.run(next),
                None => app.ui.toasts.error(tf!(
                    "No model matches \"{query}\".",
                    "Aucun modèle ne correspond à « {query} »."
                )),
            }
            None
        }
        other => Some(other),
    }
}

/// What the next turn of a thread uses. The server has the last word: when it changes, so
/// does this.
fn thread_config(
    app: App,
    id: ThreadId,
    thread: Memo<Option<Thread>>,
) -> (RwSignal<RunConfig>, Callback<RunConfig>) {
    let config = RwSignal::new(thread.get_untracked().map_or_else(
        || app.shell.settings.get_untracked().default_config,
        |thread| thread.config,
    ));
    let sent = Memo::new(move |_| thread.with(|t| t.as_ref().map(|thread| thread.config.clone())));
    Effect::new(move |_| {
        if let Some(sent) = sent.get() {
            config.set(sent);
        }
    });
    let on_config = Callback::new(move |next: RunConfig| {
        config.set(next.clone());
        app.prefs
            .update(|prefs| prefs.last_config = Some(next.clone().for_another_thread()));
        app.patch(
            &id,
            ThreadPatch {
                config: Some(next),
                ..ThreadPatch::default()
            },
        );
    });
    (config, on_config)
}

/// Moves the notes left on the diff into the draft, which keeps them across reloads.
fn follow_review(app: App, id: ThreadId) {
    Effect::new(move |_| {
        let waiting = app.review.comments(&id);
        if !waiting.is_empty() {
            let draft = Draft::of_thread(id.as_str());
            waiting
                .iter()
                .for_each(|comment| draft.add_comment(comment.clone()));
            app.review.sent(&id, &waiting);
        }
    });
}

/// The message being changed can leave the queue: it was sent, or removed elsewhere.
fn follow_queue(app: App, draft: &Draft, queue: ArcRwSignal<Vec<QueuedMessage>>) {
    let draft = draft.clone();
    Effect::new(move |_| {
        let editing = draft
            .editing
            .with(|edit| edit.as_ref().map(|edit| edit.id.clone()));
        let sending = draft.send.with(|state| *state == SendState::Sending);
        let gone = editing
            .is_some_and(|id| queue.with(|queue| queue.iter().all(|queued| queued.id != id)));
        if gone && !sending && draft.outlive_edit() == Some(EditEnd::Kept) {
            app.ui.toasts.info(
                t!("That message left the queue before your change. Your version is still in the field.", "Ce message a quitté la file d’attente avant votre modification. Votre version reste dans la zone de saisie."),
            );
        }
    });
}

/// The oldest request that a message answers: a yes or no, or a plan. Questions have their
/// own drawer and come first.
fn wanted(requests: &[Request]) -> Option<(RequestId, Wanted)> {
    requests.iter().find_map(|request| {
        let wanted = match request.body {
            RequestBody::Approval { .. } => Wanted::Approval,
            RequestBody::Plan { .. } => Wanted::Plan,
            RequestBody::Questions { .. } | RequestBody::Secret { .. } | RequestBody::Unknown => {
                return None;
            }
        };
        Some((request.id.clone(), wanted))
    })
}

fn asked(requests: &[Request]) -> Option<Asked> {
    requests.iter().find_map(|request| match &request.body {
        RequestBody::Questions { questions } if !questions.is_empty() => Some(Asked {
            id: request.id.clone(),
            questions: questions.clone(),
        }),
        _ => None,
    })
}

/// The questions of the agent, answered from the composer.
fn answering(app: App, id: &ThreadId, requests: RwSignal<Vec<Request>>) -> Answering {
    let quiz = Quiz::new(Memo::new(move |_| {
        requests.with(|requests| asked(requests))
    }));
    let id = id.clone();
    let thread = id.clone();
    let respond = move |answer: RequestAnswer| {
        let asked = quiz
            .asked
            .with_untracked(|asked| asked.as_ref().map(|asked| asked.id.clone()));
        let Some(request_id) = asked.filter(|_| !quiz.busy.get_untracked()) else {
            return;
        };
        quiz.busy.set(true);
        let reply = app.net.call(RequestRespond {
            thread_id: id.clone(),
            request_id,
            answer,
            within_ms: None,
        });
        spawn_local(async move {
            // Once answered, the request leaves the list and the drawer goes with it.
            if let Err(error) = reply.await {
                let _ = quiz.busy.try_set(false);
                app.ui.toasts.error(tf!(
                    "The answer was not sent: {}",
                    "La réponse n’a pas été envoyée : {}",
                    error.message
                ));
            }
        });
    };
    let dismiss = respond.clone();
    Answering {
        quiz,
        can_answer: Signal::derive(move || app.shell.full_access() && app.net.is_live()),
        on_answers: Callback::new(move |()| {
            let respond = respond.clone();
            guard::answers(app, thread.clone(), quiz.all(), quiz.busy, move |answers| {
                respond(RequestAnswer::Answers { answers });
            });
        }),
        on_dismiss: Callback::new(move |()| dismiss(RequestAnswer::Deny { feedback: None })),
    }
}

/// The message field of a thread. The root carries `data-keys="composer"`, which is how
/// shortcuts know where the focus is.
#[component]
pub fn Composer(state: ThreadState) -> impl IntoView {
    let app = use_app();
    let is_side = app.commands.is_beside();
    let id = state.id.clone();
    let draft = Draft::of_thread(id.as_str());
    let thread = Memo::new({
        let id = id.clone();
        move |_| app.shell.thread(&id)
    });
    let (config, on_config) = thread_config(app, id.clone(), thread);
    follow_review(app, id.clone());
    follow_queue(app, &draft, state.queue.clone());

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
    let busy = Memo::new(move |_| {
        thread.with(|thread| thread.as_ref().is_some_and(|t| t.status.is_busy()))
    });
    let stop = Callback::new({
        let id = id.clone();
        move |()| {
            app.run(TurnInterrupt {
                thread_id: id.clone(),
            });
        }
    });
    let resume = Callback::new({
        let id = id.clone();
        move |()| {
            app.run(QueueResume {
                thread_id: id.clone(),
            });
        }
    });
    let requests = RwSignal::from(state.requests.clone());
    let in_thread = InThread {
        paused: Signal::derive(move || {
            thread.with(|thread| thread.as_ref().is_some_and(|thread| thread.queue_paused))
        }),
        wanted: Signal::derive(move || {
            requests.with(|requests| wanted(requests).map(|(_, wanted)| wanted))
        }),
        answering: answering(app, &id, requests),
        stopper: Stopper::new(busy.into(), stop),
        on_resume: resume,
        context: Signal::derive(move || {
            thread.with(|thread| thread.as_ref().and_then(|thread| thread.context))
        }),
    };

    let rows = state.rows.clone();
    let history = Callback::new(move |()| {
        rows.with_untracked(|rows| {
            let sent = rows
                .iter()
                .filter_map(|row| match row.body.get_untracked() {
                    ItemBody::User { text, .. } => Some(text),
                    _ => None,
                });
            sent.collect()
        })
    });
    let submit = Callback::new({
        let id = id.clone();
        let declined = StoredValue::new(None::<(String, RequestId)>);
        move |(pending, after): (Pending, After)| {
            let open = requests.with_untracked(|requests| wanted(requests));
            submit(app, &id, pending, open, declined);
            if after == After::Next {
                app.commands.run("thread.next");
            }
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
                    let project =
                        thread.with_untracked(|t| t.as_ref().map(|t| t.project_id.clone()));
                    app.router.go(Route::New { project });
                }
                AppCommand::Fork if is_side => app.ui.toasts.info(t!(
                    "A side conversation cannot be forked. Fork its thread instead.",
                    "Une conversation à côté ne se bifurque pas. Bifurquez plutôt son fil."
                )),
                AppCommand::Fork => fork(app, &id, &turns),
                AppCommand::Side(ask) if is_side => {
                    // What was asked stays in the field, ready to be sent here.
                    restore(app, &id, &ask.text, ask.attachments, ask.comments);
                    app.ui.toasts.info(t!(
                        "This already is a side conversation: ask here.",
                        "C’est déjà une conversation à côté : demandez ici."
                    ));
                }
                AppCommand::Side(ask) => crate::panel::side::start(app, &id, ask),
                AppCommand::Clear if turns.with_untracked(Vec::is_empty) => {
                    app.ui.toasts.info(t!(
                        "This thread already starts afresh.",
                        "Ce fil repart déjà de zéro."
                    ));
                }
                AppCommand::Clear => start_fresh(&id),
                AppCommand::Plan | AppCommand::Model(_) | AppCommand::UsageLimits => {}
            }
        }
    });
    let label = Signal::derive(move || {
        let title = thread.with(|thread| thread.as_ref().map(|thread| thread.title.clone()));
        title.map_or_else(
            || t!("Message", "Message").to_owned(),
            |title| tf!("Message {title}", "Écrire à {title}"),
        )
    });
    let has_strip = Memo::new(move |_| {
        // A side conversation works where its thread does.
        !is_side
            && app.prefs.with(|prefs| prefs.composer_context)
            && thread.with(|thread| {
                let project = thread
                    .as_ref()
                    .and_then(|t| app.shell.project(&t.project_id));
                project.is_some_and(|project| project.is_git)
            })
    });
    let read_only = Signal::derive(move || !app.shell.full_access());
    if !is_side {
        dock::arrive();
        arrive_focused(app);
    }

    view! {
        <Editor
            draft project_id=Signal::derive(move || {
                thread.with(|thread| thread.as_ref().map(|thread| thread.project_id.clone()))
            })
            thread_id=Some(id) config on_config blocker history
            on_submit=submit on_command=command in_thread=Some(in_thread) label
            strip=move || view! {
                <Show when=move || has_strip.get()><ThreadStrip thread disabled=read_only/></Show>
            }
        />
    }
}

/// Hands a frozen message to whoever waits for it: the queue it came from, the agent that
/// asked for a yes, or the thread.
fn submit(
    app: App,
    id: &ThreadId,
    pending: Pending,
    open: Option<(RequestId, Wanted)>,
    declined: StoredValue<Option<(String, RequestId)>>,
) {
    let draft = Draft::of_thread(id.as_str());
    let editing = draft
        .editing
        .with_untracked(|edit| edit.as_ref().map(|edit| edit.id.clone()));
    if let Some(queued) = editing {
        save_queued(app, id, draft, queued, pending);
        return;
    }
    // A refusal whose answer was lost, and whose request is gone: it arrived.
    let arrived = declined.with_value(|declined| {
        declined.as_ref().is_some_and(|(key, request)| {
            *key == pending.key && open.as_ref().is_none_or(|(open, _)| open != request)
        })
    });
    if arrived {
        draft.succeed(&pending);
        return;
    }
    match open {
        Some((request, wanted)) => {
            declined.set_value(Some((pending.key.clone(), request.clone())));
            decline(app, id, draft, request, wanted, pending);
        }
        None => send(app, id, draft, pending),
    }
}

/// The refusal a message stands for. Files and notes cannot go with it: the message then
/// follows as one of its own.
fn refusal(wanted: Wanted, pending: &Pending) -> (RequestAnswer, bool) {
    let message = &pending.message;
    let text_only = message.attachments.is_empty() && message.comments.is_empty();
    let text = message.text.trim().to_owned();
    let answer = match wanted {
        Wanted::Approval => RequestAnswer::Deny {
            feedback: text_only.then_some(text),
        },
        Wanted::Plan => RequestAnswer::RejectPlan { feedback: text },
    };
    (answer, !text_only)
}

fn decline(
    app: App,
    id: &ThreadId,
    draft: Draft,
    request_id: RequestId,
    wanted: Wanted,
    pending: Pending,
) {
    let (answer, follows) = refusal(wanted, &pending);
    let reply = app.net.call(RequestRespond {
        thread_id: id.clone(),
        request_id,
        answer,
        within_ms: None,
    });
    let id = id.clone();
    spawn_local(async move {
        match reply.await {
            Ok(()) if follows => send(app, &id, draft, pending),
            Ok(()) => draft.succeed(&pending),
            Err(error) => draft.fail(&pending, &error),
        }
    });
}

/// Sends a message and follows it to the end, even if the thread is left meanwhile.
fn send(app: App, id: &ThreadId, draft: Draft, pending: Pending) {
    let reply = app.net.call(MessageSend {
        thread_id: id.clone(),
        client_key: pending.key.clone(),
        message: pending.message.clone(),
        delivery: pending.delivery,
    });
    let id = id.clone();
    spawn_local(async move {
        let Err(error) = reply.await else {
            draft.succeed(&pending);
            return;
        };
        draft.fail(&pending, &error);
        if !draft.is_shown() {
            let title = app.shell.thread_untracked(&id).map_or_else(
                || t!("a thread", "un fil").to_owned(),
                |thread| tf!("\"{}\"", "« {} »", thread.title),
            );
            app.ui.toasts.error(tf!(
                "A message to {title} was not sent: {} It is kept in the thread.",
                "Un message pour {title} n’a pas été envoyé : {} Il est conservé dans le fil.",
                error.message
            ));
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
            Ok(()) => {
                draft.succeed(&pending);
                draft.stop_editing();
            }
            Err(error) => draft.fail(&pending, &error),
        }
    });
}

/// A new thread with the conversation up to the last finished turn.
fn fork(app: App, id: &ThreadId, turns: &ArcRwSignal<Vec<Turn>>) {
    let last = turns.with_untracked(|turns| {
        turns
            .iter()
            .rev()
            .find(|turn| turn.status == TurnStatus::Completed)
            .map(|turn| turn.id.clone())
    });
    let Some(turn_id) = last else {
        app.ui.toasts.info(t!(
            "Nothing to fork yet: the thread has no finished turn.",
            "Rien à bifurquer pour l’instant : le fil n’a aucun tour terminé."
        ));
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

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::MessageInput;
    use rustycrew_proto::rpc::Delivery;

    fn pending(text: &str, comments: Vec<ReviewComment>) -> Pending {
        Pending {
            key: "k".into(),
            message: MessageInput {
                text: text.into(),
                attachments: Vec::new(),
                comments,
                fresh: false,
            },
            delivery: Delivery::Queue,
        }
    }

    #[test]
    fn a_refusal_carries_the_message() {
        let (answer, follows) = refusal(Wanted::Approval, &pending(" Not there. ", Vec::new()));
        let said = Some("Not there.".to_owned());
        assert_eq!(
            (answer, follows),
            (RequestAnswer::Deny { feedback: said }, false)
        );
        let (answer, follows) = refusal(Wanted::Plan, &pending("Smaller.", Vec::new()));
        let feedback = "Smaller.".to_owned();
        assert_eq!(
            (answer, follows),
            (RequestAnswer::RejectPlan { feedback }, false)
        );
    }

    #[test]
    fn what_a_refusal_cannot_carry_follows_as_a_message() {
        let comment = ReviewComment {
            path: "a.rs".into(),
            start_line: 1,
            end_line: 1,
            excerpt: String::new(),
            text: "Why?".into(),
        };
        let (answer, follows) = refusal(Wanted::Approval, &pending("See", vec![comment]));
        assert_eq!(
            (answer, follows),
            (RequestAnswer::Deny { feedback: None }, true)
        );
    }
}
