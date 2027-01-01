//! A side conversation: questions about the thread on screen, asked in a tab beside it. The
//! agent knows what was said in the thread, works in the same folder, and the thread neither
//! stops nor hears of it. Styles: `styles/side.css`.
//!
//! It is a thread of its own, shown with the timeline and the message field of every thread.
//! The [`App`] they get answers the keyboard only while the focus is here, see
//! [`crate::commands::Commands::beside`].

use super::{Surface, once_there};
use crate::app::{App, use_app};
use crate::composer::draft::Draft;
use crate::composer::input::{Ask, touch};
use crate::router::Route;
use crate::state::thread::{Phase, Row};
use crate::thread::chat::Chat;
use crate::thread::quoted;
use crate::thread::timeline::Timeline;
use crate::ui::float::on_resize;
use crate::ui::{Button, Choice, Glyph, Icon, IconButton, Kind, Question, Size, Toast};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t};
use rustycrew_proto::rpc::{ThreadDelete, ThreadSide, ThreadVisit};
use rustycrew_proto::{ItemBody, News, Thread, ThreadId};
use std::sync::Arc;

/// Frames to wait for the message field of a tab that was just opened.
const FRAMES: u32 = 30;

/// Nothing was asked in it yet.
fn is_unused(side: &Thread) -> bool {
    side.turn_started_at.is_none() && side.last_user_message_at.is_none() && !side.status.is_busy()
}

/// Its name: what was asked first, once something was.
pub fn name(side: Option<&Thread>) -> String {
    side.filter(|side| !is_unused(side)).map_or_else(
        || t!("Side conversation", "Conversation à côté").to_owned(),
        |side| side.title.clone(),
    )
}

/// Opens the tab of a side conversation, in the panel of its thread.
pub fn show(app: App, main: &ThreadId, side: ThreadId) {
    app.panels
        .update(main, |panel| panel.show(Surface::Side(side), false));
}

fn focus_field(app: App) {
    if !touch() {
        once_there(FRAMES, move || app.commands.run_beside("composer.focus"));
    }
}

/// One that waits for its first question is used before another is made.
fn unused(app: App, main: &ThreadId) -> Option<ThreadId> {
    app.shell.threads.with_untracked(|threads| {
        threads.values().find_map(|thread| {
            thread.with_untracked(|thread| {
                let ours = thread.beside() == Some(main) && thread.archived_at.is_none();
                (ours && is_unused(thread)).then(|| thread.id.clone())
            })
        })
    })
}

/// Asks beside a thread, or opens a side conversation to ask in. What could not be asked goes
/// back to the message field of the thread.
pub fn start(app: App, main: &ThreadId, ask: Ask) {
    open(app, main, ask, None);
}

/// Opens a side conversation about these words, for the user to say what they want to know.
pub fn start_about(app: App, main: &ThreadId, words: &str) {
    open(app, main, Ask::default(), Some(quoted(words)));
}

fn open(app: App, main: &ThreadId, ask: Ask, quote: Option<String>) {
    let message = ask.message();
    let main = main.clone();
    let shown = {
        let main = main.clone();
        move |side: ThreadId| {
            if let Some(quote) = &quote {
                Draft::of_thread(side.as_str()).insert_text(quote);
            }
            show(app, &main, side);
            if app.router.thread_untracked().as_ref() == Some(&main) {
                focus_field(app);
            }
        }
    };
    if message.is_none()
        && let Some(side) = unused(app, &main)
    {
        return shown(side);
    }
    let reply = app.net.call(ThreadSide {
        id: main.clone(),
        message,
    });
    spawn_local(async move {
        match reply.await {
            Ok(side) => {
                app.shell.put_thread(side.clone());
                shown(side.id);
            }
            Err(error) => {
                if ask.message().is_some() {
                    let draft = Draft::of_thread(main.as_str());
                    draft.restore(&ask.typed(), ask.attachments, ask.comments);
                }
                let failed = t!(
                    "The side conversation did not open",
                    "La conversation à côté ne s’est pas ouverte"
                );
                app.ui.toasts.show(Toast::error(failed).text(error.message));
            }
        }
    });
}

/// Whether a side conversation is in sight. Tells nothing to the caller about changes.
pub fn is_on_screen(app: App, side: &Thread) -> bool {
    let main = app.router.thread_untracked();
    main.is_some()
        && side.beside() == main.as_ref()
        && app.panels.current.with_untracked(|panel| {
            let panel = panel.as_ref().filter(|panel| panel.open);
            let tab = panel.and_then(super::ThreadPanel::active);
            tab.is_some_and(|tab| matches!(&tab.surface, Surface::Side(id) if *id == side.id))
        })
}

