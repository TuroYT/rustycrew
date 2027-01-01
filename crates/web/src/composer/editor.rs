//! The card a message is written in, with the shelf behind it and what is under it. Shared
//! by the thread and the start screen. Styles: `styles/composer.css`.

use super::attachments::{Attachments, ReviewChips};
use super::blocker::Blocker;
use super::desk::{After, Answering, Desk, Way};
use super::dictate::{Listening, MicButton};
use super::draft::{Draft, Pending};
use super::field::FieldView;
use super::input::{self, AppCommand, Press, Which};
use super::intake::files_of;
use super::menu::{Menu, MenuList};
use super::meter::Meter;
use super::models::ModelButton;
use super::permissions::{PermissionsButton, mode_of};
use super::send::{AnswerButtons, SendButton, Situation, Stopper};
use super::shelf::Shelf;
use super::stash::StashMenu;
use super::text;
use super::ultracode::{self, Burst, Teeth, UltracodeBurst};
use super::upload;
use crate::app::use_app;
use crate::prefs::SendKey;
use crate::ui::{Icon, IconButton};
use leptos::children::ViewFn;
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{ContextUsage, PermissionMode, ProjectId, RunConfig, ThreadId};

/// What the agent waits for, besides questions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// A yes to do something.
    Approval,
    /// A yes to its plan.
    Plan,
}

/// The question on screen, as the empty field sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OnScreen {
    chosen: bool,
    own_words: bool,
}

/// What the empty field says.
fn placeholder(
    blocker: Option<&Blocker>,
    question: Option<OnScreen>,
    wanted: Option<Wanted>,
) -> &'static str {
    match (blocker, question, wanted) {
        (Some(Blocker::ReadOnly), ..) => t!(
            "This device can only read",
            "Cet appareil peut seulement lire"
        ),
        (Some(Blocker::Archived), ..) => t!(
            "Restore the thread to write in it",
            "Restaurez le fil pour y écrire"
        ),
        (Some(Blocker::NoProject), ..) => t!(
            "Choose a project above to start a thread",
            "Choisissez un projet ci-dessus pour démarrer un fil"
        ),
        (Some(Blocker::NoAgents), ..) => t!(
            "Enable a provider in Settings to send a message",
            "Activez un fournisseur dans les réglages pour envoyer"
        ),
        (_, Some(question), _) => match (question.own_words, question.chosen) {
            (false, _) => t!("Choose an option above", "Choisissez une option ci-dessus"),
            (true, false) => t!("Type your answer", "Saisissez votre réponse"),
            (true, true) => t!(
                "Type your own answer, or leave this blank to use the selected option",
                "Saisissez votre réponse, ou laissez vide pour garder l’option choisie"
            ),
        },
        (.., Some(Wanted::Approval)) => t!(
            "Send feedback to decline this request",
            "Envoyez un retour pour refuser cette demande"
        ),
        (.., Some(Wanted::Plan)) => t!(
            "Send feedback to change this plan",
            "Envoyez un retour pour modifier ce plan"
        ),
        _ => t!(
            "Ask anything. @ files, $ skills, / commands",
            "Demandez. @ fichiers, $ skills, / commandes"
        ),
    }
}

/// How the composer of a thread differs from the one that starts a thread.
#[derive(Clone, Copy)]
pub struct InThread {
    /// Messages wait for the user to go on.
    pub paused: Signal<bool>,
    pub wanted: Signal<Option<Wanted>>,
    pub answering: Answering,
    pub stopper: Stopper,
    pub on_resume: Callback<()>,
    pub context: Signal<Option<ContextUsage>>,
}

