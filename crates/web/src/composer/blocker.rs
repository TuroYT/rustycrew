//! Why a message cannot be sent now, in words that say what to do next.

use super::banner::{Banner, Tone};
use crate::app::use_app;
use crate::net::Connection;
use crate::router::{Route, Section};
use crate::ui::{Button, Icon, Kind, Overlay, Size, copy};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{AgentsRefresh, ThreadPatch};
use rustycrew_proto::{AgentId, AgentInfo, AgentStatus, Project, ProjectId, ThreadId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocker {
    /// A device paired for reading only.
    ReadOnly,
    Archived,
    /// The start screen, with no project to start in.
    NoProject,
    ProjectMissing {
        id: ProjectId,
        name: String,
        path: String,
    },
    /// The server found no agent at all.
    NoAgents,
    /// The thread uses an agent that is not configured any more.
    AgentUnknown {
        id: AgentId,
    },
    AgentChecking {
        name: String,
    },
    AgentMissing {
        name: String,
        hint: String,
    },
    AgentSignedOut {
        name: String,
        hint: String,
    },
    AgentFailing {
        name: String,
        message: String,
    },
    AgentDisabled {
        name: String,
    },
}

/// What decides whether the composer can send.
pub struct Facts<'a> {
    pub full_access: bool,
    pub archived: bool,
    /// The start screen needs a project; a thread always has one.
    pub needs_project: bool,
    pub project: Option<&'a Project>,
    pub agents: &'a [AgentInfo],
    pub agent: &'a AgentId,
}

/// The first thing in the way, most basic first.
pub fn find(facts: &Facts) -> Option<Blocker> {
    if !facts.full_access {
        return Some(Blocker::ReadOnly);
    }
    match facts.project {
        None if facts.needs_project => return Some(Blocker::NoProject),
        Some(project) if project.missing => {
            return Some(Blocker::ProjectMissing {
                id: project.id.clone(),
                name: project.name.clone(),
                path: project.path.clone(),
            });
        }
        _ => {}
    }
    if facts.archived {
        return Some(Blocker::Archived);
    }
    agent_problem(facts.agents, facts.agent)
}

fn agent_problem(agents: &[AgentInfo], wanted: &AgentId) -> Option<Blocker> {
    if agents.is_empty() {
        return Some(Blocker::NoAgents);
    }
    let Some(agent) = agents.iter().find(|agent| agent.id == *wanted) else {
        return Some(Blocker::AgentUnknown { id: wanted.clone() });
    };
    let name = agent.name.clone();
    match &agent.status {
        // The server knows whether it can run.
        AgentStatus::Ready | AgentStatus::Unknown => None,
        AgentStatus::Checking => Some(Blocker::AgentChecking { name }),
        AgentStatus::Missing { hint } => Some(Blocker::AgentMissing {
            name,
            hint: hint.clone(),
        }),
        AgentStatus::SignedOut { hint } => Some(Blocker::AgentSignedOut {
            name,
            hint: hint.clone(),
        }),
        AgentStatus::Error { message } => Some(Blocker::AgentFailing {
            name,
            message: message.clone(),
        }),
        AgentStatus::Disabled => Some(Blocker::AgentDisabled { name }),
    }
}

/// An agent that is ready and could take the place of `wanted`.
pub fn alternative<'a>(agents: &'a [AgentInfo], wanted: &AgentId) -> Option<&'a AgentInfo> {
    agents
        .iter()
        .find(|agent| agent.id != *wanted && agent.status == AgentStatus::Ready)
}

