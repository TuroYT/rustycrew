//! Where the thread works, under the card: the folder or worktree, the branch and what the
//! agent may do. Styles: `styles/composer.css`.

use super::branches::{BranchButton, FromRemote};
use super::permissions::PermissionsButton;
use crate::app::use_app;
use crate::ui::{Align, Glyph, Icon, MenuButton, MenuEntry, Side};
use leptos::prelude::*;
use rustycrew_proto::rpc::{GitBranches, GitSwitch};
use rustycrew_proto::{
    AgentInfo, Branch, Project, ProjectId, RunConfig, Thread, Workspace, WorkspaceKind,
};

/// The name of a workspace: the folder of a worktree says more than its kind.
fn workspace_name(workspace: &Workspace) -> String {
    match workspace.kind {
        WorkspaceKind::Local => "Local checkout".to_owned(),
        WorkspaceKind::Worktree => workspace
            .path
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or("Worktree")
            .to_owned(),
    }
}

fn workspace_label(kind: WorkspaceKind) -> &'static str {
    match kind {
        WorkspaceKind::Local => "Current checkout",
        WorkspaceKind::Worktree => "New worktree",
    }
}

fn workspace_icon(kind: WorkspaceKind) -> Icon {
    match kind {
        WorkspaceKind::Local => Icon::Folder,
        WorkspaceKind::Worktree => Icon::FolderGit2,
    }
}

/// What the strip of a thread to be shows and changes.
#[derive(Clone, Copy)]
pub struct Setup {
    pub project: Memo<Option<Project>>,
    pub workspace: Signal<WorkspaceKind>,
    pub on_workspace: Callback<WorkspaceKind>,
    /// Branch a new worktree starts from. `None` is the one the project is on.
    pub base: Signal<Option<String>>,
    pub on_base: Callback<Option<String>>,
    pub from_remote: FromRemote,
}

/// The branch a project is on, read again when the project changes.
fn branch_of(project: Memo<Option<Project>>) -> RwSignal<Option<String>> {
    let app = use_app();
    let branch = RwSignal::new(None);
    let id = Memo::new(move |_| {
        project.with(|project| project.as_ref().filter(|p| p.is_git).map(|p| p.id.clone()))
    });
    Effect::new(move |_| {
        branch.set(None);
        let Some(project_id) = id.get() else {
            return;
        };
        let asked = project_id.clone();
        // The current one comes first.
        let reply = app.net.call(GitBranches {
            project_id,
            query: String::new(),
            cursor: None,
            limit: 1,
        });
        leptos::task::spawn_local(async move {
            // The list tells why it cannot be read when it is opened.
            let Ok(page) = reply.await else {
                return;
            };
            if id.try_get_untracked().flatten() == Some(asked) {
                let current = page.branches.into_iter().find(|branch| branch.current);
                branch.try_set(current.map(|branch| branch.name));
            }
        });
    });
    branch
}

/// Under the message that starts a thread.
#[component]
pub fn SetupStrip(
    setup: Setup,
    agent: Memo<Option<AgentInfo>>,
    #[prop(into)] config: Signal<RunConfig>,
    on_config: Callback<RunConfig>,
    #[prop(into)] disabled: Signal<bool>,
) -> impl IntoView {
    let app = use_app();
    let is_git = Memo::new(move |_| {
        setup
            .project
            .with(|project| project.as_ref().is_some_and(|project| project.is_git))
    });
    let here = branch_of(setup.project);
    let opener = RwSignal::new(false);
    app.commands.on("composer.workspace", move || {
        if is_git.get_untracked() {
            opener.set(true);
        }
    });
    let permissions = RwSignal::new(false);
    app.commands
        .on("composer.permissions", move || permissions.set(true));
    let entries = move || {
        let mut entries = vec![MenuEntry::heading("Workspace")];
        for kind in [WorkspaceKind::Local, WorkspaceKind::Worktree] {
            let chosen = Signal::derive(move || setup.workspace.get() == kind);
            entries.push(
                MenuEntry::item(workspace_label(kind), move || setup.on_workspace.run(kind))
                    .icon(workspace_icon(kind))
                    .hint(match kind {
                        WorkspaceKind::Local => "Work in the folder of the project",
                        WorkspaceKind::Worktree => "Work on a branch and in a folder of its own",
                    })
                    .chosen(chosen)
                    .into(),
            );
        }
        entries
    };
    let project_id = Signal::derive(move || {
        setup
            .project
            .with(|project| project.as_ref().map(|project| project.id.clone()))
    });
    let is_local = move || setup.workspace.get() == WorkspaceKind::Local;
    let shown = Signal::derive(move || setup.base.get().or_else(|| here.get()));
    let pick = Callback::new(move |branch: Branch| {
        if branch.current {
            setup.on_base.run(None);
            return;
        }
        setup.on_workspace.run(WorkspaceKind::Worktree);
        setup.on_base.run(Some(branch.name));
    });
    let note = Signal::derive(move || {
        is_local().then(|| {
            "Another branch opens in a new worktree: the files of this folder stay as they are."
                .to_owned()
        })
    });
    view! {
        <div class="strip">
            <Show
                when=move || is_git.get()
                fallback=|| view! {
                    <span class="strip-fixed"><Glyph icon=Icon::Folder/><span class="control-label">"Current checkout"</span></span>
                }
            >
                <MenuButton
                    label="Workspace" class="control control-xs" side=Side::Above align=Align::Start
                    command="composer.workspace" entries opener disabled
                >
                    <Glyph icon=Signal::derive(move || workspace_icon(setup.workspace.get()))/>
                    <span class="control-label">{move || workspace_label(setup.workspace.get())}</span>
                </MenuButton>
            </Show>
            <span class="strip-gap"></span>
            <Show when=move || is_git.get()>
                <BranchButton
                    project=project_id current=shown note on_pick=pick on_create=None
                    from_remote=Some(setup.from_remote) disabled
                />
            </Show>
            <PermissionsButton
                agent config on_change=on_config class="control control-xs strip-permissions" opener=permissions
            />
        </div>
    }
}

