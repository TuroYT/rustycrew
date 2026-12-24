//! Settings: what each project does differently from the general defaults.

use super::config::ConfigPicker;
use super::controls::locked;
use super::save::{Note, Status};
use crate::app::{App, use_app};
use crate::router::Route;
use crate::ui::{Button, Choice, Kind, Overlay, Question, Select, SelectOption, Switch};
use leptos::prelude::*;
use rustycrew_proto::rpc::{ProjectRemove, ProjectUpdate};
use rustycrew_proto::{Project, ProjectId, RunConfig, WorkspaceKind};

const SAME: &str = "";

/// `"worktree"`, `"local"`, or empty for "like the general setting".
fn workspace_value(kind: Option<WorkspaceKind>) -> &'static str {
    match kind {
        None => SAME,
        Some(WorkspaceKind::Local) => "local",
        Some(WorkspaceKind::Worktree) => "worktree",
    }
}

fn workspace_from(value: &str) -> Option<WorkspaceKind> {
    match value {
        "local" => Some(WorkspaceKind::Local),
        "worktree" => Some(WorkspaceKind::Worktree),
        _ => None,
    }
}

/// Switching own defaults on starts from the general ones, so nothing jumps; switching
/// them off forgets them.
fn with_own_config(project: &mut Project, own: bool, general: &RunConfig) {
    project.default_config = own.then(|| {
        project
            .default_config
            .clone()
            .unwrap_or_else(|| general.clone())
    });
}

/// Applies `change` to the newest copy of the project. Controls stay disabled meanwhile,
/// so two changes never cross.
fn update(app: App, id: &ProjectId, status: RwSignal<Status>, change: impl FnOnce(&mut Project)) {
    let Some(mut project) = untrack(|| app.shell.project(id)) else {
        let _ = status.try_set(Status::Failed(
            "This project was removed on another device.".into(),
        ));
        return;
    };
    change(&mut project);
    status.set(Status::Saving);
    app.net.call_then(ProjectUpdate { project }, move |reply| {
        let _ = status.try_set(match reply {
            Ok(_) => Status::Saved,
            Err(error) => Status::Failed(error.message),
        });
    });
}

fn count(actions: usize) -> String {
    match actions {
        0 => "No actions".to_owned(),
        1 => "1 action".to_owned(),
        n => format!("{n} actions"),
    }
}

#[component]
pub fn Projects() -> impl IntoView {
    let app = use_app();
    let ids = Memo::new(move |_| {
        app.shell
            .projects
            .with(|list| list.iter().map(|p| p.id.clone()).collect::<Vec<_>>())
    });
    view! {
        <Show
            when=move || !ids.with(Vec::is_empty)
            fallback=|| view! {
                <div class="settings-empty">
                    <p>"No project yet. Add a folder from the sidebar, then set its defaults here."</p>
                </div>
            }
        >
            <ul class="project-list">
                <For each=move || ids.get() key=|id| id.clone() let:id>
                    <li><ProjectCard id/></li>
                </For>
            </ul>
        </Show>
    }
}