/// Deletes, among these, the ones whose tab was closed before anything was asked or written.
pub(super) fn drop_unused(app: App, main: &ThreadId, sides: Vec<ThreadId>) {
    let full_access = untrack(|| app.shell.full_access());
    for id in sides.into_iter().filter(|_| full_access) {
        let unused = app
            .shell
            .thread_untracked(&id)
            .is_some_and(|side| is_unused(&side));
        let draft = Draft::of_thread(id.as_str());
        if unused && draft.snapshot(0).is_empty() {
            delete(app, main.clone(), id);
        }
    }
}

fn delete(app: App, main: ThreadId, side: ThreadId) {
    let call = ThreadDelete {
        id: side.clone(),
        delete_worktree: false,
    };
    app.run_then(call, move |()| {
        Draft::of_thread(side.as_str()).discard();
        app.panels
            .update(&main, |panel| panel.forget_sides(&[side]));
    });
}

/// Keeps the tabs to the side conversations that exist, and shows one asked for by its address
/// beside its thread.
pub fn follow(app: App) {
    let gone = Memo::new(move |_| {
        let sides = app.panels.read(super::ThreadPanel::sides);
        let gone = sides
            .into_iter()
            .filter(|id| app.shell.thread(id).is_none());
        gone.collect::<Vec<_>>()
    });
    Effect::new(move |_| {
        let gone = gone.get();
        if !gone.is_empty() {
            app.panels.update_current(|panel| panel.forget_sides(&gone));
        }
    });
    Effect::new(move |_| {
        let Route::Thread(id) = app.router.route.get() else {
            return;
        };
        let side = app.shell.thread(&id);
        let main = side.as_ref().and_then(Thread::beside).cloned();
        // Without its thread it opens as any other.
        if let Some(main) = main.filter(|main| app.shell.thread(main).is_some()) {
            untrack(|| {
                show(app, &main, id);
                app.router.replace(Route::Thread(main));
            });
        }
    });
}

/// The last answer and the question before it.
fn exchange(rows: &[Arc<Row>]) -> Option<(String, String)> {
    let mut question = String::new();
    let mut found = None;
    for row in rows.iter().filter(|row| row.parent_id.is_none()) {
        row.body.with_untracked(|body| match body {
            ItemBody::User { text, .. } => question = text.trim().to_owned(),
            ItemBody::Assistant {
                streaming: false, ..
            } => {
                let answer = row.text.with_untracked(|text| text.trim().to_owned());
                if !answer.is_empty() {
                    found = Some((question.clone(), answer));
                }
            }
            _ => {}
        });
    }
    found
}

/// What the main conversation is told of a side one.
fn told(question: &str, answer: &str) -> String {
    let asked = t!(
        "I asked this in a side conversation:",
        "J’ai demandé ceci dans une conversation à côté :"
    );
    let answered = t!("The answer was:", "La réponse a été :");
    let answer = quoted(answer);
    if question.is_empty() {
        return format!("{answered}\n\n{answer}");
    }
    format!("{asked}\n\n{}{answered}\n\n{answer}", quoted(question))
}

fn add_to_thread(app: App, chat: Chat, main: &ThreadId) {
    let rows = chat.state().rows;
    let Some((question, answer)) = rows.with_untracked(|rows| exchange(rows)) else {
        app.ui.toasts.info(t!(
            "There is no answer to add yet.",
            "Il n’y a pas encore de réponse à ajouter."
        ));
        return;
    };
    crate::composer::append_text(main, &told(&question, &answer));
    if crate::layout::is_covered() {
        // The message field is under this sheet.
        app.ui.toasts.info(t!(
            "Added to the message of the thread.",
            "Ajouté au message du fil."
        ));
    } else {
        app.commands.run("composer.focus");
    }
}

fn ask_to_delete(app: App, main: ThreadId, side: ThreadId) {
    let question = Question::new(
        t!(
            "Delete this side conversation?",
            "Supprimer cette conversation à côté ?"
        ),
        t!(
            "Its messages are lost for good. The thread and the files stay as they are.",
            "Ses messages sont perdus pour de bon. Le fil et les fichiers restent tels quels."
        ),
    );
    let run = move || delete(app, main.clone(), side.clone());
    app.ui
        .ask(question, vec![Choice::danger(common::DELETE.get(), run)]);
}