#[component]
pub fn Editor(
    draft: Draft,
    /// Where files, skills and pull requests are looked up. `None` before a project is
    /// chosen.
    #[prop(into)]
    project_id: Signal<Option<ProjectId>>,
    /// `None` on the start screen.
    thread_id: Option<ThreadId>,
    /// What the next turn will use.
    #[prop(into)]
    config: Signal<RunConfig>,
    on_config: Callback<RunConfig>,
    /// What stops a message from going, if anything.
    #[prop(into)]
    blocker: Signal<Option<Blocker>>,
    /// Earlier messages, oldest first, for the arrow keys. Read when a key is pressed.
    history: Callback<(), Vec<String>>,
    /// Sends the message. Answer through `Draft::succeed` or `Draft::fail`.
    on_submit: Callback<(Pending, After)>,
    on_command: Callback<AppCommand>,
    #[prop(optional_no_strip)] in_thread: Option<InThread>,
    /// Sending again after a lost reply could do the work twice, as with a new thread that
    /// has no key to deduplicate it. Nothing is then sent again without being asked.
    #[prop(optional)]
    duplicates: bool,
    #[prop(into)] label: Signal<String>,
    /// What stands under the card.
    #[prop(into)]
    strip: ViewFn,
) -> impl IntoView {
    let app = use_app();
    let running =
        Signal::derive(move || in_thread.is_some_and(|thread| thread.stopper.is_running()));
    let way = Way {
        config,
        on_config,
        blocker,
        running,
        on_submit,
        on_command,
        duplicates,
        thread: StoredValue::new(thread_id.clone()),
    };
    draft.mount();
    let desk = Desk::new(app, &draft, way, in_thread.map(|thread| thread.answering));
    on_cleanup(move || {
        desk.draft.try_with_value(Draft::unmount);
    });
    let busy = Signal::derive(move || {
        desk.sending.get() || desk.is_answering() || blocker.with(|b| *b == Some(Blocker::ReadOnly))
    });
    let menu = Menu::new(
        desk.field,
        project_id,
        thread_id.clone(),
        desk.agent,
        busy,
        Callback::new(move |command| desk.run(command)),
    );
    commands(desk, in_thread, thread_id.is_some());
    let dropping = RwSignal::from(super::dropping());
    let burst = Burst::new();
    let is_ultra = Memo::new(move |_| {
        desk.agent.with(|agent| {
            desk.config
                .with(|config| ultracode::is_on(agent.as_ref(), config))
        })
    });
    view! {
        <form class="composer lane" data-keys="composer" on:submit=|event| event.prevent_default()>
            <Shelf desk thread_id=thread_id.clone() duplicates/>
            <div class="composer-shell">
                <div class="composer-drawer">
                    <Show
                        when=move || desk.stash.open.get()
                        fallback=move || view! { <MenuList menu/> }
                    >
                        <StashMenu
                            stash=desk.stash
                            on_take=Callback::new(move |item| desk.unstash(&item))
                            on_close=Callback::new(move |()| desk.field.focus())
                        />
                    </Show>
                </div>
                <div
                    class="composer-card" class:composer-dropping=move || dropping.get()
                    class:composer-ultra=move || is_ultra.get()
                    class:composer-arming=move || is_ultra.get() && burst.is_shown()
                >
                    <Show when=move || is_ultra.get()>
                        <Teeth/>
                    </Show>
                    <Body desk menu in_thread history label/>
                    <Footer desk in_thread burst/>
                </div>
                <Show when=move || is_ultra.get()>
                    <UltracodeBurst burst/>
                </Show>
                {strip.run()}
            </div>
        </form>
    }
}

/// The commands of the catalog this message answers to.
fn commands(desk: Desk, in_thread: Option<InThread>, is_thread: bool) {
    let app = desk.app;
    let on = move |id: &'static str, run: Box<dyn Fn()>| app.commands.on(id, run);
    on("composer.focus", Box::new(move || desk.field.focus()));
    on("composer.stash", Box::new(move || desk.stash()));
    // With Mod+Enter as the key that sends, it does only that.
    let mod_sends = move || app.prefs.with_untracked(|p| p.send_key) == SendKey::ModEnter;
    let submit = move |which: Which, after: After| {
        if mod_sends() {
            desk.submit(Which::Usual, After::Usual);
        } else {
            desk.submit(which, after);
        }
    };
    if is_thread {
        on(
            "composer.send_other",
            Box::new(move || submit(Which::Other, After::Usual)),
        );
        on(
            "composer.send_and_next",
            Box::new(move || submit(Which::Usual, After::Next)),
        );
    } else {
        on(
            "composer.send_background",
            Box::new(move || submit(Which::Usual, After::Stay)),
        );
        on(
            "composer.send_and_new",
            Box::new(move || desk.submit(Which::Usual, After::Stay)),
        );
    }
    if let Some(thread) = in_thread {
        let stop = move || {
            if app.shell.full_access() {
                thread.stopper.ask();
            }
        };
        on("thread.stop", Box::new(move || untrack(stop)));
    }
}