impl Blocker {
    /// What is wrong, in a few words.
    pub fn title(&self) -> String {
        match self {
            Self::ReadOnly => t!(
                "This device is read-only",
                "Cet appareil est en lecture seule"
            )
            .into(),
            Self::Archived => t!("This thread is archived", "Ce fil est archivé").into(),
            Self::NoProject => t!("No project yet", "Aucun projet pour l’instant").into(),
            Self::ProjectMissing { name, .. } => t!(
                format!("The folder of {name} is gone"),
                format!("Le dossier de {name} a disparu")
            ),
            Self::NoAgents => t!("No agent was found", "Aucun agent trouvé").into(),
            Self::AgentUnknown { id } => t!(
                format!("{id} is not set up any more"),
                format!("{id} n’est plus configuré")
            ),
            Self::AgentChecking { name } => t!(
                format!("Checking whether {name} is ready"),
                format!("Vérification de {name}")
            ),
            Self::AgentMissing { name, .. } => t!(
                format!("{name} is not set up"),
                format!("{name} n’est pas configuré")
            ),
            Self::AgentSignedOut { name, .. } => t!(
                format!("{name} is signed out"),
                format!("{name} n’est pas connecté")
            ),
            Self::AgentFailing { name, .. } => t!(
                format!("{name} does not start"),
                format!("{name} ne démarre pas")
            ),
            Self::AgentDisabled { name } => t!(
                format!("{name} is turned off"),
                format!("{name} est désactivé")
            ),
        }
    }

    /// More about it, or what to do.
    pub fn about(&self) -> Option<String> {
        Some(match self {
            Self::ReadOnly => t!(
                format!(
                    "It can follow threads, not write in them. {}",
                    crate::remote::more_access()
                ),
                format!(
                    "Il peut suivre les fils, pas y écrire. {}",
                    crate::remote::more_access()
                )
            ),
            Self::Archived => {
                t!("Restore it to write in it.", "Restaurez-le pour y écrire.").into()
            }
            Self::NoProject => t!(
                "Add the folder where the agent will work.",
                "Ajoutez le dossier où l’agent travaillera."
            )
            .into(),
            Self::ProjectMissing { path, .. } => {
                t!(
                    format!("Put {path} back, or remove the project."),
                    format!("Remettez {path} en place, ou retirez le projet.")
                )
            }
            Self::NoAgents => t!(
                "Install a coding agent such as Claude Code or Codex, then check again.",
                "Installez un agent de code comme Claude Code ou Codex, puis revérifiez."
            )
            .into(),
            Self::AgentUnknown { .. } => t!(
                "Pick another model to go on.",
                "Choisissez un autre modèle pour continuer."
            )
            .into(),
            Self::AgentChecking { .. } => return None,
            Self::AgentMissing { hint, .. } if !hint.trim().is_empty() => plain(hint),
            Self::AgentMissing { .. } => t!(
                "Install it, then check again.",
                "Installez-le, puis revérifiez."
            )
            .into(),
            Self::AgentSignedOut { hint, .. } if !hint.trim().is_empty() => plain(hint),
            Self::AgentSignedOut { .. } => t!(
                "Sign in from a terminal, then check again.",
                "Connectez-vous depuis un terminal, puis revérifiez."
            )
            .into(),
            Self::AgentFailing { message, .. } => message.clone(),
            Self::AgentDisabled { .. } => t!(
                "Turn it on in the settings.",
                "Activez-le dans les réglages."
            )
            .into(),
        })
    }

    /// The command that solves it, when the server names one.
    fn command(&self) -> Option<String> {
        match self {
            Self::AgentMissing { hint, .. } | Self::AgentSignedOut { hint, .. } => command_of(hint),
            _ => None,
        }
    }

    /// Whether a new look at the agents can change the answer.
    fn can_check_again(&self) -> bool {
        matches!(
            self,
            Self::NoAgents
                | Self::AgentChecking { .. }
                | Self::AgentMissing { .. }
                | Self::AgentSignedOut { .. }
                | Self::AgentFailing { .. }
        )
    }

    /// Whether the agent pickers are the way out.
    pub fn is_about_agent(&self) -> bool {
        matches!(
            self,
            Self::NoAgents
                | Self::AgentUnknown { .. }
                | Self::AgentChecking { .. }
                | Self::AgentMissing { .. }
                | Self::AgentSignedOut { .. }
                | Self::AgentFailing { .. }
                | Self::AgentDisabled { .. }
        )
    }
}

