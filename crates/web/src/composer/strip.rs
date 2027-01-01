//! Where the thread works, under the card: the folder or worktree, the branch and what the
//! agent may do. Styles: `styles/composer.css`.

use super::branches::{BranchButton, FromRemote};
use super::permissions::PermissionsButton;
use crate::app::use_app;
use crate::paths::file_name;
use crate::ui::{Align, Glyph, Icon, MenuButton, MenuEntry, Side};
use leptos::prelude::*;
use rustycrew_i18n::{Text, common, t, text, tf};
use rustycrew_proto::rpc::{GitBranches, GitSwitch};
use rustycrew_proto::{
    AgentInfo, Branch, Project, ProjectId, RunConfig, Thread, ThreadId, Workspace, WorkspaceKind,
};

const PREVIOUS: Text = text!("Previous worktree", "Worktree précédent");

/// A kind of workspace that only a newer server knows.
const UNKNOWN: Text = text!("Other workspace", "Autre espace de travail");

/// The name of a workspace: the folder of a worktree says more than its kind.
fn workspace_name(workspace: &Workspace) -> String {
    match workspace.kind {
        WorkspaceKind::Local => t!("Local checkout", "Dossier local").to_owned(),
        WorkspaceKind::Worktree => match file_name(&workspace.path) {
            // not translated
            "" => "Worktree".to_owned(),
            name => name.to_owned(),
        },
        WorkspaceKind::Unknown => UNKNOWN.get().to_owned(),
    }
}

fn workspace_label(kind: WorkspaceKind) -> &'static str {
    match kind {
        WorkspaceKind::Local => t!("Current checkout", "Dossier actuel"),
        WorkspaceKind::Worktree => t!("New worktree", "Nouveau worktree"),
        WorkspaceKind::Unknown => UNKNOWN.get(),
    }
}

fn workspace_icon(kind: WorkspaceKind) -> Icon {
    match kind {
        WorkspaceKind::Local => Icon::Folder,
        WorkspaceKind::Worktree => Icon::FolderGit2,
        WorkspaceKind::Unknown => Icon::Folder,
    }
}

/// The worktree of another thread, to go on in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shared {
    pub thread: ThreadId,
    pub branch: String,
}

impl Shared {
    /// `None` when the thread has no worktree, or not yet.
    pub fn of(thread: &Thread) -> Option<Self> {
        let place = &thread.workspace;
        let branch = place.branch.clone()?;
        (place.kind == WorkspaceKind::Worktree).then(|| Self {
            thread: thread.id.clone(),
            branch,
        })
    }
}

/// The worktree of the project that was used last.
pub fn previous_worktree<'a>(
    threads: impl Iterator<Item = &'a Thread>,
    project: &ProjectId,
) -> Option<Shared> {
    threads
        .filter(|thread| thread.project_id == *project && thread.archived_at.is_none())
        // It works where its thread does, and the worktree is not its own.
        .filter(|thread| !thread.is_side())
        .filter_map(|thread| Some((thread.last_activity_at, Shared::of(thread)?)))
        .max_by_key(|(at, _)| *at)
        .map(|(_, shared)| shared)
}

/// What the strip of a thread to be shows and changes.
#[derive(Clone, Copy)]
pub struct Setup {
    pub project: Memo<Option<Project>>,
    pub workspace: Signal<WorkspaceKind>,
    pub on_workspace: Callback<WorkspaceKind>,
    /// The worktree used last, on offer.
    pub previous: Memo<Option<Shared>>,
    /// The worktree to go on in, instead of `workspace`.
    pub shared: Memo<Option<Shared>>,
    pub on_shared: Callback<Shared>,
    /// Branch a new worktree starts from. `None` is the one the project is on.
    pub base: Signal<Option<String>>,
    pub on_base: Callback<Option<String>>,
    pub from_remote: FromRemote,
    /// The branch the project is on, see [`branch_of`].
    pub here: RwSignal<Option<String>>,
}

impl Setup {
    pub fn project_id(self) -> Signal<Option<ProjectId>> {
        Signal::derive(move || {
            self.project
                .with(|project| project.as_ref().map(|project| project.id.clone()))
        })
    }

    pub fn is_git(self) -> bool {
        self.project
            .with(|project| project.as_ref().is_some_and(|project| project.is_git))
    }

    /// No project, so no folder and no branch to choose.
    pub fn is_scratch(self) -> bool {
        self.project
            .with(|project| project.as_ref().is_some_and(|project| project.scratch))
    }