/// Tells the server that what was answered was seen.
fn mark_read(app: App, id: ThreadId) {
    Effect::new(move |_| {
        // Reading the clock retries when the page becomes visible again.
        app.clock.now.track();
        let unread = app
            .shell
            .thread(&id)
            .is_some_and(|side| side.is_unread() || News::unseen(&side).is_some());
        if unread && !document().hidden() && app.shell.full_access() {
            app.net.call_then(ThreadVisit { id: id.clone() }, |_| {});
        }
    });
}

/// The tab of a side conversation.
#[component]
pub fn SidePanel(
    /// The thread it is about.
    main: ThreadId,
    /// A new instance is mounted for each one.
    id: ThreadId,
) -> impl IntoView {
    let page = use_app();
    let app = App {
        commands: page.commands.beside(),
        ..page
    };
    provide_context(app);
    let state = app.open.open(&id);
    let phase = RwSignal::from(state.phase.clone());
    let chat = Chat::provide(state.clone());
    let gone = Memo::new(move |_| chat.thread.with(Option::is_none));
    mark_read(app, id.clone());
    let foot = NodeRef::<html::Div>::new();
    let height = RwSignal::new(0);
    on_resize(foot, move || {
        if let Some(foot) = foot.try_get_untracked().flatten() {
            height.try_set(foot.offset_height());
        }
    });
    let content = move || {
        match phase.get() {
        Phase::Loading => view! {
            <p class="timeline-loading lane" role="status">
                <Glyph icon=Icon::RefreshCw/>{t!("Loading messages...", "Chargement des messages...")}
            </p>
        }
        .into_any(),
        Phase::Failed(error) => view! {
            <div class="empty-page lane" role="alert">
                <h2>{t!("Could not load this conversation", "Impossible de charger cette conversation")}</h2>
                <p>{error.message}</p>
                <Button on:click=move |_| app.open.retry(&chat.state())>{common::TRY_AGAIN.get()}</Button>
            </div>
        }
        .into_any(),
        Phase::Ready if gone.get() => view! {
            <div class="empty-page lane">
                <h2>{t!("This side conversation was deleted", "Cette conversation à côté a été supprimée")}</h2>
            </div>
        }
        .into_any(),
        Phase::Ready => view! { <Timeline/> }.into_any(),
    }
    };
    // An answer that is being written is not one to hand over.
    let nothing_yet = Signal::derive(move || {
        chat.thread.with(|side| {
            side.as_ref()
                .is_none_or(|side| is_unused(side) || side.status.is_busy())
        })
    });
    let on_add = {
        let main = main.clone();
        move |_| add_to_thread(page, chat, &main)
    };
    let on_delete = {
        let side = id.clone();
        move |_| ask_to_delete(page, main.clone(), side.clone())
    };
    let dropping = RwSignal::from(crate::composer::dropping());
    let title = move || chat.thread.with(|side| name(side.as_ref()));
    view! {
        // It takes the focus of a press anywhere in it, and with it the keyboard.
        <section
            class="side" data-beside=id.to_string() tabindex="-1"
            aria-label=t!("Side conversation", "Conversation à côté")
        >
            <header class="side-head">
                <span class="truncate" dir="auto">{title}</span>
                <Show when=move || app.shell.full_access() && !gone.get()>
                    <Button
                        kind=Kind::GhostMuted size=Size::Xs icon=Icon::CornerLeftUp disabled=nothing_yet
                        attr:data-tip=t!("Put the last answer in the message of the thread", "Mettre la dernière réponse dans le message du fil")
                        on:click=on_add.clone()
                    >
                        {t!("Add to thread", "Ajouter au fil")}
                    </Button>
                    <IconButton
                        icon=Icon::Trash2 label=t!("Delete side conversation", "Supprimer la conversation à côté")
                        kind=Kind::GhostMuted size=Size::Xs on:click=on_delete.clone()
                    />
                </Show>
            </header>
            <div class="conversation" style=move || format!("--foot-height: {}px", height.get())>
                {content}
                <div class="conversation-foot" node_ref=foot>
                    <crate::composer::Composer state/>
                </div>
                <Show when=move || dropping.get()>
                    <div class="conversation-drop" aria-hidden="true">
                        <span><Glyph icon=Icon::Paperclip/>{t!("Drop files to attach", "Déposez des fichiers pour les joindre")}</span>
                    </div>
                </Show>
            </div>
        </section>
    }
}

