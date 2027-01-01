//! Where the thread works: its folder, the editors that open it, the scripts of the
//! project, the branch and its pull request.

use crate::app::{App, use_app};
use crate::composer::BranchButton;
use crate::panel::{self, Surface};
use crate::router::{Route, Section};
use crate::thread::editor;
use crate::ui::{Align, Glyph, Icon, MenuButton, MenuEntry, PrMark};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{t, tf};
use rustycrew_proto::rpc::GitSwitch;
use rustycrew_proto::{
    Branch as GitBranch, CheckState, Editor, FolderRef, Project, PullRequest, Thread, ThreadId,
    WorkspaceKind,
};

fn thread_of(app: App, id: StoredValue<ThreadId>) -> Memo<Option<Thread>> {
    Memo::new(move |_| id.with_value(|id| app.shell.thread(id)))
}

#[component]
pub fn Workspace(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    let workspace = Memo::new(move |_| {
        let thread = id.with_value(|id| app.shell.thread(id))?;
        Some((thread.workspace.kind, thread.workspace.path))
    });
    move || {
        workspace.get().map(|(kind, path)| {
            let (icon, label) = match kind {
                WorkspaceKind::Local => (Icon::Folder, t!("Local checkout", "Copie locale")),
                WorkspaceKind::Worktree => (Icon::FolderGit, t!("Worktree", "Worktree")),
                WorkspaceKind::Unknown => (
                    Icon::Folder,
                    t!("Other workspace", "Autre espace de travail"),
                ),
            };
            view! {
                <div class="details-row" data-tip=path data-tip-code="">
                    <Glyph icon/><span class="truncate">{label}</span>
                </div>
            }
        })
    }
}

/// A row that does something, and the menu of what else it can do.
#[component]
fn Split(
    icon: AnyView,
    label: String,
    #[prop(optional_no_strip)] tip: Option<String>,
    /// Shows its shortcut.
    #[prop(optional)]
    command: Option<&'static str>,
    #[prop(into)] on_press: Callback<()>,
    menu: &'static str,
    entries: impl Fn() -> Vec<MenuEntry> + Send + Sync + 'static,
) -> impl IntoView {
    let commands = use_app().commands;
    view! {
        <div class="details-split">
            <button
                type="button" class="details-row" data-tip=tip
                data-tip-keys=move || command.and_then(|id| commands.shortcut(id))
                on:click=move |_| on_press.run(())
            >
                {icon}<span class="truncate">{label}</span>
            </button>
            <MenuButton label=menu class="details-more" align=Align::End entries>
                <Glyph icon=Icon::ChevronDown/>
            </MenuButton>
        </div>
    }
}

#[component]
pub fn OpenIn(folder: Signal<FolderRef>) -> impl IntoView {
    let app = use_app();
    let chosen = Memo::new(move |_| editor::chosen(app));
    let open = move |editor: &Editor| {
        editor::open(app, folder.get_untracked(), editor, None, None);
    };
    let entries = move || {
        let chosen = chosen.get_untracked().map(|editor| editor.id);
        let editors = editor::editors(app).get_untracked();
        let entry = |editor: Editor| {
            let is_chosen = chosen.as_ref() == Some(&editor.id);
            let name = editor.name.clone();
            let pick = move || {
                app.prefs
                    .update(|prefs| prefs.default_editor = Some(editor.id.clone()));
                open(&editor);
            };
            MenuEntry::item(name, pick).chosen(is_chosen).into()
        };
        editors.into_iter().map(entry).collect()
    };
    // Nothing on another computer: its editors would not see the folder.
    move || {
        chosen.get().map(|editor| {
            let label = tf!("Open in {}", "Ouvrir dans {}", editor.name);
            view! {
                <Split
                    icon=editor::mark(&editor.id) label command="thread.open_editor" menu=t!("Choose an editor", "Choisir un éditeur")
                    on_press=move |()| open(&editor) entries
                />
            }
        })
    }
}