    pub fn workspace_label(self) -> &'static str {
        if self.shared.with(Option::is_some) {
            return PREVIOUS.get();
        }
        workspace_label(self.workspace.get())
    }

    pub fn workspace_icon(self) -> Icon {
        if self.shared.with(Option::is_some) {
            return Icon::FolderGit;
        }
        workspace_icon(self.workspace.get())
    }

    /// Where the thread may work, to choose from.
    pub fn workspaces(self) -> Vec<MenuEntry> {
        let entry = |kind| {
            let hint = match kind {
                WorkspaceKind::Local => t!(
                    "Work in the folder of the project",
                    "Travailler dans le dossier du projet"
                ),
                WorkspaceKind::Worktree => t!(
                    "Work on a branch and in a folder of its own",
                    "Travailler sur une branche et un dossier à part"
                ),
                WorkspaceKind::Unknown => "",
            };
            MenuEntry::item(workspace_label(kind), move || self.on_workspace.run(kind))
                .icon(workspace_icon(kind))
                .hint(hint)
                .chosen(Signal::derive(move || {
                    self.shared.with(Option::is_none) && self.workspace.get() == kind
                }))
                .into()
        };
        let again = |shared: Shared| {
            let branch = shared.branch.clone();
            let thread = shared.thread.clone();
            MenuEntry::item(PREVIOUS.get(), move || self.on_shared.run(shared.clone()))
                .icon(Icon::History)
                .hint(branch)
                .chosen(Signal::derive(move || {
                    self.shared
                        .with(|shared| shared.as_ref().is_some_and(|s| s.thread == thread))
                }))
                .into()
        };
        let mut entries = vec![
            MenuEntry::heading(common::WORKSPACE.get()),
            entry(WorkspaceKind::Local),
            entry(WorkspaceKind::Worktree),
        ];
        // The one in use stays on offer when another thread was busy since.
        let previous = untrack(|| self.shared.get().or_else(|| self.previous.get()));
        entries.extend(previous.map(again));
        entries
    }

    /// The branch the thread starts on.
    pub fn branch(self) -> Signal<Option<String>> {
        Signal::derive(move || {
            let shared = self.shared.get().map(|shared| shared.branch);
            shared
                .or_else(|| self.base.get())
                .or_else(|| self.here.get())
        })
    }

    pub fn pick_branch(self) -> Callback<Branch> {
        Callback::new(move |branch: Branch| {
            if branch.current {
                if self.shared.with_untracked(Option::is_some) {
                    self.on_workspace.run(WorkspaceKind::Local);
                }
                self.on_base.run(None);
                return;
            }
            self.on_workspace.run(WorkspaceKind::Worktree);
            self.on_base.run(Some(branch.name));
        })
    }

    /// Said under the branches, since picking one also changes the folder.
    pub fn branch_note(self) -> Signal<Option<String>> {
        Signal::derive(move || {
            let is_local = self.workspace.get() == WorkspaceKind::Local;
            (is_local || self.shared.with(Option::is_some)).then(|| {
                t!("Another branch opens in a new worktree: the files of this folder stay as they are.", "Une autre branche s’ouvre dans un nouveau worktree : les fichiers de ce dossier ne changent pas.")
                    .to_owned()
            })
        })
    }
}

/// The branch a project is on, read again when the project changes.
pub fn branch_of(project: Memo<Option<Project>>) -> RwSignal<Option<String>> {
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
    let is_git = Memo::new(move |_| setup.is_git());
    let opener = RwSignal::new(false);
    app.commands.on("composer.workspace", move || {
        if is_git.get_untracked() {
            opener.set(true);
        }
    });
    let permissions = RwSignal::new(false);
    app.commands
        .on("composer.permissions", move || permissions.set(true));
    view! {
        <div class="strip">
            <Show
                when=move || is_git.get()
                fallback=move || (!setup.is_scratch()).then(|| view! {
                    <span class="strip-fixed"><Glyph icon=Icon::Folder/><span class="control-label">{t!("Current checkout", "Dossier actuel")}</span></span>
                })
            >
                <MenuButton
                    label={common::WORKSPACE.get()} class="control control-xs" side=Side::Above align=Align::Start
                    command="composer.workspace" entries=move || setup.workspaces() opener disabled
                >
                    <Glyph icon=Signal::derive(move || setup.workspace_icon())/>
                    <span class="control-label">{move || setup.workspace_label()}</span>
                </MenuButton>
            </Show>
            <span class="strip-gap"></span>
            <Show when=move || is_git.get()>
                <BranchButton
                    project=setup.project_id() current=setup.branch() note=setup.branch_note()
                    on_pick=setup.pick_branch() on_create=None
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
        if thread.is_at_work() {
            app.ui.toasts.error(t!(
                "Stop the current turn to switch branches.",
                "Arrêtez le tour en cours pour changer de branche."
            ));
            return;
        }
        let words = if create {
            t!(
                "Failed to create and switch ref",
                "Impossible de créer la branche et d’y passer"
            )
        } else {
            t!("Failed to switch ref", "Impossible de changer de branche")
        };
        let reply = app.net.call(GitSwitch {
            thread_id: thread.id,
            branch,
            create,
        });
        leptos::task::spawn_local(async move {
            if let Err(error) = reply.await {
                app.ui
                    .toasts
                    .error(tf!("{words}: {}", "{words} : {}", error.message));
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
            borrowed: false,
        }
    }

    fn thread(id: &str, project: &str, at: i64, branch: Option<&str>) -> Thread {
        let config = RunConfig {
            agent: "claude".into(),
            model: None,
            effort: None,
            mode: rustycrew_proto::PermissionMode::default(),
            plan: false,
            options: Default::default(),
        };
        let workspace = Workspace {
            branch: branch.map(str::to_owned),
            ..workspace(WorkspaceKind::Worktree, "/w/x")
        };
        Thread::new(
            id.into(),
            project.into(),
            id.to_owned(),
            config,
            workspace,
            at,
        )
    }

    #[test]
    fn the_previous_worktree_is_the_one_used_last_in_the_project() {
        let found = |threads: &[Thread]| {
            let found = previous_worktree(threads.iter(), &"p".into());
            found.map(|shared| shared.branch)
        };
        assert_eq!(found(&[]), None);
        let mut local = thread("a", "p", 9, Some("main"));
        local.workspace.kind = WorkspaceKind::Local;
        let mut archived = thread("b", "p", 8, Some("old"));
        archived.archived_at = Some(8);
        let pending = thread("c", "p", 7, None);
        let other = thread("d", "q", 6, Some("theirs"));
        let mut all = vec![local, archived, pending, other];
        assert_eq!(found(&all), None);
        all.push(thread("e", "p", 1, Some("first")));
        all.push(thread("f", "p", 5, Some("second")));
        all.push(thread("g", "p", 3, Some("third")));
        assert_eq!(found(&all).as_deref(), Some("second"));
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
