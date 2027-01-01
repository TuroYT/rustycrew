//! The start screen: a question, the project it is about and the message field, which glides
//! to the foot of the thread its first message starts. Styles: `styles/composer.css`.

pub mod moving;
mod projects;

use crate::app::{App, use_app};
use crate::composer::blocker::{self, Facts};
use crate::composer::config::initial_config;
use crate::composer::draft::{Choices, Draft, Pending};
use crate::composer::editor::Editor;
use crate::composer::input::AppCommand;
use crate::composer::strip::{Setup, SetupStrip, Shared, branch_of, previous_worktree};
use crate::composer::{After, FromRemote, arrive_focused, remember_place, tune};
use crate::layout::{Crumb, DetailsToggle, StartDetails, WorkspaceHeader};
use crate::router::Route;
use crate::thread::details::SetupDetails;
use crate::ui::{Button, Icon, InlineButton, InlineTone, Kind, Overlay, Size, Toast};
use leptos::prelude::*;
use leptos::task::spawn_local;
use projects::ProjectPicker;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::{ProjectScratch, ThreadCreate, ThreadCreateBeside};
use rustycrew_proto::{Project, ProjectId, RpcError, RunConfig, ShellChange, WorkspaceKind};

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
    if let Some(scratch) = asked.filter(|id| app.shell.is_scratch(id)) {
        return app.shell.project(scratch);
    }
    app.shell
        .projects
        .with(|projects| pick(projects, asked, last.as_ref()).cloned())
}

/// A folder for a thread that has no project.
pub async fn scratch(app: App) -> Result<ProjectId, RpcError> {
    let project = app.net.call(ProjectScratch {}).await?;
    let id = project.id.clone();
    app.shell.apply(ShellChange::Project { project });
    Ok(id)
}

/// Says that [`scratch`] failed.
pub fn no_scratch(app: App, error: RpcError) {
    let title = t!(
        "Unable to start without a project",
        "Impossible de démarrer sans projet"
    );
    app.ui.toasts.show(Toast::error(title).text(error.message));
}

/// Goes to a new thread that has no project, with what was begun in `from`.
pub fn start_without_project(app: App, from: Option<ProjectId>) {
    let here = app.router.route.get_untracked();
    spawn_local(async move {
        match scratch(app).await {
            Ok(to) => {
                // Who went elsewhere meanwhile stays there.
                if app.router.route.get_untracked() != here {
                    return;
                }
                match from {
                    Some(from) => change_project(app, &from, to),
                    None => app.router.go(Route::New { project: Some(to) }),
                }
            }
            Err(error) => no_scratch(app, error),
        }
    });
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
                <Show when=move || id.with(Option::is_some)>
                    <li class="crumb-project"><span class="truncate" dir="auto">{name}</span></li>
                </Show>
                <Crumb>{common::NEW_THREAD.get()}</Crumb>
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
    let locked = Signal::derive(move || !app.shell.full_access());
    view! {
        <div class="hero-empty lane">
            <h2 class="cut-xl">{t!("What should we work on?", "Sur quoi travaillons-nous ?")}</h2>
            <p>{t!("Add a project, or start without one.", "Ajoutez un projet, ou commencez sans.")}</p>
            <div class="hero-choices">
                <Button
                    kind=Kind::Primary size=Size::Sm icon=Icon::Plus disabled=locked
                    on:click=move |_| app.ui.show(Overlay::AddProject)
                >
                    {common::ADD_PROJECT.get()}
                </Button>
                <Button
                    kind=Kind::Outline size=Size::Sm icon=Icon::MessageSquareDashed disabled=locked
                    on:click=move |_| start_without_project(app, None)
                >
                    {t!("Start without a project", "Commencer sans projet")}
                </Button>
                <Button
                    kind=Kind::Outline size=Size::Sm icon=Icon::History disabled=locked
                    on:click=move |_| app.ui.show(Overlay::PastSessions(None))
                >
                    {t!("Import past sessions", "Importer d’anciennes sessions")}
                </Button>
            </div>
        </div>
    }
}