/// Under the message field of a thread, for those who asked for it in the settings. The
/// folder cannot change any more; the branch can, between two turns.
#[component]
pub fn ThreadStrip(
    thread: Memo<Option<Thread>>,
    #[prop(into)] disabled: Signal<bool>,
) -> impl IntoView {
    let app = use_app();
    let workspace = Memo::new(move |_| {
        thread.with(|thread| thread.as_ref().map(|thread| thread.workspace.clone()))
    });
    let project = Signal::derive(move || -> Option<ProjectId> {
        thread.with(|thread| thread.as_ref().map(|thread| thread.project_id.clone()))
    });
    let branch =
        Signal::derive(move || workspace.with(|workspace| workspace.as_ref()?.branch.clone()));
    let switch = move |branch: String, create: bool| {
        let Some(thread) = thread.get_untracked() else {
            return;
        };
        if thread.status.is_busy() {
            app.ui
                .toasts
                .error("Stop the current turn to switch branches.");
            return;
        }
        let words = if create {
            "Failed to create and switch ref"
        } else {
            "Failed to switch ref"
        };
        let reply = app.net.call(GitSwitch {
            thread_id: thread.id,
            branch,
            create,
        });
        leptos::task::spawn_local(async move {
            if let Err(error) = reply.await {
                app.ui.toasts.error(format!("{words}: {}", error.message));
            }
        });
    };
    let kind =
        move || workspace.with(|workspace| workspace.as_ref().map(|workspace| workspace.kind));
    let name = move || workspace.with(|workspace| workspace.as_ref().map(workspace_name));
    let path = move || {
        workspace.with(|workspace| workspace.as_ref().map(|workspace| workspace.path.clone()))
    };
    let icon = Signal::derive(move || match kind() {
        Some(WorkspaceKind::Worktree) => Icon::FolderGit,
        _ => Icon::Folder,
    });
    view! {
        <div class="strip">
            <span class="strip-fixed" data-tip=path>
                <Glyph icon/><span class="control-label">{name}</span>
            </span>
            <span class="strip-gap"></span>
            <BranchButton
                project current=branch disabled from_remote=None
                on_pick=Callback::new(move |branch: Branch| switch(branch.name, false))
                on_create=Some(Callback::new(move |name: String| switch(name, true)))
            />
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(kind: WorkspaceKind, path: &str) -> Workspace {
        Workspace {
            kind,
            path: path.into(),
            branch: None,
            base_branch: None,
        }
    }

    #[test]
    fn a_worktree_is_named_after_its_folder() {
        let name = |kind, path| workspace_name(&workspace(kind, path));
        assert_eq!(
            name(WorkspaceKind::Worktree, "/w/ledger/fix-écran"),
            "fix-écran"
        );
        assert_eq!(name(WorkspaceKind::Worktree, "/w/fix/"), "fix");
        assert_eq!(name(WorkspaceKind::Worktree, "/"), "Worktree");
        assert_eq!(name(WorkspaceKind::Worktree, ""), "Worktree");
        assert_eq!(name(WorkspaceKind::Local, "/w/ledger"), "Local checkout");
    }
}
