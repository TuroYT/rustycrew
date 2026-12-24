//! The bar above a conversation. Styles: `styles/thread.css`.

use super::chat::Chat;
use super::export::copy_conversation;
use super::turn::fork;
use crate::layout::{Crumb, DetailsToggle, WorkspaceHeader};
use crate::prefs::ToolCalls;
use crate::router::Route;
use crate::thread_actions;
use crate::ui::{Choice, Glyph, Icon, MenuButton, MenuEntry, Question};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::rpc::{SessionRestart, ThreadPatch};
use rustycrew_proto::*;

/// The server cuts longer titles.
const LONGEST_TITLE: &str = "200";

/// Project and title, then what can be done.
#[component]
pub fn Header() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let project = Memo::new(move |_| {
        let id = chat
            .thread
            .with(|thread| thread.as_ref().map(|t| t.project_id.clone()))?;
        app.shell.project(&id).map(|project| (id, project.name))
    });
    let crumbs = move || {
        view! {
            {move || project.get().map(|(id, name)| view! {
                <Crumb href=app.router.href(Route::New { project: Some(id) })>
                    <Glyph icon=Icon::Folder/>{name}
                </Crumb>
            })}
            <li aria-current="page"><Title/></li>
        }
    };
    let actions = move || {
        view! {
            <MenuButton label="Thread actions" entries=move || entries(chat)>
                <Glyph icon=Icon::Ellipsis/>
            </MenuButton>
            <DetailsToggle/>
        }
    };
    view! { <WorkspaceHeader crumbs actions/> }
}

/// The title, which becomes a field when pressed.
#[component]
fn Title() -> impl IntoView {
    let chat = Chat::expect();
    let title = Memo::new(move |_| {
        chat.thread
            .with(|thread| thread.as_ref().map(|t| t.title.clone()).unwrap_or_default())
    });
    let editing = RwSignal::new(false);
    let button = NodeRef::<html::Button>::new();
    let close = move |refocus: bool| {
        editing.set(false);
        if refocus {
            request_animation_frame(move || {
                if let Some(button) = button.try_get_untracked().flatten() {
                    let _ = button.focus();
                }
            });
        }
    };
    let save = move |text: String| {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() && title.with_untracked(|title| *title != text) {
            let patch = ThreadPatch {
                title: Some(text),
                ..ThreadPatch::default()
            };
            chat.app.patch(&chat.id(), patch);
        }
    };
    view! {
        <h1 class="thread-heading truncate" dir="auto">
            <Show
                when=move || editing.get()
                fallback=move || view! {
                    <Show when=move || chat.app.shell.full_access() fallback=move || title.get()>
                        <button
                            type="button" class="thread-title" node_ref=button data-tip="Rename"
                            on:click=move |_| editing.set(true)
                        >
                            {title}
                        </button>
                    </Show>
                }
            >
                <TitleField
                    start=title.get_untracked()
                    on_save=move |(text, by_key): (String, bool)| {
                        if editing.get_untracked() {
                            close(by_key);
                            save(text);
                        }
                    }
                    on_cancel=move |()| close(true)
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
            type="text" class="input thread-title-field" aria-label="Title" autocomplete="off" dir="auto"
            maxlength=LONGEST_TITLE value=start node_ref=field on:keydown=on_key
            on:blur=move |event| {
                // The field may be going away with the whole screen.
                on_save.try_run((event_target_value(&event), false));
            }
        />
    }
}

/// What this menu adds to the actions that every thread has.
fn entries(chat: Chat) -> Vec<MenuEntry> {
    let Some(thread) = chat.thread.get_untracked() else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    if untrack(|| chat.can_act()) {
        let last = chat.turns.with_untracked(|turns| {
            let ended = turns
                .iter()
                .rev()
                .find(|turn| turn.status != TurnStatus::Running);
            ended.map(|turn| turn.id.clone())
        });
        let hint = if last.is_some() {
            "A new thread with this conversation"
        } else {
            "After the first answer"
        };
        entries.extend([
            MenuEntry::item("Fork", {
                let last = last.clone();
                move || {
                    if let Some(turn) = last.clone() {
                        fork(&chat, turn);
                    }
                }
            })
            .icon(Icon::GitFork)
            .hint(hint)
            .disabled(last.is_none())
            .into(),
            MenuEntry::item("Restart the agent", move || ask_restart(chat))
                .icon(Icon::RefreshCw)
                .hint("Same conversation, fresh process")
                .into(),
        ]);
    }
    entries.push(
        MenuEntry::item("Copy as Markdown", move || copy_conversation(chat))
            .icon(Icon::Copy)
            .into(),
    );
    entries.push(MenuEntry::Separator);
    let shown = chat.app.prefs.with_untracked(|prefs| prefs.tool_calls);
    entries.push(MenuEntry::heading("Tool calls"));
    let prefs = chat.app.prefs;
    entries.extend(ToolCalls::ALL.iter().map(|&choice| {
        MenuEntry::item(choice.label(), move || {
            prefs.update(|prefs| prefs.tool_calls = choice)
        })
        .chosen(choice == shown)
        .into()
    }));
    entries.push(MenuEntry::Separator);
    entries.extend(thread_actions::menu(chat.app, &thread));
    entries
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
                app.ui
                    .toasts
                    .info("The agent starts afresh with your next message");
            },
        );
    };
    if untrack(|| chat.status().is_busy()) {
        app.ui.ask(
            Question::new(
                "Restart the agent now?",
                "It is working. The turn stops here, and the conversation goes on with your next message.",
            ),
            vec![Choice::danger("Stop and restart", restart)],
        );
    } else {
        restart();
    }
}
