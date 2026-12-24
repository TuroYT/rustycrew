//! The start screen: a question, the project it is about and the message field, which glides
//! to the foot of the thread its first message starts. Styles: `styles/composer.css`.

mod projects;

use crate::app::{App, use_app};
use crate::composer::blocker::{self, Facts};
use crate::composer::config::initial_config;
use crate::composer::draft::{Choices, Draft, Pending};
use crate::composer::editor::Editor;
use crate::composer::input::AppCommand;
use crate::composer::strip::{Setup, SetupStrip, branch_of};
use crate::composer::{After, FromRemote, arrive_focused, remember_place, tune};
use crate::layout::{Crumb, DetailsToggle, StartDetails, WorkspaceHeader};
use crate::router::Route;
use crate::sidebar::icon::ProjectIcon;
use crate::thread::details::SetupDetails;
use crate::ui::{Button, Icon, Kind, Overlay, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use projects::ProjectPicker;
use rustycrew_proto::rpc::ThreadCreate;
use rustycrew_proto::{Project, ProjectId, RunConfig, WorkspaceKind};

/// Where to work: what was asked for, unless the project is no repository.
fn workspace_for(wanted: WorkspaceKind, is_git: bool) -> WorkspaceKind {
    if is_git { wanted } else { WorkspaceKind::Local }
}

/// The project of the screen: the one of the address, else the last one used, else the first.
fn pick<'a>(
    projects: &'a [Project],
    asked: Option<&ProjectId>,
    last: Option<&ProjectId>,
) -> Option<&'a Project> {
    let known = |id: Option<&ProjectId>| projects.iter().find(|project| Some(&project.id) == id);
    known(asked)
        .or_else(|| known(last))
        .or_else(|| projects.first())
}

/// The project a new thread is for, given the one the address names.
pub fn project_of(app: App, asked: Option<&ProjectId>) -> Option<Project> {
    let last = app.prefs.with_untracked(|prefs| prefs.last_project.clone());
    app.shell
        .projects
        .with(|projects| pick(projects, asked, last.as_ref()).cloned())
}

/// The call that starts the thread. A branch only means something to a new worktree.
fn call(
    project: ProjectId,
    setup: (RunConfig, WorkspaceKind),
    choices: &Choices,
    pending: &Pending,
) -> ThreadCreate {
    let (config, workspace) = setup;
    let is_worktree = workspace == WorkspaceKind::Worktree;
    ThreadCreate {
        project_id: project,
        config,
        workspace,
        base_branch: choices.base_branch.clone().filter(|_| is_worktree),
        start_from_remote: is_worktree && choices.from_remote.unwrap_or_default(),
        message: Some(pending.message.clone()),
    }
}

#[component]
pub fn NewThread(
    /// Preselected by the address. `None` means the last one used, `Prefs::last_project`.
    project_id: Option<ProjectId>,
) -> impl IntoView {
    let app = use_app();
    let project = Memo::new(move |_| project_of(app, project_id.as_ref()));
    let id = Memo::new(move |_| project.with(|project| project.as_ref().map(|p| p.id.clone())));
    let name = move || project.with(|project| project.as_ref().map(|p| p.name.clone()));
    view! {
        <WorkspaceHeader
            crumbs=move || view! {
                {move || id.get().map(|id| view! {
                    <li class="crumb-project"><ProjectIcon id/><span class="truncate" dir="auto">{name}</span></li>
                })}
                <Crumb>"New thread"</Crumb>
            }
            actions=move || view! {
                <Show when=move || id.with(Option::is_some)><DetailsToggle/></Show>
            }
        />
        {move || match id.get() {
            Some(id) => view! { <Hero id project/> }.into_any(),
            None => view! { <NoProjects/> }.into_any(),
        }}
    }
}

#[component]
fn NoProjects() -> impl IntoView {
    let app = use_app();
    view! {
        <div class="hero-empty">
            <h2>"What should we work on?"</h2>
            <p>"Add a project to start your first thread."</p>
            <Button
                kind=Kind::Primary size=Size::Sm icon=Icon::Plus
                on:click=move |_| app.ui.show(Overlay::AddProject)
            >
                "Add project"
            </Button>
        </div>
    }
}

