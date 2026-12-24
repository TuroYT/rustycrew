//! One thread in the sidebar.

use super::rename::RenameField;
use crate::app::use_app;
use crate::clock::Ago;
use crate::router::Route;
use crate::state::sidebar::{Mark, mark};
use crate::thread_actions;
use crate::ui::{Glyph, Icon, MenuButton, Renaming, StatusMark};
use leptos::prelude::*;
use rustycrew_proto::rpc::ThreadPatch;
use rustycrew_proto::*;

/// What a waiting thread wants, in a few words.
fn wants(status: ThreadStatus) -> Option<&'static str> {
    match status {
        ThreadStatus::NeedsApproval => Some("Approval"),
        ThreadStatus::NeedsAnswer => Some("Question"),
        _ => None,
    }
}

#[component]
pub fn ThreadRow(
    id: ThreadId,
    /// Adds a line with the project, for groups that mix them.
    #[prop(optional)]
    show_project: bool,
) -> impl IntoView {
    let app = use_app();
    let id = StoredValue::new(id);
    let thread = Memo::new(move |_| id.with_value(|id| app.shell.thread(id)));
    let title = Memo::new(move |_| {
        thread.with(|t| t.as_ref().map(|t| t.title.clone()).unwrap_or_default())
    });
    let current = Memo::new(move |_| app.router.thread().as_ref() == Some(&id.get_value()));
    let shape = Memo::new(move |_| {
        let mark = thread.with(|t| t.as_ref().map_or(Mark::Idle, mark));
        // What is on screen is being read.
        if mark == Mark::Unread && current.get() {
            Mark::Idle
        } else {
            mark
        }
    });
    let renaming = Memo::new(move |_| {
        app.ui
            .renaming
            .with(|r| matches!(r, Some(Renaming::Thread(t)) if *t == id.get_value()))
    });
    let context = Memo::new(move |_| {
        thread.with(|thread| {
            let thread = thread.as_ref().filter(|_| show_project)?;
            let project = app.shell.project(&thread.project_id)?.name;
            Some(match wants(thread.status) {
                Some(wants) => (project, Some(wants)),
                None => (project, None),
            })
        })
    });
    let entries = move || {
        thread.with_untracked(|t| {
            t.as_ref()
                .map(|t| thread_actions::menu(app, t))
                .unwrap_or_default()
        })
    };
    view! {
        <div class="row" class:current=move || current.get()>
            {move || if renaming.get() {
                let row = format!("[data-thread='{}']", id.get_value());
                let save = move |name: String| app.patch(&id.get_value(), ThreadPatch {
                    title: Some(name),
                    ..ThreadPatch::default()
                });
                view! { <RenameField name=title.get_untracked() label="Thread title" row on_rename=save/> }.into_any()
            } else {
                view! {
                    <a
                        class="row-link"
                        class:unread=move || shape.get() == Mark::Unread
                        href=move || app.router.href(Route::Thread(id.get_value()))
                        data-row=""
                        data-thread=id.get_value().into_string()
                        aria-current=move || current.get().then_some("page")
                        on:click=move |_| app.ui.nav_open.set(false)
                        on:contextmenu=move |event| app.ui.context_menu(&event, entries())
                    >
                        <StatusMark mark=shape/>
                        <span class="row-text">
                            <span class="row-title" dir="auto">{title}</span>
                            {move || context.get().map(|(project, wants)| view! {
                                <span class="row-context">
                                    <span dir="auto">{project}</span>
                                    {wants.map(|wants| view! { <span class="row-wants">{wants}</span> })}
                                </span>
                            })}
                        </span>
                        <span class="row-time">
                            <Ago at=Signal::derive(move || {
                                thread.with(|t| t.as_ref().map_or(0, |t| t.last_activity_at))
                            })/>
                        </span>
                    </a>
                    <MenuButton label=move || format!("Actions for {}", title.get()) class="icon-button row-more" entries>
                        <Glyph icon=Icon::Ellipsis/>
                    </MenuButton>
                }.into_any()
            }}
        </div>
    }
}