#[component]
fn ProjectCard(id: ProjectId) -> impl IntoView {
    let app = use_app();
    let locked = locked();
    let status = RwSignal::new(Status::Idle);
    let project = {
        let id = id.clone();
        Memo::new(move |_| app.shell.project(&id))
    };
    let busy = Signal::derive(move || locked.get() || status.get() == Status::Saving);
    let own = Signal::derive(move || {
        project.with(|p| p.as_ref().is_some_and(|p| p.default_config.is_some()))
    });
    let config = Signal::derive(move || {
        project
            .with(|p| p.as_ref().and_then(|p| p.default_config.clone()))
            .unwrap_or_else(|| app.shell.settings.with(|s| s.default_config.clone()))
    });
    let name = move || project.with(|p| p.as_ref().map(|p| p.name.clone()).unwrap_or_default());
    let on_own = {
        let id = id.clone();
        move |on: bool| {
            let general = app
                .shell
                .settings
                .with_untracked(|s| s.default_config.clone());
            update(app, &id, status, |project| {
                with_own_config(project, on, &general)
            });
        }
    };
    let on_config = {
        let id = id.clone();
        move |next: RunConfig| {
            update(app, &id, status, |project| {
                project.default_config = Some(next)
            })
        }
    };
    let on_workspace = {
        let id = id.clone();
        move |value: String| {
            update(app, &id, status, |project| {
                project.default_workspace = workspace_from(&value)
            });
        }
    };
    let remove = {
        let id = id.clone();
        move |_| {
            let id = id.clone();
            app.ui.ask(
                Question::new(
                    format!("Remove {} from RustyCrew?", name()),
                    "The project and its threads disappear from RustyCrew. The folder on disk is never deleted.",
                ),
                vec![Choice::danger("Remove project", move || app.run(ProjectRemove { id: id.clone() }))],
            );
        }
    };
    let edit_actions = {
        let id = id.clone();
        move |_| app.ui.show(Overlay::ProjectActions(id.clone()))
    };
    let new_thread = {
        let id = id.clone();
        move || {
            app.router.href(Route::New {
                project: Some(id.clone()),
            })
        }
    };
    view! {
        <article class="project-card" aria-label=name>
            <header>
                <h4 dir="auto">{name}</h4>
                <Note status/>
            </header>
            <p class="mono project-path">
                {move || project.with(|p| p.as_ref().map(|p| p.path.clone()))}
            </p>
            {move || project.with(|p| p.as_ref().is_some_and(|p| p.missing)).then(|| view! {
                <p class="note-error" role="status">
                    "This folder no longer exists on the server. Restore it, or remove the project."
                </p>
            })}
            <Switch
                label="Own defaults for new threads" checked=own on_change=on_own disabled=busy
                hint="Off means the general defaults apply."
            />
            <Show when=move || own.get()>
                <ConfigPicker value=config on_change=on_config.clone() disabled=busy/>
            </Show>
            <div class="field">
                <span class="setting-label">"Where threads work"</span>
                <Select
                    label="Where threads work" disabled=busy
                    options=vec![
                        SelectOption::new(SAME, "Like the general setting"),
                        SelectOption::new("local", "Project folder"),
                        SelectOption::new("worktree", "Worktree"),
                    ]
                    value=Signal::derive(move || {
                        workspace_value(project.with(|p| p.as_ref().and_then(|p| p.default_workspace)))
                    })
                    on_change=on_workspace
                />
            </div>
            <div class="setting-actions">
                <Button on:click=edit_actions disabled=locked>
                    {move || format!("Edit actions ({})", count(project.with(|p| p.as_ref().map_or(0, |p| p.actions.len()))))}
                </Button>
                <a class="button" href=new_thread>"New thread"</a>
                <Button kind=Kind::DestructiveOutline on:click=remove disabled=locked>"Remove project"</Button>
            </div>
        </article>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::PermissionMode;

    fn config(agent: &str) -> RunConfig {
        RunConfig {
            agent: agent.into(),
            model: None,
            effort: None,
            mode: PermissionMode::Supervised,
            plan: false,
        }
    }

    fn project(own: Option<RunConfig>) -> Project {
        Project {
            id: "p".into(),
            name: "p".into(),
            path: "/p".into(),
            is_git: true,
            default_branch: None,
            missing: false,
            position: 0,
            pinned: false,
            created_at: 0,
            default_config: own,
            default_workspace: None,
            actions: vec![],
        }
    }

    #[test]
    fn own_defaults_start_from_the_general_ones_and_can_be_dropped() {
        let general = config("claude");
        let mut p = project(None);
        with_own_config(&mut p, true, &general);
        assert_eq!(p.default_config, Some(general.clone()));
        p.default_config = Some(config("codex"));
        with_own_config(&mut p, true, &general);
        assert_eq!(
            p.default_config,
            Some(config("codex")),
            "switching on twice keeps the choice"
        );
        with_own_config(&mut p, false, &general);
        assert_eq!(p.default_config, None);
        with_own_config(&mut p, false, &general);
        assert_eq!(p.default_config, None);
    }

    #[test]
    fn workspace_choices_round_trip() {
        for kind in [
            None,
            Some(WorkspaceKind::Local),
            Some(WorkspaceKind::Worktree),
        ] {
            assert_eq!(workspace_from(workspace_value(kind)), kind);
        }
        assert_eq!(workspace_from("nonsense"), None);
    }

    #[test]
    fn actions_are_counted_in_words() {
        assert_eq!(count(0), "No actions");
        assert_eq!(count(1), "1 action");
        assert_eq!(count(12), "12 actions");
    }
}
