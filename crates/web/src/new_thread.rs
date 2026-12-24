//! Starting a thread. Styles: `styles/composer.css`.

use crate::app::{App, use_app};
use crate::composer::blocker::{self, Facts};
use crate::composer::draft::{Draft, Pending};
use crate::composer::editor::Editor;
use crate::composer::input::AppCommand;
use crate::composer::pickers::initial_config;
use crate::composer::tune;
use crate::layout::{Crumb, WorkspaceHeader};
use crate::router::Route;
use crate::ui::{Button, Glyph, Icon, Kind, Overlay, Segmented, Select, SelectOption};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{GitBranches, ThreadCreate};
use rustycrew_proto::{Branch, ProjectId, RunConfig, WorkspaceKind};

/// The branches a worktree can start from: the current one is the default, then local
/// branches by last commit, then those only on a remote.
pub fn branch_options(branches: &[Branch]) -> Vec<SelectOption> {
    let current = branches.iter().find(|branch| branch.current);
    let mut options = vec![SelectOption {
        hint: "Where the project is now".to_owned(),
        ..SelectOption::new(
            "",
            current.map_or_else(
                || "Current branch".to_owned(),
                |branch| format!("Current branch ({})", branch.name),
            ),
        )
    }];
    let mut sorted: Vec<&Branch> = branches.iter().filter(|branch| !branch.current).collect();
    sorted.sort_by(|a, b| {
        a.remote
            .cmp(&b.remote)
            .then(b.committed_at.cmp(&a.committed_at))
            .then(a.name.cmp(&b.name))
    });
    options.extend(sorted.into_iter().map(|branch| {
        SelectOption {
            group: if branch.remote { "Remote" } else { "Local" }.to_owned(),
            hint: branch
                .checked_out_at
                .as_ref()
                .map_or_else(String::new, |_| "Checked out elsewhere".to_owned()),
            ..SelectOption::new(branch.name.clone(), branch.name.clone())
        }
    }));
    options
}

/// What is known about the branches of the chosen project.
#[derive(Clone, Debug, PartialEq)]
enum Branches {
    /// Nothing asked yet, or the project is not a repository.
    Idle,
    Loading,
    Ready(Vec<Branch>),
    Failed(String),
}

/// The workspace to start in: what was asked for, unless the project is no repository.
fn workspace_for(wanted: Option<WorkspaceKind>, is_git: bool) -> WorkspaceKind {
    wanted.filter(|_| is_git).unwrap_or(WorkspaceKind::Local)
}

fn load_branches(
    app: App,
    project: ProjectId,
    state: RwSignal<Branches>,
    latest: StoredValue<u64>,
) {
    latest.update_value(|latest| *latest += 1);
    let mine = latest.get_value();
    state.set(Branches::Loading);
    let reply = app.net.call(GitBranches {
        project_id: project,
        query: String::new(),
        cursor: None,
        // As many as the server gives at once.
        limit: 200,
    });
    spawn_local(async move {
        let answer = reply.await;
        if latest.try_get_value() != Some(mine) {
            return;
        }
        let _ = state.try_set(match answer {
            Ok(page) => Branches::Ready(page.branches),
            Err(error) => Branches::Failed(error.message),
        });
    });
}