/// The message itself.
#[component]
fn Body(
    desk: Desk,
    menu: Menu,
    in_thread: Option<InThread>,
    history: Callback<(), Vec<String>>,
    label: Signal<String>,
) -> impl IntoView {
    let field = desk.field;
    let read_only = Memo::new(move |_| desk.blocker.with(|b| *b == Some(Blocker::ReadOnly)));
    let question = move || {
        let quiz = desk.quiz?.quiz;
        let question = quiz.question()?;
        Some(OnScreen {
            chosen: quiz.has_choice(),
            own_words: question.allow_other || question.options.is_empty(),
        })
    };
    let words = move || {
        let wanted = in_thread.and_then(|thread| thread.wanted.get());
        desk.blocker
            .with(|blocker| placeholder(blocker.as_ref(), question(), wanted))
            .to_owned()
    };
    let locked = Signal::derive(move || {
        let closed = question().is_some_and(|question| !question.own_words);
        let answering = desk.quiz.is_some_and(|answering| answering.quiz.busy.get());
        closed || answering || desk.sending.get()
    });
    let completion = Signal::derive(move || {
        let id = menu.id;
        menu.open.get().then(|| {
            (
                format!("suggest-{id}"),
                format!("suggest-{id}-{}", menu.current.get()),
            )
        })
    });
    let enter = Signal::derive(move || {
        // The Enter of a keyboard on the screen starts a line.
        if input::touch() { "enter" } else { "send" }
    });
    let forget = move |at: usize| {
        desk.comments.update(|list| {
            if at < list.len() {
                list.remove(at);
            }
        });
    };
    let on_key = move |event: web_sys::KeyboardEvent| key(desk, menu, history, &event);
    view! {
        <div class="composer-body" class:composer-held=move || desk.is_held()>
            <Show when=move || !desk.is_answering()>
                <ReviewChips comments=desk.comments on_remove=forget/>
                <Attachments
                    files=desk.files
                    on_retry=move |id: u64| desk.draft.with_value(|draft| upload::retry(desk.app.net, draft, id))
                    on_remove=move |id: u64| desk.draft.with_value(|draft| upload::remove(draft, id))
                />
            </Show>
            <FieldView
                field locked disabled=read_only label completion enter
                placeholder=Signal::derive(words)
                on:keydown=on_key
                on:paste=move |event| desk.intake.paste(&event)
            />
        </div>
        <Listening desk/>
        <Show when=move || desk.over.with(|over| *over > 0)>
            <p class="composer-error" role="alert">{move || desk.gate.get().why}</p>
        </Show>
    }
}

/// The keys of the field, nearest first: the list over it, sending, the text itself, then
/// earlier messages.
fn key(desk: Desk, menu: Menu, history: Callback<(), Vec<String>>, event: &web_sys::KeyboardEvent) {
    if event.default_prevented() || menu.on_key(event) {
        return;
    }
    let app = desk.app;
    let mac = app.commands.is_mac();
    let press = Press::from_event(event);
    let send_key = app.prefs.with_untracked(|prefs| prefs.send_key);
    if let Some(which) = input::send_of(&press, send_key, mac) {
        let bare = !(press.ctrl || press.meta || press.alt);
        // In a block of code Enter starts a line.
        if !(bare && desk.field.keeps_enter()) {
            event.prevent_default();
            desk.send(which);
            return;
        }
    }
    let dictating = untrack(|| app.dictation.is_for(desk.dictate.owner));
    if press.key == "Escape" && !press.composing && dictating {
        event.prevent_default();
        event.stop_propagation();
        app.dictation.cancel();
        return;
    }
    if press.key == "Escape" && desk.let_go() {
        event.prevent_default();
        event.stop_propagation();
        return;
    }
    if desk.field.on_key(event, mac) {
        return;
    }
    let plain = !(press.ctrl || press.meta || press.alt || press.shift || press.composing);
    if plain && !untrack(|| desk.is_answering()) && recall(desk, history, &press.key) {
        event.prevent_default();
    }
}

/// Walks through earlier messages. True when the field changed.
fn recall(desk: Desk, history: Callback<(), Vec<String>>, key: &str) -> bool {
    let typed = desk.field.text.get_untracked();
    let selection = desk.field.selection.get_untracked();
    if !selection.is_empty() {
        return false;
    }
    let caret = selection.start;
    let next = match key {
        "ArrowUp" if text::on_first_line(&typed, caret) => {
            let earlier = history.run(());
            desk.recall
                .try_update_value(|recall| recall.older(&earlier, &typed))
        }
        "ArrowDown" if text::on_last_line(&typed, caret) => {
            let earlier = history.run(());
            desk.recall
                .try_update_value(|recall| recall.newer(&earlier, &typed))
        }
        _ => None,
    };
    match next.flatten() {
        Some(next) => {
            desk.field.set(next);
            true
        }
        None => false,
    }
}

