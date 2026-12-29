//! The bar above a conversation: its project, the thread it comes from, its title. What can
//! be done with the thread is behind the title. Styles: `styles/thread.css`.

use super::chat::Chat;
use super::export::copy_conversation;
use super::turn::fork;
use crate::app::use_app;
use crate::layout::{DetailsToggle, WorkspaceHeader};
use crate::prefs::ToolCalls;
use crate::router::Route;
use crate::thread_actions;
use crate::ui::{Choice, Glyph, Icon, MenuButton, MenuEntry, Question};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{SessionRestart, ThreadPatch};
use rustycrew_proto::*;

/// The server cuts longer titles.
const LONGEST_TITLE: &str = "200";

#[component]
pub fn Header() -> impl IntoView {
    let chat = Chat::expect();
    let app = use_app();
    let renaming = RwSignal::new(false);
    let crumbs = move || {
        view! {
            <Project/>
            <Source/>
            <li aria-current="page"><Title renaming/></li>
        }
    };
    let menu = move |event: web_sys::MouseEvent| {
        // The field has the menu of the browser.
        if !renaming.get_untracked() {
            app.ui.context_menu(&event, entries(chat));
        }
    };
    let actions = move || view! { <DetailsToggle/> };
    view! { <WorkspaceHeader crumbs actions on:contextmenu=menu/> }
}

/// Starts another thread in the same project.
#[component]
fn Project() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let project = Memo::new(move |_| {
        let id = chat
            .thread
            .with(|thread| thread.as_ref().map(|t| t.project_id.clone()))?;
        app.shell.project(&id).map(|project| (id, project.name))
    });
    move || {
        project.get().map(|(id, name)| {
            let tip = if app.shell.is_scratch_untracked(&id) {
                t!("New thread without a project", "Nouveau fil sans projet").to_owned()
            } else {
                t!(
                    format!("New thread in {name}"),
                    format!("Nouveau fil dans {name}")
                )
            };
            let tone = (!app.shell.is_scratch_untracked(&id)).then(|| crate::tone::of_project(&id));
            let href = app.router.href(Route::New { project: Some(id) });
            view! {
                <li class="crumb-project" data-tone=tone>
                    <a href=href data-tip=tip>
                        <span class="truncate" dir="auto">{name}</span>
                    </a>
                </li>
            }
        })
    }
}

/// The thread this one was started from.
#[component]
fn Source() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let source = Memo::new(move |_| {
        let origin = chat
            .thread
            .with(|thread| thread.as_ref().and_then(|t| t.origin.clone()))?;
        let id = origin.thread_id?;
        let title = app.shell.thread(&id)?.title;
        Some((origin.kind, id, title))
    });
    move || {
        source.get().map(|(kind, id, title)| {
            let tip = match kind {
                OriginKind::Fork => t!(format!("Forked from {title}"), format!("Fork de {title}")),
                OriginKind::Delegate => t!(
                    format!("Subagent of {title}"),
                    format!("Sous-agent de {title}")
                ),
                _ => t!(
                    format!("Started from {title}"),
                    format!("Lancé depuis {title}")
                ),
            };
            view! {
                <li class="crumb-source">
                    <a href=app.router.href(Route::Thread(id)) data-tip=tip>
                        <span class="truncate" dir="auto">{title}</span>
                    </a>
                </li>
            }
        })
    }
}

/// The title opens the menu of the thread. Pressed twice, it becomes a field.
#[component]
fn Title(renaming: RwSignal<bool>) -> impl IntoView {
    let chat = Chat::expect();
    let title = Memo::new(move |_| {
        chat.thread
            .with(|thread| thread.as_ref().map(|t| t.title.clone()).unwrap_or_default())
    });
    let heading = NodeRef::<html::H1>::new();
    let close = move |refocus: bool| {
        renaming.set(false);
        if refocus {
            request_animation_frame(move || {
                let heading = heading.try_get_untracked().flatten();
                let button = heading.and_then(|h| h.query_selector("button").ok().flatten());
                crate::ui::refocus(button.map(wasm_bindgen::JsCast::unchecked_into).as_ref());
            });
        }
    };
    let save = move |(text, by_key): (String, bool)| {
        if !renaming.get_untracked() {
            return;
        }
        close(by_key);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            chat.app.ui.toasts.error(t!(
                "Thread title cannot be empty",
                "Le titre du fil ne peut pas être vide"
            ));
        } else if title.with_untracked(|title| *title != text) {
            let patch = ThreadPatch {
                title: Some(text),
                ..ThreadPatch::default()
            };
            chat.app.patch(&chat.id(), patch);
        }
    };
    let rename = move |_| {
        if untrack(|| chat.app.shell.full_access()) {
            renaming.set(true);
        }
    };
    view! {
        <h1 class="thread-heading" dir="auto" node_ref=heading on:dblclick=rename>
            <Show
                when=move || renaming.get()
                fallback=move || view! {
                    <MenuButton
                        label=Signal::derive(move || t!(format!("{}, thread actions", title.get()), format!("{}, actions du fil", title.get())))
                        class="thread-title" entries=move || entries(chat)
                    >
                        <span class="truncate">{title}</span><Glyph icon=Icon::ChevronDown/>
                    </MenuButton>
                }
            >
                <TitleField
                    start=title.get_untracked() on_save=save on_cancel=move |()| close(true)
                />
            </Show>
        </h1>
    }
}