/// Lists the past sessions of a project, or all of them.
#[component]
fn ImportLink(project: Option<ProjectId>, disabled: Signal<bool>) -> impl IntoView {
    let app = use_app();
    view! {
        <InlineButton
            tone=InlineTone::Muted disabled
            on:click=move |_| app.ui.show(Overlay::PastSessions(project.clone()))
            attr:data-tip={t!("Go on with a conversation of Claude Code or Codex", "Reprendre une conversation de Claude Code ou Codex")}
        >
            {t!("import a past session", "importer une ancienne session")}
        </InlineButton>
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
    let shared = Memo::new(move |_| {
        let thread = choices.with(|choices| choices.worktree_of.clone())?;
        Shared::of(&app.shell.thread(&thread)?)
    });
    let previous = Memo::new(move |_| {
        let project = project.with(|project| project.as_ref().map(|p| p.id.clone()))?;
        app.shell.threads.with(|threads| {
            let threads: Vec<_> = threads.values().map(|thread| thread.read()).collect();
            previous_worktree(threads.iter().map(|thread| &**thread), &project)
        })
    });
    let setup = Setup {
        project,
        previous,
        shared,
        on_shared: Callback::new(move |shared: Shared| {
            choices.update(|choices| choices.worktree_of = Some(shared.thread));
        }),
        workspace: workspace.into(),
        on_workspace: Callback::new(move |kind| {
            choices.update(|choices| {
                choices.workspace = Some(kind);
                choices.worktree_of = None;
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
            shared.get_untracked(),
            pending,
            after,
        );
    });
    let asked_in = id.clone();
    let command = Callback::new(move |command: AppCommand| {
        match tune(app, command, config.into(), on_config) {
            Some(AppCommand::Fork) => app.ui.toasts.info(t!(
                "There is nothing to fork yet. Start the thread first.",
                "Rien à bifurquer pour l’instant. Démarrez d’abord le fil."
            )),
            Some(AppCommand::Side(ask)) => {
                // What was asked is not lost, and can start the thread.
                let draft = Draft::of_new_thread(&asked_in);
                draft.restore(&ask.text, ask.attachments, ask.comments);
                app.ui.toasts.info(t!(
                    "There is no thread to ask about yet. Start one first.",
                    "Il n’y a pas encore de fil sur lequel poser une question. Commencez-en un d’abord."
                ));
            }
            Some(AppCommand::New | AppCommand::Clear) => app.ui.toasts.info(t!(
                "This already is a new thread.",
                "C’est déjà un nouveau fil."
            )),
            _ => {}
        }
    });
    arrive_focused(app);
    let agent = Memo::new(move |_| {
        let agent = config.with(|config| config.agent.clone());
        app.shell.agent(&agent)
    });
    let read_only = Signal::derive(move || !app.shell.full_access());
    let is_scratch = Memo::new(move |_| setup.is_scratch());
    let current = id.clone();
    let without = id.clone();
    let on_pick = Callback::new(move |to: ProjectId| change_project(app, &current, to));
    let on_none = {
        let from = id.clone();
        Callback::new(move |()| start_without_project(app, Some(from.clone())))
    };
    let project_id = Signal::stored(Some(id));
    let has_long_name = Memo::new(move |_| {
        project.with(|project| project.as_ref().is_some_and(|p| is_long(&p.name)))
    });
    view! {
        <div class="hero">
            <div class="hero-stack">
                <div class="hero-heading lane">
                    <Show
                        when=move || is_scratch.get()
                        fallback=move || view! {
                            <h2
                                class="hero-headline"
                                class:cut-xl=move || !has_long_name.get() class:cut-lg=has_long_name
                            >
                                {t!("What should we build in ", "Que construisons-nous dans ")}
                                <ProjectPicker project on_pick on_none after={t!("?", "\u{a0}?")}/>
                            </h2>
                        }
                    >
                        <h2 class="hero-headline cut-xl">{t!("What should we work on?", "Sur quoi travaillons-nous ?")}</h2>
                    </Show>
                    <p class="hero-else">
                        <Show
                            when=move || is_scratch.get()
                            fallback=move || {
                                let from = without.clone();
                                let here = without.clone();
                                view! {
                                    <InlineButton
                                        tone=InlineTone::Muted disabled=read_only
                                        on:click=move |_| start_without_project(app, Some(from.clone()))
                                        attr:data-tip-keys=move || app.commands.shortcut("thread.new_without_project")
                                        attr:data-tip={t!("Start in a folder of its own", "Démarrer dans un dossier à part")}
                                    >
                                        {t!("or start without a project", "ou commencer sans projet")}
                                    </InlineButton>
                                    <ImportLink project=Some(here) disabled=read_only/>
                                }
                            }
                        >
                            <ProjectPicker project on_pick on_none/>
                            <span aria-hidden="true">" · "</span>
                            <ImportLink project=None disabled=read_only/>
                        </Show>
                    </p>
                </div>
                <Editor
                    draft project_id thread_id=None config on_config blocker
                    history=Callback::new(|()| Vec::new())
                    on_submit=start on_command=command duplicates=true
                    label={t!("Message that starts the thread", "Message qui démarre le fil")}
                    strip=move || view! { <SetupStrip setup agent config on_config disabled=read_only/> }
                />
            </div>
        </div>
        <StartDetails><SetupDetails setup/></StartDetails>
    }
}

/// Characters of a project name that the question still holds in its largest type.
const LONG_NAME: usize = 16;

fn is_long(name: &str) -> bool {
    name.chars().count() > LONG_NAME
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
    shared: Option<Shared>,
    pending: Pending,
    after: After,
) {
    let Some(id) = project.with_untracked(|project| project.as_ref().map(|p| p.id.clone())) else {
        return;
    };
    let (config, workspace) = setup.clone();
    let is_scratch = app.shell.is_scratch_untracked(&id);
    app.prefs.update(|prefs| {
        prefs.last_config = Some(config.clone().for_another_thread());
        // Neither was chosen here.
        if !is_scratch {
            prefs.last_project = Some(id.clone());
        }
        if !is_scratch && shared.is_none() {
            prefs.last_workspace = Some(workspace);
        }
    });
    let draft = Draft::of_new_thread(&id);
    let choices = draft.choices.get_untracked();
    let beside = shared.map(|shared| ThreadCreateBeside {
        worktree_of: shared.thread,
        config,
        message: Some(pending.message.clone()),
    });
    let alone = call(id, setup, &choices, &pending);
    spawn_local(async move {
        let reply = match beside {
            Some(beside) => app.net.call(beside).await,
            None => app.net.call(alone).await,
        };
        let thread = match reply {
            Ok(thread) => thread,
            Err(error) => {
                draft.fail(&pending, &error);
                return;
            }
        };
        draft.succeed(&pending);
        // The next one starts from what is usual again.
        draft.choices.update(|choices| {
            choices.config = choices.config.take().map(RunConfig::for_another_thread);
            choices.base_branch = None;
            choices.workspace = None;
            choices.worktree_of = None;
        });
        draft.save_now();
        app.shell.put_thread(thread.clone());
        let to = Route::Thread(thread.id);
        if draft.is_shown() && after == After::Usual {
            remember_place();
            app.router.go(to);
        } else {
            app.ui.toasts.with_action(
                tf!("Started \"{}\"", "Fil « {} » démarré", thread.title),
                common::OPEN.get(),
                move || {
                    app.router.go(to.clone());
                },
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_long_from_seventeen_characters() {
        assert!(!is_long(""));
        assert!(!is_long(&"é".repeat(16)));
        assert!(is_long(&"é".repeat(17)));
    }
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
            scratch: false,
            agent_browser: None,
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
            options: Default::default(),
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