/// What an empty one says.
#[component]
pub fn EmptySide() -> impl IntoView {
    view! {
        <div class="timeline-empty">
            <h2 class="cut-lg">{t!("Ask about this thread", "Une question sur ce fil ?")}</h2>
            <p>{t!("The agent knows what was said in it. The thread goes on without hearing of this.", "L’agent sait ce qui s’y est dit. Le fil continue sans en entendre parler.")}</p>
        </div>
    }
}

/// The side conversations of a thread, in its details.
#[component]
pub fn Sides(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    let sides = Memo::new(move |_| {
        let main = id.get_value();
        let mut found: Vec<Thread> = app.shell.threads.with(|threads| {
            let ours = threads.values().filter(|thread| {
                // What a conversation is about never changes: only those of this thread are
                // followed.
                thread.with_untracked(|thread| thread.beside() == Some(&main))
            });
            ours.map(|thread| thread.get()).collect()
        });
        found.retain(|side| !is_unused(side));
        found.sort_by(|a, b| (b.created_at, &b.id).cmp(&(a.created_at, &a.id)));
        let row = |side: Thread| (side.id.clone(), name(Some(&side)), side.status.is_busy());
        found.into_iter().map(row).collect::<Vec<_>>()
    });
    let row = move |(side, title, busy): (ThreadId, String, bool)| {
        let open = move |_| show(app, &id.get_value(), side.clone());
        view! {
            <li>
                <button type="button" class="details-row" on:click=open>
                    <Glyph icon=Icon::MessageCircle/>
                    <span class="truncate" dir="auto">{title}</span>
                    {busy.then(|| view! { <span class="details-end">{t!("Working", "En cours")}</span> })}
                </button>
            </li>
        }
    };
    view! {
        <Show when=move || !sides.with(Vec::is_empty)>
            <h3 class="details-heading">{t!("Side conversations", "Conversations à côté")}</h3>
            <ul class="details-list">
                <For each=move || sides.get() key=Clone::clone children=row/>
            </ul>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::thread;
    use rustycrew_proto::{Crew, Item, ThreadView};

    fn rows(bodies: Vec<ItemBody>) -> Vec<Arc<Row>> {
        let items = (1..).zip(bodies).map(|(ordinal, body)| Item {
            id: format!("i{ordinal}").into(),
            turn_id: None,
            parent_id: None,
            ordinal,
            created_at: 0,
            ended_at: None,
            body,
        });
        let state = crate::state::thread::ThreadState::new("t".into());
        state.snapshot(ThreadView {
            thread: thread("t", "p"),
            seq: 1,
            turns: Vec::new(),
            items: items.collect(),
            has_older: false,
            requests: Vec::new(),
            queue: Vec::new(),
            crew: Crew::default(),
        });
        state.rows.get_untracked()
    }

    fn said(text: &str) -> ItemBody {
        ItemBody::User {
            text: text.into(),
            attachments: Vec::new(),
            comments: Vec::new(),
            state: Default::default(),
            fresh: false,
        }
    }

    fn answered(text: &str, streaming: bool) -> ItemBody {
        ItemBody::Assistant {
            text: text.into(),
            streaming,
        }
    }

    #[test]
    fn it_is_named_by_its_first_question() {
        let mut side = thread("s", "p");
        side.title = "Why this way?".into();
        side.turn_started_at = None;
        side.last_user_message_at = None;
        assert_eq!(name(Some(&side)), "Side conversation");
        assert_eq!(name(None), "Side conversation");
        side.turn_started_at = Some(1);
        assert_eq!(name(Some(&side)), "Why this way?");
    }

    #[test]
    fn the_last_finished_answer_goes_with_its_question() {
        assert_eq!(exchange(&[]), None);
        assert_eq!(exchange(&rows(vec![said("a?")])), None);
        let all = rows(vec![
            said(" a? "),
            answered("First.", false),
            answered(" Then é. ", false),
            said("b?"),
            answered("Being writ", true),
        ]);
        assert_eq!(exchange(&all), Some(("a?".into(), "Then é.".into())));
        // An answer without words is none.
        let all = rows(vec![said("a?"), answered("  ", false)]);
        assert_eq!(exchange(&all), None);
    }

    #[test]
    fn the_thread_is_told_what_was_asked_and_answered() {
        assert_eq!(
            told("a?\nb?", "Yes."),
            "I asked this in a side conversation:\n\n> a?\n> b?\n\nThe answer was:\n\n> Yes.\n\n"
        );
        assert_eq!(told("", "Yes."), "The answer was:\n\n> Yes.\n\n");
    }
}
