//! Settings: what each project does differently from the general defaults.

use super::config::ConfigPicker;
use super::controls::{Block, Row, Words, locked};
use super::save::Status;
use crate::app::{App, use_app};
use crate::router::Route;
use crate::ui::{
    Button, Choice, Icon, Kind, Overlay, Question, Select, SelectOption, Size, button_classes,
};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{ProjectRemove, ProjectUpdate};
use rustycrew_proto::{AgentBrowser, Project, ProjectId, RunConfig, WorkspaceKind};

const SAME: &str = "";

/// `"worktree"`, `"local"`, or empty for "like the general setting".
fn workspace_value(kind: Option<WorkspaceKind>) -> &'static str {
    match kind {
        None | Some(WorkspaceKind::Unknown) => SAME,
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

/// `"on"`, `"off"`, or empty for "like the general setting".
fn browser_value(own: Option<AgentBrowser>) -> &'static str {
    match own {
        Some(AgentBrowser::On) => "on",
        Some(AgentBrowser::Off) => "off",
        Some(AgentBrowser::General | AgentBrowser::Unknown) | None => SAME,
    }
}

fn browser_from(value: &str) -> AgentBrowser {
    match value {
        "on" => AgentBrowser::On,
        "off" => AgentBrowser::Off,
        _ => AgentBrowser::General,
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
            t!(
                "This project was removed on another device.",
                "Ce projet a été supprimé sur un autre appareil."
            )
            .into(),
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
        0 => t!("No actions", "Aucune action").to_owned(),
        1 => "1 action".to_owned(),
        n => format!("{n} actions"),
    }
}

/// A project name: not empty, one line.
fn check_name(text: &str) -> Result<String, String> {
    let name = text.trim();
    if name.is_empty() {
        return Err(t!("A project needs a name.", "Un projet doit avoir un nom.").to_owned());
    }
    if name.contains(['\n', '\r']) {
        return Err(t!(
            "Write the name on one line.",
            "Écrivez le nom sur une seule ligne."
        )
        .to_owned());
    }
    Ok(name.to_owned())
}