#[component]
pub fn Scripts(project: Memo<Option<Project>>) -> impl IntoView {
    let app = use_app();
    let edit = move || app.router.go(Route::Settings(Section::Projects));
    let can_run = move || app.shell.full_access();
    move || {
        let project = project.get().filter(|_| can_run())?;
        let Some(first) = project.actions.first().cloned() else {
            return Some(
                view! {
                    <button type="button" class="details-row" on:click=move |_| edit()>
                        <Glyph icon=Icon::Plus/><span class="truncate">{t!("Add project script", "Ajouter un script")}</span>
                    </button>
                }
                .into_any(),
            );
        };
        let project = StoredValue::new(project);
        let run = move |command: &str| {
            project.with_value(|project| app.open_terminal(&project.id, Some(command.to_owned())));
        };
        let entries = move || {
            let scripts = project.with_value(|project| project.actions.clone());
            let mut entries: Vec<MenuEntry> = scripts
                .into_iter()
                .map(|script| {
                    let icon = crate::actions::icon(script.icon);
                    let keys = crate::actions::keys_label(&script, app.commands.is_mac());
                    MenuEntry::item(script.name, move || run(&script.command))
                        .icon(icon)
                        .shortcut(keys)
                        .into()
                })
                .collect();
            entries.extend([
                MenuEntry::Separator,
                MenuEntry::item(t!("Edit project scripts", "Modifier les scripts"), edit)
                    .icon(Icon::Settings)
                    .into(),
            ]);
            entries
        };
        Some(
            view! {
                <Split
                    icon=view! { <Glyph icon=crate::actions::icon(first.icon)/> }.into_any() label=first.name tip=Some(first.command.clone())
                    menu=t!("Project scripts", "Scripts du projet") on_press=move |()| run(&first.command) entries
                />
            }
            .into_any(),
        )
    }
}

#[component]
pub fn Branch(id: StoredValue<ThreadId>) -> impl IntoView {
    let app = use_app();
    let thread = thread_of(app, id);
    let with = move |read: fn(&Thread) -> Option<String>| {
        Signal::derive(move || thread.with(|thread| thread.as_ref().and_then(read)))
    };
    let branch = with(|thread| thread.workspace.branch.clone());
    let project = Signal::derive(move || {
        thread.with(|thread| thread.as_ref().map(|thread| thread.project_id.clone()))
    });
    let request = Memo::new(move |_| {
        thread.with(|thread| {
            thread
                .as_ref()
                .and_then(|thread| thread.pull_request.clone())
        })
    });
    let is_locked = Signal::derive(move || {
        let is_busy = thread.with(|thread| {
            thread
                .as_ref()
                .is_none_or(|thread| thread.status.is_busy() || thread.archived_at.is_some())
        });
        is_busy || !app.shell.full_access()
    });
    let switch = move |branch: String, create: bool| {
        let reply = app.net.call(GitSwitch {
            thread_id: id.get_value(),
            branch,
            create,
        });
        spawn_local(async move {
            if let Err(error) = reply.await {
                let text = tf!(
                    "Failed to switch branch: {}",
                    "Impossible de changer de branche : {}",
                    error.message
                );
                app.ui.toasts.error(text);
            }
        });
    };
    view! {
        <Show when=move || branch.with(Option::is_some)>
            <BranchButton
                project current=branch disabled=is_locked from_remote=None row=true
                on_pick=Callback::new(move |branch: GitBranch| switch(branch.name, false))
                on_create=Some(Callback::new(move |name: String| switch(name, true)))
            />
        </Show>
        {move || request.get().map(|request| request_row(app, request))}
    }
}

fn checks(state: CheckState) -> Option<&'static str> {
    match state {
        CheckState::None => None,
        CheckState::Pending => Some(t!("Checks running", "Vérifications en cours")),
        CheckState::Passing => Some(t!("Checks passed", "Vérifications réussies")),
        CheckState::Failing => Some(t!("Checks failed", "Vérifications échouées")),
    }
}

fn request_row(app: App, request: PullRequest) -> impl IntoView {
    let number = request.number;
    let class = match request.checks {
        CheckState::Passing => "checks-passed",
        CheckState::Failing => "checks-failed",
        CheckState::None | CheckState::Pending => "",
    };
    view! {
        <button
            type="button" class="details-row details-request"
            on:click=move |_| panel::open(app, Surface::PullRequest(number))
        >
            <PrMark state=request.state/>
            <span class="details-lines">
                <span class="truncate" dir="auto">{request.title}</span>
                <small>
                    {format!("#{number}")}
                    {checks(request.checks).map(|text| view! { <span class=class>{text}</span> })}
                </small>
            </span>
        </button>
    }
}