#[component]
fn TitleField(
    start: String,
    /// The text, and whether Enter was pressed, rather than something else.
    #[prop(into)]
    on_save: Callback<(String, bool)>,
    #[prop(into)] on_cancel: Callback<()>,
) -> impl IntoView {
    let field = NodeRef::<html::Input>::new();
    Effect::new(move || {
        if let Some(field) = field.get() {
            let _ = field.focus();
            field.select();
        }
    });
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        match event.key().as_str() {
            "Enter" => {
                event.prevent_default();
                on_save.run((event_target_value(&event), true));
            }
            "Escape" => {
                event.prevent_default();
                on_cancel.run(());
            }
            _ => {}
        }
    };
    view! {
        <input
            type="text" class="thread-title-field" aria-label=t!("Title", "Titre") autocomplete="off" dir="auto"
            maxlength=LONGEST_TITLE value=start node_ref=field on:keydown=on_key
            on:blur=move |event| {
                // The field may be going away with the whole screen.
                on_save.try_run((event_target_value(&event), false));
            }
        />
    }
}

/// The actions every thread has, then those of a conversation on screen.
fn entries(chat: Chat) -> Vec<MenuEntry> {
    let Some(thread) = chat.thread.get_untracked() else {
        return Vec::new();
    };
    let app = chat.app;
    let keys = |id| untrack(|| app.commands.shortcut(id));
    let can_act = untrack(|| chat.can_act());
    let mut entries = Vec::new();
    let find = MenuEntry::item(t!("Find in thread", "Rechercher dans le fil"), move || {
        app.commands.run("thread.find");
    });
    entries.push(find.icon(Icon::Search).shortcut(keys("thread.find")).into());
    if can_act {
        let last = chat.turns.with_untracked(|turns| {
            let ended = turns
                .iter()
                .rev()
                .find(|turn| turn.status != TurnStatus::Running);
            ended.map(|turn| turn.id.clone())
        });
        let none = last.is_none();
        entries.push(
            MenuEntry::item(t!("Fork", "Créer un fork"), move || {
                if let Some(turn) = last.clone() {
                    fork(chat, turn, RwSignal::new(false));
                }
            })
            .icon(Icon::GitFork)
            .tip(t!(
                "A new thread with this conversation",
                "Un nouveau fil avec cette conversation"
            ))
            .disabled(none)
            .into(),
        );
    }
    entries.push(
        MenuEntry::item(t!("Copy as Markdown", "Copier en Markdown"), move || {
            copy_conversation(chat)
        })
        .icon(Icon::MessageSquareText)
        .into(),
    );
    entries.push(tool_calls(chat));
    if can_act {
        entries.push(
            MenuEntry::item(
                t!("Restart the agent", "Redémarrer l’agent"),
                move || ask_restart(chat),
            )
            .icon(Icon::RotateCw)
            .tip(t!(
                "Same conversation, fresh process",
                "Même conversation, nouveau processus"
            ))
            .into(),
        );
    }
    entries.push(MenuEntry::Separator);
    entries.extend(thread_actions::menu(app, &thread));
    entries
}

/// Which calls show in the conversation.
fn tool_calls(chat: Chat) -> MenuEntry {
    let prefs = chat.app.prefs;
    MenuEntry::submenu(t!("Tool calls", "Appels d’outils"), move || {
        let shown = prefs.with_untracked(|prefs| prefs.tool_calls);
        ToolCalls::ALL
            .iter()
            .map(|&choice| {
                let choose = move || prefs.update(|prefs| prefs.tool_calls = choice);
                MenuEntry::item(choice.label(), choose)
                    .chosen(choice == shown)
                    .into()
            })
            .collect()
    })
    .icon(Icon::Wrench)
    .into()
}

/// Asks only when something would be interrupted.
fn ask_restart(chat: Chat) {
    let app = chat.app;
    let restart = move || {
        app.run_then(
            SessionRestart {
                thread_id: chat.id(),
            },
            move |()| {
                app.ui.toasts.info(t!(
                    "The agent starts afresh with your next message",
                    "L’agent repart à neuf à votre prochain message"
                ));
            },
        );
    };
    if untrack(|| {
        chat.thread
            .with(|t| t.as_ref().is_some_and(Thread::is_at_work))
    }) {
        app.ui.ask(
            Question::new(
                t!("Restart the agent now?", "Redémarrer l’agent maintenant ?"),
                t!("It is working. The turn stops here, and the conversation goes on with your next message.", "Il travaille. Le tour s’arrête ici, et la conversation reprend à votre prochain message."),
            ),
            vec![Choice::danger(t!("Stop and restart", "Arrêter et redémarrer"), restart)],
        );
    } else {
        restart();
    }
}