#[component]
pub fn Projects() -> impl IntoView {
    let app = use_app();
    let locked = locked();
    let picked = RwSignal::new(None::<ProjectId>);
    let ids = Memo::new(move |_| {
        app.shell
            .projects
            .with(|list| list.iter().map(|p| p.id.clone()).collect::<Vec<_>>())
    });
    // The one picked, or else the first: this also covers a project removed meanwhile.
    let shown = Memo::new(move |_| {
        let list = ids.get();
        picked
            .get()
            .filter(|id| list.contains(id))
            .or_else(|| list.first().cloned())
    });
    let options = Signal::derive(move || {
        app.shell.projects.with(|list| {
            list.iter()
                .map(|p| SelectOption::new(p.id.to_string(), p.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    let add = move |_| app.ui.show(Overlay::AddProject);
    view! {
        <Block
            description={t!("Choose a project to manage its name, defaults and actions.", "Choisissez un projet pour gérer son nom, ses valeurs par défaut et ses actions.")}
            actions=move || view! {
                <Button size=Size::Sm icon=Icon::Plus on:click=add disabled=locked>{t!("Add project", "Ajouter un projet")}</Button>
            }
        >
            <Show
                when=move || !ids.with(Vec::is_empty)
                fallback=|| view! {
                    <p class="srow-plain">{t!("No project yet. Add a folder, then set its defaults here.", "Aucun projet pour l’instant. Ajoutez un dossier, puis réglez ses valeurs par défaut ici.")}</p>
                }
            >
                <div class="srow-plain">
                    <Select
                        label={t!("Choose a project", "Choisir un projet")} options placeholder={t!("Choose a project", "Choisir un projet")}
                        value=Signal::derive(move || shown.get().map(|id| id.to_string()).unwrap_or_default())
                        on_change=move |id: String| picked.set(Some(ProjectId::from(id.as_str())))
                    />
                </div>
            </Show>
        </Block>
        {move || shown.get().map(|id| view! { <ProjectSettings id/> })}
    }
}

#[component]
fn ProjectSettings(id: ProjectId) -> impl IntoView {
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
        Callback::new(move |on: bool| {
            let general = app
                .shell
                .settings
                .with_untracked(|s| s.default_config.clone());
            update(app, &id, status, |project| {
                with_own_config(project, on, &general)
            });
        })
    };
    let on_config = {
        let id = id.clone();
        Callback::new(move |next: RunConfig| {
            update(app, &id, status, |project| {
                project.default_config = Some(next)
            })
        })
    };
    let on_workspace = {
        let id = id.clone();
        move |value: String| {
            update(app, &id, status, |project| {
                project.default_workspace = workspace_from(&value)
            });
        }
    };
    let on_browser = {
        let id = id.clone();
        move |value: String| {
            update(app, &id, status, |project| {
                project.agent_browser = Some(browser_from(&value))
            });
        }
    };
    let remove = {
        let id = id.clone();
        move |_| {
            let id = id.clone();
            app.ui.ask(
                Question::new(
                    t!(format!("Remove {} from RustyCrew?", name()), format!("Retirer {} de RustyCrew ?", name())),
                    t!("The project and its threads disappear from RustyCrew. The folder on disk is never deleted.", "Le projet et ses fils disparaissent de RustyCrew. Le dossier sur le disque n’est jamais supprimé."),
                ),
                vec![Choice::danger(t!("Remove project", "Retirer le projet"), move || app.run(ProjectRemove { id: id.clone() }))],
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
    let draft = RwSignal::new(untrack(name));
    let editing = RwSignal::new(false);
    Effect::new(move |_| {
        let stored = name();
        if !editing.get_untracked() {
            draft.set(stored);
        }
    });
    let commit_name = {
        let id = id.clone();
        move || {
            let _ = editing.try_set(false);
            match check_name(&draft.get_untracked()) {
                Ok(next) if next == untrack(name) => {
                    let _ = draft.try_set(next);
                }
                Ok(next) => update(app, &id, status, |project| project.name = next),
                Err(message) => status.set(Status::Failed(message)),
            }
        }
    };
    let commit_on_enter = commit_name.clone();
    let name_words = |title: &str, hint: &str| Words::Text {
        title: Signal::stored(title.to_owned()),
        hint: Signal::stored(hint.to_owned()),
    };
    view! {
        <Block title={t!("Project", "Projet")}>
            <Row words=name_words(t!("Name", "Nom"), t!("How the project is called in the sidebar and in menus.", "Le nom du projet dans la barre latérale et les menus.")) status>
                <input
                    type="text" class="input input-sm" aria-label={t!("Project name", "Nom du projet")} autocomplete="off"
                    disabled=locked prop:value=move || draft.get()
                    on:input=move |event| {
                        editing.set(true);
                        draft.set(event_target_value(&event));
                    }
                    on:blur=move |_| commit_name()
                    on:keydown=move |event| match event.key().as_str() {
                        "Enter" => {
                            event.prevent_default();
                            commit_on_enter();
                        }
                        "Escape" if editing.get_untracked() => {
                            event.prevent_default();
                            event.stop_propagation();
                            editing.set(false);
                            draft.set(untrack(name));
                            status.set(Status::Idle);
                        }
                        _ => {}
                    }
                />
            </Row>
            <Row
                words=name_words(t!("Folder", "Dossier"), t!("Where the project is on the server.", "L’emplacement du projet sur le serveur."))
                note=move || project.with(|p| p.as_ref().is_some_and(|p| p.missing)).then_some(t!("This folder no longer exists on the server. Restore it, or remove the project.", "Ce dossier n’existe plus sur le serveur. Restaurez-le, ou retirez le projet."))
            >
                <code class="project-path" dir="ltr">{move || project.with(|p| p.as_ref().map(|p| p.path.clone()))}</code>
            </Row>
        </Block>
        <Block title={t!("Defaults for new threads", "Valeurs des nouveaux fils")}>
            <Row
                words=name_words(t!("Own defaults", "Valeurs propres"), t!("Off means the general defaults apply.", "Désactivé, les valeurs générales s’appliquent."))
                changed=own on_reset=move |()| on_own.run(false)
            >
                <input
                    type="checkbox" role="switch" class="toggle" aria-label={t!("Own defaults for new threads", "Valeurs propres aux nouveaux fils")}
                    prop:checked=own disabled=busy
                    on:change=move |event| on_own.run(event_target_checked(&event))
                />
            </Row>
            <Show when=move || own.get()>
                <Row words=name_words(t!("Agent, model and permissions", "Agent, modèle et autorisations"), t!("Used when you start a thread in this project.", "Utilisés au démarrage d’un fil dans ce projet.")) wide=true>
                    <ConfigPicker value=config on_change=on_config disabled=busy/>
                </Row>
            </Show>
            <Row words=name_words(t!("Where threads work", "Où travaillent les fils"), "")>
                <Select
                    label={t!("Where threads work", "Où travaillent les fils")} disabled=busy size=Size::Sm
                    options=vec![
                        SelectOption::new(SAME, t!("Like the general setting", "Comme le réglage général")),
                        SelectOption::new("local", t!("Project folder", "Dossier du projet")),
                        SelectOption::new("worktree", t!("Worktree", "Worktree")),
                    ]
                    value=Signal::derive(move || {
                        workspace_value(project.with(|p| p.as_ref().and_then(|p| p.default_workspace)))
                    })
                    on_change=on_workspace
                />
            </Row>
        </Block>
        <Block title={t!("Browser", "Navigateur")}>
            <Row words=name_words(t!("Agents may use the browser", "Les agents peuvent utiliser le navigateur"), t!("Agents of this project can open pages in the panel of their thread and act on them.", "Les agents de ce projet peuvent ouvrir des pages dans le panneau de leur fil et agir dessus."))>
                <Select
                    label={t!("Agents may use the browser", "Les agents peuvent utiliser le navigateur")} disabled=busy size=Size::Sm
                    options=vec![
                        SelectOption::new(SAME, t!("Like the general setting", "Comme le réglage général")),
                        SelectOption::new("on", t!("On", "Activé")),
                        SelectOption::new("off", t!("Off", "Désactivé")),
                    ]
                    value=Signal::derive(move || {
                        browser_value(project.with(|p| p.as_ref().and_then(|p| p.agent_browser))).to_owned()
                    })
                    on_change=on_browser
                />
            </Row>
        </Block>
        <Block title={t!("Actions", "Actions")}>
            <Row words=name_words(t!("Project actions", "Actions du projet"), t!("Commands that run in the project folder, with an icon and a shortcut.", "Des commandes lancées dans le dossier du projet, avec une icône et un raccourci."))>
                <Button size=Size::Sm on:click=edit_actions disabled=locked>
                    {move || t!(format!("Edit actions ({})", count(project.with(|p| p.as_ref().map_or(0, |p| p.actions.len())))), format!("Modifier les actions ({})", count(project.with(|p| p.as_ref().map_or(0, |p| p.actions.len())))))}
                </Button>
            </Row>
            <Row words=name_words(t!("New thread", "Nouveau fil"), t!("Start a thread in this project.", "Démarrer un fil dans ce projet."))>
                <a class=button_classes(Kind::Outline, Size::Sm) href=new_thread>{t!("New thread", "Nouveau fil")}</a>
            </Row>
            <Row words=name_words(t!("Remove project", "Retirer le projet"), t!("It disappears from RustyCrew. The folder on disk is never deleted.", "Il disparaît de RustyCrew. Le dossier sur le disque n’est jamais supprimé."))>
                <Button kind=Kind::DestructiveOutline size=Size::Sm on:click=remove disabled=locked>{t!("Remove project", "Retirer le projet")}</Button>
            </Row>
        </Block>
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
            options: Default::default(),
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
            scratch: false,
            agent_browser: None,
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
    fn browser_choices_round_trip() {
        for own in [AgentBrowser::General, AgentBrowser::On, AgentBrowser::Off] {
            assert_eq!(browser_from(browser_value(Some(own))), own);
        }
        assert_eq!(browser_value(None), SAME, "an older server");
        assert_eq!(browser_from("nonsense"), AgentBrowser::General);
    }

    #[test]
    fn names_are_trimmed_and_cannot_be_empty_or_split() {
        assert_eq!(check_name("  site "), Ok("site".to_owned()));
        assert_eq!(check_name("é ü"), Ok("é ü".to_owned()));
        for bad in ["", "   ", "\n", "a\nb", "a\rb"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn actions_are_counted_in_words() {
        assert_eq!(count(0), "No actions");
        assert_eq!(count(1), "1 action");
        assert_eq!(count(12), "12 actions");
    }
}