/// Where a connection stands for a person who wants to send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Up,
    /// Not there, and trying.
    Trying,
    Down,
}

pub fn link(connection: &Connection) -> Link {
    match connection {
        Connection::Live => Link::Up,
        Connection::Connecting | Connection::Retrying => Link::Trying,
        Connection::Waiting { .. }
        | Connection::Offline
        | Connection::Unpaired
        | Connection::Barred
        | Connection::Incompatible(_) => Link::Down,
    }
}

impl Link {
    pub fn explain(self, connection: &Connection) -> Option<&'static str> {
        match (self, connection) {
            (Self::Up, _) => None,
            (_, Connection::Offline) => Some(t!(
                "This device is offline. Your message stays here until it is back.",
                "Cet appareil est hors ligne. Votre message reste ici jusqu’au retour de la connexion."
            )),
            (Self::Trying, _) => Some(t!(
                "Connecting to the server. Your message stays here until it is back.",
                "Connexion au serveur. Votre message reste ici en attendant."
            )),
            (Self::Down, _) => Some(t!(
                "The connection to the server was lost. Your message stays here, and sending works again once it is back.",
                "La connexion au serveur est perdue. Votre message reste ici, et l’envoi refonctionnera à son retour."
            )),
        }
    }
}

/// A hint without the marks around its commands.
fn plain(hint: &str) -> String {
    hint.replace('`', "")
}

/// The command to copy: the first run of a hint between backticks.
pub fn command_of(hint: &str) -> Option<String> {
    let mut parts = hint.split('`').skip(1).step_by(2);
    let whole = hint.matches('`').count() / 2;
    parts
        .by_ref()
        .take(whole)
        .find(|command| !command.trim().is_empty())
        .map(str::to_owned)
}