/// The start screen.
#[component]
pub fn NewThread(
    /// Preselected by the address. `None` means the last one used, `Prefs::last_project`.
    project_id: Option<ProjectId>,
) -> impl IntoView {
    let app = use_app();
    let last = app.prefs.with_untracked(|p| p.last_project.clone());
    let chosen = RwSignal::new(project_id.or(last));
    let project = Memo::new(move |_| {
        chosen
            .get()
            .and_then(|id| app.shell.project(&id))
            .or_else(|| app.shell.projects.with(|list| list.first().cloned()))
    });
    // What the first turn uses. It follows the project until the user chooses something.
    let touched = RwSignal::new(false);
    let config = RwSignal::new(app.shell.settings.get_untracked().default_config);
    Effect::new(move |_| {
        let project = project.get();
        let settings = app.shell.settings.get();
        let last = app.prefs.with_untracked(|prefs| prefs.last_config.clone());
        if touched.get_untracked() {
            return;
        }
        let next = app.shell.agents.with(|agents| {
            initial_config(
                project.as_ref().and_then(|p| p.default_config.as_ref()),
                last.as_ref(),
                &settings,
                agents,
            )
        });
        config.set(next);
    });
    let on_config = Callback::new(move |next: RunConfig| {
        touched.set(true);
        config.set(next);
    });

    // Where the work happens.
    let wanted = RwSignal::new(None::<WorkspaceKind>);
    let workspace = Memo::new(move |_| {
        let project = project.get();
        let is_git = project.as_ref().is_some_and(|p| p.is_git);
        let fallback = project
            .and_then(|p| p.default_workspace)
            .or_else(|| app.prefs.with_untracked(|prefs| prefs.last_workspace))
            .unwrap_or_else(|| app.shell.settings.with_untracked(|s| s.default_workspace));
        workspace_for(wanted.get().or(Some(fallback)), is_git)
    });
    let base = RwSignal::new(String::new());
    let branches = RwSignal::new(Branches::Idle);
    let latest = StoredValue::new(0u64);
    Effect::new(move |_| {
        base.set(String::new());
        let project = project.get();
        match project.filter(|p| p.is_git && workspace.get() == WorkspaceKind::Worktree) {
            Some(project) => load_branches(app, project.id, branches, latest),
            None => {
                latest.update_value(|latest| *latest += 1);
                branches.set(Branches::Idle);
            }
        }
    });

    let project_options = Signal::derive(move || {
        app.shell.projects.with(|list| {
            list.iter()
                .map(|p| SelectOption {
                    hint: p.path.clone(),
                    ..SelectOption::new(p.id.as_str(), &p.name)
                })
                .collect::<Vec<_>>()
        })
    });
    let branch_choices = Signal::derive(move || match branches.get() {
        Branches::Ready(list) => branch_options(&list),
        _ => branch_options(&[]),
    });

    let blocker = Memo::new(move |_| {
        let project = project.get();
        let agent = config.with(|config| config.agent.clone());
        app.shell.agents.with(|agents| {
            blocker::find(&Facts {
                full_access: app.shell.full_access(),
                archived: false,
                needs_project: true,
                project: project.as_ref(),
                agents,
                agent: &agent,
            })
        })
    });

    let submit = Callback::new(move |pending: Pending| {
        let Some(project) = project.get_untracked() else {
            return;
        };
        let kind = workspace.get_untracked();
        let config = config.get_untracked();
        app.prefs.update(|prefs| {
            prefs.last_project = Some(project.id.clone());
            prefs.last_config = Some(config.clone());
            prefs.last_workspace = Some(kind);
        });
        let base_branch = Some(base.get_untracked())
            .filter(|branch| !branch.is_empty() && kind == WorkspaceKind::Worktree);
        let project_id = project.id.clone();
        let reply = app.net.call(ThreadCreate {
            project_id: project.id,
            config,
            workspace: kind,
            base_branch,
            start_from_remote: false,
            message: Some(pending.message.clone()),
        });
        spawn_local(async move {
            let draft = Draft::of_new_thread(&project_id);
            match reply.await {
                Ok(thread) => {
                    draft.succeed(&pending);
                    app.shell.put_thread(thread.clone());
                    if draft.is_shown() {
                        app.router.go(Route::Thread(thread.id));
                    } else {
                        app.ui.toasts.info(format!("Started \"{}\".", thread.title));
                    }
                }
                Err(error) => draft.fail(&pending, &error),
            }
        });
    });
    let command = Callback::new(move |command: AppCommand| {
        match tune(app, command, config.into(), on_config) {
            Some(AppCommand::Fork) => app
                .ui
                .toasts
                .info("There is nothing to fork yet. Start the thread first."),
            Some(AppCommand::New) => app.ui.toasts.info("This already is a new thread."),
            _ => {}
        }
    });
    let editor_project = Signal::derive(move || project.get().map(|p| p.id));

    view! {
        <WorkspaceHeader crumbs=|| view! { <Crumb>"New thread"</Crumb> }/>
        <div class="new-thread">
            {move || match project.get() {
                None => view! {
                    <div class="new-thread-empty">
                        <Glyph icon=Icon::Folder/>
                        <h2>"Start with a project"</h2>
                        <p>
                            "A project is a folder on the machine that runs RustyCrew, where the "
                            "agent works. Add one, then write what you want done."
                        </p>
                        <Button kind=Kind::Primary icon=Icon::Plus on:click=move |_| app.ui.show(Overlay::AddProject)>
                            "Add a project"
                        </Button>
                    </div>
                }.into_any(),
                Some(current) => {
                    let is_git = current.is_git;
                    let draft = Draft::of_new_thread(&current.id);
                    let path = current.path;
                    view! {
                        <div class="new-thread-form lane">
                            <div class="new-thread-setup">
                                <div class="new-thread-field">
                                    <span class="new-thread-label">"Project"</span>
                                    <Select
                                        label="Project" options=project_options icon=Icon::Folder
                                        value=Signal::derive(move || project.get().map(|p| p.id.into_string()).unwrap_or_default())
                                        on_change=move |id: String| {
                                            let id = ProjectId::from(id);
                                            if let Some(before) = project.get_untracked() {
                                                let before = Draft::of_new_thread(&before.id);
                                                Draft::of_new_thread(&id).take_from(&before);
                                            }
                                            chosen.set(Some(id));
                                            wanted.set(None);
                                        }
                                    />
                                </div>
                                <div class="new-thread-field">
                                    <span class="new-thread-label">"Work in"</span>
                                    <Segmented
                                        label="Where the agent works"
                                        options=vec![(WorkspaceKind::Local, "This folder"), (WorkspaceKind::Worktree, "New worktree")]
                                        value=workspace
                                        on_change=move |kind: WorkspaceKind| wanted.set(Some(kind))
                                        disabled=!is_git
                                    />
                                </div>
                                <Show when=move || workspace.get() == WorkspaceKind::Worktree>
                                    <div class="new-thread-field">
                                        <span class="new-thread-label">"Start from"</span>
                                        <Select
                                            label="Base branch" options=branch_choices icon=Icon::GitBranch
                                            value=base
                                            on_change=move |branch: String| base.set(branch)
                                            disabled=Signal::derive(move || !matches!(branches.get(), Branches::Ready(_)))
                                        />
                                    </div>
                                </Show>
                            </div>
                            <p class="new-thread-note" role="status">
                                {move || match (is_git, workspace.get(), branches.get()) {
                                    (false, _, _) => "This folder is not a git repository, so the agent works in it directly: there are no worktrees to make.".to_owned(),
                                    (true, WorkspaceKind::Local, _) => "The agent edits the files in this folder.".to_owned(),
                                    (true, WorkspaceKind::Worktree, Branches::Loading) => "Reading the branches...".to_owned(),
                                    (true, WorkspaceKind::Worktree, Branches::Failed(why)) => {
                                        format!("The branches could not be read: {why} The worktree will start from the current branch.")
                                    }
                                    (true, WorkspaceKind::Worktree, _) => {
                                        "The agent gets its own branch and folder, so your files stay as they are.".to_owned()
                                    }
                                }}
                                " "
                                <code class="mono">{path}</code>
                            </p>
                        </div>
                        <Editor
                            draft=draft project_id=editor_project thread_id=None
                            config on_config blocker
                            running=Signal::derive(|| false)
                            history=Callback::new(|()| Vec::new())
                            context=Signal::derive(|| None)
                            on_submit=submit on_command=command
                            send_label="Start thread" duplicates=true
                        />
                    }.into_any()
                }
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str, remote: bool, current: bool, committed_at: i64) -> Branch {
        Branch {
            name: name.to_owned(),
            remote,
            current,
            checked_out_at: None,
            committed_at,
            default: false,
            pr: None,
        }
    }

    fn names(options: &[SelectOption]) -> Vec<&str> {
        options.iter().map(|o| o.label.as_str()).collect()
    }

    #[test]
    fn no_branches_still_offers_the_default() {
        let options = branch_options(&[]);
        assert_eq!(names(&options), ["Current branch"]);
        assert_eq!(options[0].value, "");
    }

    #[test]
    fn one_branch_is_the_current_one() {
        let options = branch_options(&[branch("main", false, true, 5)]);
        assert_eq!(names(&options), ["Current branch (main)"]);
    }

    #[test]
    fn locals_come_before_remotes_and_newest_first() {
        let options = branch_options(&[
            branch("origin/old", true, false, 9),
            branch("main", false, true, 1),
            branch("older", false, false, 2),
            branch("newer", false, false, 8),
        ]);
        assert_eq!(
            names(&options),
            ["Current branch (main)", "newer", "older", "origin/old"]
        );
        assert_eq!(options[1].group, "Local");
        assert_eq!(options[3].group, "Remote");
    }

    #[test]
    fn equal_dates_fall_back_to_the_name() {
        let options = branch_options(&[branch("b", false, false, 3), branch("a", false, false, 3)]);
        assert_eq!(names(&options), ["Current branch", "a", "b"]);
    }

    #[test]
    fn a_branch_in_use_elsewhere_says_so() {
        let mut busy = branch("feature", false, false, 3);
        busy.checked_out_at = Some("/work/feature".to_owned());
        let options = branch_options(&[busy]);
        assert_eq!(options[1].hint, "Checked out elsewhere");
    }

    #[test]
    fn a_worktree_needs_a_repository() {
        assert_eq!(
            workspace_for(Some(WorkspaceKind::Worktree), false),
            WorkspaceKind::Local
        );
        assert_eq!(
            workspace_for(Some(WorkspaceKind::Worktree), true),
            WorkspaceKind::Worktree
        );
        assert_eq!(workspace_for(None, true), WorkspaceKind::Local);
    }
}