/// Under the message: files on the left, then the model and the round button.
#[component]
fn Footer(desk: Desk, in_thread: Option<InThread>, burst: Burst) -> impl IntoView {
    let app = desk.app;
    let picker = NodeRef::<html::Input>::new();
    app.commands.on("composer.attach", move || {
        if let Some(input) = picker.get_untracked() {
            input.click();
        }
    });
    let read_only = Signal::derive(move || desk.blocker.with(|b| *b == Some(Blocker::ReadOnly)));
    let now = Memo::new(move |_| Situation {
        running: in_thread.is_some_and(|thread| thread.stopper.is_running()),
        stopping: in_thread.is_some_and(|thread| thread.stopper.is_pending()),
        paused: in_thread.is_some_and(|thread| thread.paused.get()),
        empty: desk.is_empty.get(),
        editing: desk
            .draft
            .with_value(|draft| draft.editing.with(Option::is_some)),
        asked: in_thread.is_some_and(|thread| thread.wanted.with(Option::is_some)),
    });
    let send = move || {
        view! {
            <SendButton
                now usual=desk.usual both=desk.both_ways sending=desk.sending
                held=Signal::derive(move || desk.is_held())
                can_send=Memo::new(move |_| desk.gate.with(|gate| gate.can_send))
                read_only
                why=Memo::new(move |_| desk.gate.with(|gate| gate.why.clone()))
                on_send=Callback::new(move |which| desk.send(which))
                on_resume=in_thread.map(|thread| thread.on_resume)
                stopper=in_thread.map(|thread| thread.stopper)
            />
        }
    };
    view! {
        // The field keeps the focus when a button is pressed, and with it the keyboard of a
        // phone and the full height of the card.
        <div class="composer-bar" on:mousedown=|event| event.prevent_default()>
            <input
                type="file" multiple hidden node_ref=picker
                on:change=move |event| {
                    let input = event_target::<web_sys::HtmlInputElement>(&event);
                    desk.intake.add(files_of(input.files()));
                    input.set_value("");
                }
            />
            <IconButton
                icon=Icon::Paperclip label={t!("Attach files", "Joindre des fichiers")} command="composer.attach" disabled=read_only
                on:click=move |_| { app.commands.run("composer.attach"); }
            />
            <div class="composer-controls">
                {in_thread.map(|thread| view! { <Meter usage=thread.context/> })}
                <ModelButton agent=desk.agent config=desk.config on_change=desk.on_config burst/>
                {in_thread.is_some().then(|| view! { <OtherMode desk/> })}
            </div>
            <MicButton desk/>
            {move || match desk.quiz.filter(|answering| answering.quiz.is_open()) {
                Some(answering) => view! {
                    <AnswerButtons
                        quiz=answering.quiz can_answer=answering.can_answer
                        on_advance=Callback::new(move |()| answering.advance())
                    />
                }.into_any(),
                None => send().into_any(),
            }}
        </div>
    }
}

/// What the agent may do, when it is not what new threads start with. The shortcut shows it
/// in any case.
#[component]
fn OtherMode(desk: Desk) -> impl IntoView {
    let app = desk.app;
    let opener = RwSignal::new(false);
    let asked = RwSignal::new(false);
    app.commands.on("composer.permissions", move || {
        asked.set(true);
        opener.set(true);
    });
    let mode = mode_of(desk.agent, desk.config);
    let is_other = Memo::new(move |_| {
        let usual = app
            .shell
            .settings
            .with(|settings| settings.default_config.mode);
        let mode = mode.get();
        // Two modes this page does not know need not be the same.
        asked.get() || mode != usual || mode == PermissionMode::Unknown
    });
    view! {
        <Show when=move || is_other.get()>
            <PermissionsButton
                agent=desk.agent config=desk.config on_change=desk.on_config
                class="control control-mode" opener
            />
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_empty_field_says_what_can_be_written() {
        let question = |chosen, own_words| Some(OnScreen { chosen, own_words });
        assert!(placeholder(None, None, None).starts_with("Ask anything."));
        assert_eq!(
            placeholder(None, None, Some(Wanted::Approval)),
            "Send feedback to decline this request"
        );
        assert_eq!(
            placeholder(None, question(false, false), None),
            "Choose an option above"
        );
        assert_eq!(
            placeholder(None, question(false, true), None),
            "Type your answer"
        );
        assert!(placeholder(None, question(true, true), None).contains("leave this blank"));
        // A question is more pressing than a plan, and a device that only reads than both.
        assert_eq!(
            placeholder(None, question(false, true), Some(Wanted::Plan)),
            "Type your answer"
        );
        assert_eq!(
            placeholder(Some(&Blocker::ReadOnly), question(true, true), None),
            "This device can only read"
        );
    }
}