/// The notice over the field. `on_use` switches the agent when another one is ready.
#[component]
pub fn Notice(
    blocker: Blocker,
    /// The agent the message is for.
    current: AgentId,
    /// The thread, to restore it when it is archived.
    thread_id: Option<ThreadId>,
    on_use: Callback<AgentId>,
) -> impl IntoView {
    let app = use_app();
    let checking = RwSignal::new(false);
    let check = move |_| {
        checking.set(true);
        let reply = app.net.call(AgentsRefresh {});
        spawn_local(async move {
            if let Err(error) = reply.await {
                app.ui.toasts.error(error.message);
            }
            let _ = checking.try_set(false);
        });
    };
    let agents = app.shell.agents;
    let other = Memo::new(move |_| {
        agents.with(|agents| {
            alternative(agents, &current).map(|agent| (agent.id.clone(), agent.name.clone()))
        })
    });
    let icon = match &blocker {
        Blocker::AgentChecking { .. } => None,
        Blocker::ReadOnly => Some(Icon::Lock),
        Blocker::Archived => Some(Icon::Archive),
        Blocker::NoProject => Some(Icon::FolderPlus),
        _ => Some(Icon::TriangleAlert),
    };
    let tone = match icon {
        Some(Icon::TriangleAlert) => Tone::Warning,
        _ => Tone::Info,
    };
    let title = blocker.title();
    let about = blocker.about();
    let command = blocker.command();
    let can_check = blocker.can_check_again();
    let is_agent = blocker.is_about_agent();
    let actions = move || {
        let first = match blocker.clone() {
            Blocker::NoProject => view! {
                <Button size=Size::Xs on:click=move |_| app.ui.show(Overlay::AddProject)>{t!("Add project", "Ajouter un projet")}</Button>
            }
            .into_any(),
            Blocker::Archived => {
                let thread_id = thread_id.clone();
                let restore = move |_| {
                    if let Some(id) = &thread_id {
                        let patch = ThreadPatch {
                            archived: Some(false),
                            ..ThreadPatch::default()
                        };
                        app.patch(id, patch);
                    }
                };
                view! { <Button size=Size::Xs on:click=restore>{t!("Restore", "Restaurer")}</Button> }.into_any()
            }
            Blocker::ProjectMissing { id, .. } => view! {
                <Button size=Size::Xs on:click=move |_| app.ui.show(Overlay::ProjectActions(id.clone()))>
                    {t!("Project options", "Options du projet")}
                </Button>
            }
            .into_any(),
            _ => ().into_any(),
        };
        let command = command.clone();
        view! {
            {first}
            {command.map(|command| view! {
                <Button size=Size::Xs kind=Kind::Ghost on:click=move |_| copy(app, command.clone(), t!("Command", "Commande"))>
                    {t!("Copy command", "Copier la commande")}
                </Button>
            })}
            {can_check.then(|| view! {
                <Button size=Size::Xs kind=Kind::Ghost busy=checking on:click=check>{t!("Check again", "Revérifier")}</Button>
            })}
            {move || other.get().filter(|_| is_agent).map(|(id, name)| view! {
                <Button size=Size::Xs on:click=move |_| on_use.run(id.clone())>{t!(format!("Use {name}"), format!("Utiliser {name}"))}</Button>
            })}
            {is_agent.then(|| view! {
                <Button size=Size::Xs on:click=move |_| app.router.go(Route::Settings(Section::Providers))>
                    {t!("Set up", "Configurer")}
                </Button>
            })}
        }
    };
    view! { <Banner tone icon title about actions/> }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Capabilities, Driver};

    fn agent(id: &str, status: AgentStatus) -> AgentInfo {
        AgentInfo {
            id: id.into(),
            name: id.to_uppercase(),
            driver: Driver::Acp,
            status,
            version: None,
            models: Vec::new(),
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities::default(),
        }
    }

    fn project(missing: bool) -> Project {
        Project {
            id: "p".into(),
            name: "ledger".into(),
            path: "/home/u/ledger".into(),
            is_git: true,
            default_branch: None,
            missing,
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

    fn blocker(
        agents: &[AgentInfo],
        wanted: &str,
        tweak: impl FnOnce(&mut Facts),
    ) -> Option<Blocker> {
        let project = project(false);
        let wanted = AgentId::from(wanted);
        let mut facts = Facts {
            full_access: true,
            archived: false,
            needs_project: false,
            project: Some(&project),
            agents,
            agent: &wanted,
        };
        tweak(&mut facts);
        find(&facts)
    }

    #[test]
    fn a_ready_agent_in_a_normal_thread_blocks_nothing() {
        assert_eq!(
            blocker(&[agent("a", AgentStatus::Ready)], "a", |_| {}),
            None
        );
    }

    #[test]
    fn the_most_basic_problem_comes_first() {
        let signed_out = agent("a", AgentStatus::SignedOut { hint: "x".into() });
        let agents = [signed_out];
        let read_only = blocker(&agents, "a", |f| {
            f.full_access = false;
            f.archived = true;
        });
        assert_eq!(read_only, Some(Blocker::ReadOnly));
        let archived = blocker(&agents, "a", |f| f.archived = true);
        assert_eq!(archived, Some(Blocker::Archived));
        let gone = project(true);
        let wanted = AgentId::from("a");
        let missing = find(&Facts {
            full_access: true,
            archived: true,
            needs_project: false,
            project: Some(&gone),
            agents: &agents,
            agent: &wanted,
        });
        assert!(matches!(missing, Some(Blocker::ProjectMissing { .. })));
        assert!(matches!(
            blocker(&agents, "a", |_| {}),
            Some(Blocker::AgentSignedOut { .. })
        ));
    }

    #[test]
    fn the_start_screen_needs_a_project() {
        let agents = [agent("a", AgentStatus::Ready)];
        let none = blocker(&agents, "a", |f| {
            f.needs_project = true;
            f.project = None;
        });
        assert_eq!(none, Some(Blocker::NoProject));
        // A thread without one is not this composer's business.
        assert_eq!(blocker(&agents, "a", |f| f.project = None), None);
    }

    #[test]
    fn every_agent_state_has_its_words() {
        let statuses = [
            AgentStatus::Checking,
            AgentStatus::Missing {
                hint: "Install it.".into(),
            },
            AgentStatus::SignedOut {
                hint: "Run `a login`.".into(),
            },
            AgentStatus::Error {
                message: "bad flag".into(),
            },
            AgentStatus::Disabled,
        ];
        let said: Vec<(String, Option<String>)> = statuses
            .into_iter()
            .map(|status| {
                let blocker = blocker(&[agent("a", status)], "a", |_| {});
                let blocker = blocker.expect("not ready, so blocked");
                (blocker.title(), blocker.about())
            })
            .collect();
        let said: Vec<(&str, Option<&str>)> = said
            .iter()
            .map(|(title, about)| (title.as_str(), about.as_deref()))
            .collect();
        assert_eq!(
            said,
            [
                ("Checking whether A is ready", None),
                ("A is not set up", Some("Install it.")),
                ("A is signed out", Some("Run a login.")),
                ("A does not start", Some("bad flag")),
                ("A is turned off", Some("Turn it on in the settings.")),
            ]
        );
    }

    #[test]
    fn unknown_and_absent_agents_are_told_apart() {
        assert_eq!(blocker(&[], "a", |_| {}), Some(Blocker::NoAgents));
        let other = [agent("b", AgentStatus::Ready)];
        assert_eq!(
            blocker(&other, "a", |_| {}),
            Some(Blocker::AgentUnknown { id: "a".into() })
        );
    }

    #[test]
    fn another_ready_agent_is_offered() {
        let agents = [
            agent("a", AgentStatus::Disabled),
            agent("b", AgentStatus::Checking),
            agent("c", AgentStatus::Ready),
        ];
        assert_eq!(alternative(&agents, &"a".into()).unwrap().id.as_str(), "c");
        assert!(alternative(&agents, &"c".into()).is_none());
        assert!(alternative(&[], &"a".into()).is_none());
    }

    #[test]
    fn the_command_is_the_first_one_quoted() {
        assert_eq!(command_of("Run `codex login`."), Some("codex login".into()));
        assert_eq!(command_of("`a` and `b`"), Some("a".into()));
        assert_eq!(command_of("a``b `c`"), Some("c".into()));
        assert_eq!(command_of("Run codex login in a terminal."), None);
        // A quote that never closes holds no command.
        assert_eq!(command_of("run `oops"), None);
        assert_eq!(command_of("` `"), None);
        assert_eq!(command_of(""), None);
    }

    #[test]
    fn a_blank_hint_is_no_hint() {
        let blocker = Blocker::AgentMissing {
            name: "A".into(),
            hint: "  ".into(),
        };
        assert_eq!(
            blocker.about().as_deref(),
            Some("Install it, then check again.")
        );
        assert_eq!(blocker.command(), None);
    }

    #[test]
    fn only_a_live_connection_lets_messages_go() {
        assert_eq!(link(&Connection::Live), Link::Up);
        assert_eq!(link(&Connection::Retrying), Link::Trying);
        assert_eq!(link(&Connection::Waiting { retry_at: 0 }), Link::Down);
        assert_eq!(link(&Connection::Offline), Link::Down);
        assert!(Link::Up.explain(&Connection::Live).is_none());
        let offline = Link::Down.explain(&Connection::Offline).unwrap();
        assert!(offline.contains("offline") && offline.contains("stays here"));
        let lost = Link::Down
            .explain(&Connection::Waiting { retry_at: 0 })
            .unwrap();
        assert!(lost.contains("lost"));
    }
}