/// Moves what was begun to another project, and goes there.
fn change_project(app: App, from: &ProjectId, to: ProjectId) {
    if *from == to {
        return;
    }
    Draft::of_new_thread(&to).take_from(&Draft::of_new_thread(from));
    app.router.go(Route::New { project: Some(to) });
}

#[component]
fn Hero(id: ProjectId, project: Memo<Option<Project>>) -> impl IntoView {
    let app = use_app();
    let draft = Draft::of_new_thread(&id);
    let choices = RwSignal::from(draft.choices.clone());
    let config = config_of(app, project, choices);
    let on_config = Callback::new(move |config: RunConfig| {
        choices.update(|choices| choices.config = Some(config));
    });
    let workspace = Memo::new(move |_| {
        let project = project.get();
        let wanted = choices
            .with(|choices| choices.workspace)
            .or_else(|| project.as_ref()?.default_workspace)
            .or_else(|| app.prefs.with_untracked(|prefs| prefs.last_workspace))
            .unwrap_or_else(|| app.shell.settings.with_untracked(|s| s.default_workspace));
        workspace_for(wanted, project.is_some_and(|project| project.is_git))
    });
    let setup = Setup {
        project,
        workspace: workspace.into(),
        on_workspace: Callback::new(move |kind| {
            choices.update(|choices| {
                choices.workspace = Some(kind);
                if kind == WorkspaceKind::Local {
                    choices.base_branch = None;
                }
            });
        }),
        base: Signal::derive(move || choices.with(|choices| choices.base_branch.clone())),
        on_base: Callback::new(move |base| choices.update(|choices| choices.base_branch = base)),
        from_remote: FromRemote {
            on: Signal::derive(move || {
                choices.with(|choices| choices.from_remote.unwrap_or_default())
            }),
            change: Callback::new(move |on| {
                choices.update(|choices| choices.from_remote = Some(on));
            }),
        },
        here: branch_of(project),
    };
    let blocker = Memo::new(move |_| {
        let agent = config.with(|config| config.agent.clone());
        app.shell.agents.with(|agents| {
            project.with(|project| {
                blocker::find(&Facts {
                    full_access: app.shell.full_access(),
                    archived: false,
                    needs_project: true,
                    project: project.as_ref(),
                    agents,
                    agent: &agent,
                })
            })
        })
    });
    let start = Callback::new(move |(pending, after): (Pending, After)| {
        start(
            app,
            project,
            (config.get_untracked(), workspace.get_untracked()),
            pending,
            after,
        );
    });
    let command = Callback::new(move |command: AppCommand| {
        match tune(app, command, config.into(), on_config) {
            Some(AppCommand::Fork) => app
                .ui
                .toasts
                .info("There is nothing to fork yet. Start the thread first."),
            Some(AppCommand::New | AppCommand::Clear) => {
                app.ui.toasts.info("This already is a new thread.")
            }
            _ => {}
        }
    });
    arrive_focused(app);
    let agent = Memo::new(move |_| {
        let agent = config.with(|config| config.agent.clone());
        app.shell.agent(&agent)
    });
    let read_only = Signal::derive(move || !app.shell.full_access());
    let current = id.clone();
    let on_pick = Callback::new(move |to: ProjectId| change_project(app, &current, to));
    let project_id = Signal::stored(Some(id));
    view! {
        <div class="hero">
            <div class="hero-space"></div>
            <div class="hero-stack">
                <h2 class="hero-headline lane">
                    "What should we build"
                    <span class="hero-long">" in "</span><span class="hero-short">"?"</span>
                    <ProjectPicker project on_pick/>
                    <span class="hero-long">"?"</span>
                </h2>
                <Editor
                    draft project_id thread_id=None config on_config blocker
                    history=Callback::new(|()| Vec::new())
                    on_submit=start on_command=command duplicates=true
                    label="Message that starts the thread"
                    strip=move || view! { <SetupStrip setup agent config on_config disabled=read_only/> }
                />
            </div>
        </div>
        <StartDetails><SetupDetails setup/></StartDetails>
    }
}

