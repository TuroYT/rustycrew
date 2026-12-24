//! Messages begun for threads that do not exist yet, above the threads.

use super::icon::ProjectIcon;
use super::row::discard_draft;
use crate::app::use_app;
use crate::composer::draft::{Draft, UnsentDraft, unsent};
use crate::router::Route;
use crate::thread_actions::open_project_settings;
use crate::ui::{Glyph, Icon, MenuEntry, copy};
use leptos::prelude::*;

/// What names a draft: how it starts, else what is attached.
fn title(draft: &UnsentDraft) -> String {
    match (draft.first_line.as_str(), draft.attachments) {
        ("", 0) => "Unsent draft".into(),
        ("", 1) => "1 attachment".into(),
        ("", n) => format!("{n} attachments"),
        (line, _) => line.to_owned(),
    }
}

#[component]
pub fn Drafts() -> impl IntoView {
    let app = use_app();
    let drafts = unsent(app);
    let shown = Memo::new(move |_| {
        let mut drafts = drafts.get();
        app.sidebar.filter.with(|filter| {
            drafts.retain(|draft| filter.is_empty() || filter.contains(&draft.project));
        });
        drafts
    });
    view! {
        <Show when=move || shown.with(|drafts| !drafts.is_empty())>
            <ul class="thread-list" aria-label="Unsent drafts">
                <For
                    each=move || shown.get()
                    key=|draft| (draft.project.clone(), draft.first_line.clone(), draft.attachments)
                    let:draft
                >
                    <DraftRow draft/>
                </For>
            </ul>
        </Show>
    }
}

#[component]
fn DraftRow(draft: UnsentDraft) -> impl IntoView {
    let app = use_app();
    let title = title(&draft);
    let id = StoredValue::new(draft.project.clone());
    let project = Memo::new(move |_| id.with_value(|id| app.shell.project(id)));
    let name = move || project.with(|p| p.as_ref().map(|p| p.name.clone()));
    let route = move || Route::New {
        project: Some(id.get_value()),
    };
    let current = Memo::new(move |_| app.router.workspace.with(|now| *now == route()));
    let discard = move || {
        let project = id.get_value();
        discard_draft(app, move || Draft::of_new_thread(&project));
    };
    let menu = move || {
        let path = project.with_untracked(|p| p.as_ref().map(|p| p.path.clone()));
        let path = path.unwrap_or_default();
        vec![
            MenuEntry::item("Copy path", move || copy(app, path.clone(), "Path")).into(),
            MenuEntry::item("Project settings", move || open_project_settings(app)).into(),
            MenuEntry::Separator,
            MenuEntry::item("Discard draft", discard).danger().into(),
        ]
    };
    let label = format!("Unsent draft: {title}");
    view! {
        <li
            class="thread card" class:current=current
            on:contextmenu=move |event| app.ui.context_menu(&event, menu())
        >
            <div class="thread-box">
                <a
                    class="thread-link" draggable="false" data-row=""
                    href=move || app.router.href(route())
                    aria-label=label aria-current=move || current.get().then_some("page")
                ></a>
                <div class="card-top">
                    <span class="card-origin">
                        <span class="unsent-mark"><Glyph icon=Icon::SquarePen/></span>
                        <ProjectIcon id=draft.project/>
                        <span class="card-project truncate" dir="auto">{name}</span>
                    </span>
                    <span class="corner">
                        <span class="corner-controls">
                            <button
                                type="button" class="corner-button" aria-label="Discard draft"
                                data-tip="Discard draft" on:click=move |_| discard()
                            >
                                <Glyph icon=Icon::X/>
                            </button>
                        </span>
                    </span>
                </div>
                <div class="card-middle">
                    <span class="row-title truncate" dir="auto">{title}</span>
                </div>
            </div>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_is_named_by_its_first_line_or_its_files() {
        let draft = |first_line: &str, attachments| UnsentDraft {
            project: "p".into(),
            first_line: first_line.into(),
            attachments,
            updated_at: 0,
        };
        assert_eq!(title(&draft("Fix it", 2)), "Fix it");
        assert_eq!(title(&draft("", 1)), "1 attachment");
        assert_eq!(title(&draft("", 2)), "2 attachments");
        assert_eq!(title(&draft("", 0)), "Unsent draft");
    }
}