/// What the first turn uses: the choice of the user, else what the project, the last thread
/// or the server says.
fn config_of(
    app: App,
    project: Memo<Option<Project>>,
    choices: RwSignal<Choices>,
) -> Memo<RunConfig> {
    let last = app.prefs.with_untracked(|prefs| prefs.last_config.clone());
    Memo::new(move |_| {
        if let Some(chosen) = choices.with(|choices| choices.config.clone()) {
            return chosen;
        }
        let settings = app.shell.settings.get();
        app.shell.agents.with(|agents| {
            project.with(|project| {
                let own = project.as_ref().and_then(|p| p.default_config.as_ref());
                initial_config(own, last.as_ref(), &settings, agents)
            })
        })
    })
}

fn start(
    app: App,
    project: Memo<Option<Project>>,
    setup: (RunConfig, WorkspaceKind),
    pending: Pending,
    after: After,
) {
    let Some(id) = project.with_untracked(|project| project.as_ref().map(|p| p.id.clone())) else {
        return;
    };
    let (config, workspace) = setup.clone();
    app.prefs.update(|prefs| {
        prefs.last_project = Some(id.clone());
        prefs.last_config = Some(config);
        prefs.last_workspace = Some(workspace);
    });
    let draft = Draft::of_new_thread(&id);
    let choices = draft.choices.get_untracked();
    let reply = app.net.call(call(id, setup, &choices, &pending));
    spawn_local(async move {
        let thread = match reply.await {
            Ok(thread) => thread,
            Err(error) => {
                draft.fail(&pending, &error);
                return;
            }
        };
        draft.succeed(&pending);
        // The next one starts from what is usual again.
        draft.choices.update(|choices| {
            choices.base_branch = None;
            choices.workspace = None;
        });
        draft.save_now();
        app.shell.put_thread(thread.clone());
        let to = Route::Thread(thread.id);
        if draft.is_shown() && after == After::Usual {
            remember_place();
            app.router.go(to);
        } else {
            app.ui
                .toasts
                .with_action(format!("Started \"{}\"", thread.title), "Open", move || {
                    app.router.go(to.clone());
                });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{MessageInput, PermissionMode, rpc::Delivery};

    fn project(id: &str) -> Project {
        Project {
            id: id.into(),
            name: id.into(),
            path: format!("/{id}"),
            is_git: true,
            default_branch: None,
            missing: false,
            position: 0,
            pinned: false,
            created_at: 0,
            default_config: None,
            default_workspace: None,
            actions: Vec::new(),
        }
    }

    #[test]
    fn a_worktree_needs_a_repository() {
        use WorkspaceKind::{Local, Worktree};
        assert_eq!(workspace_for(Worktree, false), Local);
        assert_eq!(workspace_for(Worktree, true), Worktree);
        assert_eq!(workspace_for(Local, true), Local);
    }

    #[test]
    fn the_project_is_the_one_asked_for_then_the_last_then_the_first() {
        let list = [project("a"), project("b"), project("c")];
        let (b, c, gone) = ("b".into(), "c".into(), "gone".into());
        let name = |asked, last| pick(&list, asked, last).map(|p| p.name.clone());
        assert_eq!(name(Some(&b), Some(&c)).as_deref(), Some("b"));
        assert_eq!(name(Some(&gone), Some(&c)).as_deref(), Some("c"));
        assert_eq!(name(None, Some(&gone)).as_deref(), Some("a"));
        assert_eq!(pick(&[], Some(&b), None), None);
    }

    #[test]
    fn a_branch_only_goes_along_with_a_worktree() {
        let config = RunConfig {
            agent: "claude".into(),
            model: None,
            effort: None,
            mode: PermissionMode::default(),
            plan: false,
        };
        let pending = Pending {
            key: "k".into(),
            message: MessageInput::default(),
            delivery: Delivery::Queue,
        };
        let choices = Choices {
            base_branch: Some("dev".into()),
            from_remote: Some(true),
            ..Choices::default()
        };
        let local = call(
            "p".into(),
            (config.clone(), WorkspaceKind::Local),
            &choices,
            &pending,
        );
        assert_eq!((local.base_branch, local.start_from_remote), (None, false));
        let tree = call(
            "p".into(),
            (config, WorkspaceKind::Worktree),
            &choices,
            &pending,
        );
        assert_eq!(tree.base_branch.as_deref(), Some("dev"));
        assert!(tree.start_from_remote);
    }
}
