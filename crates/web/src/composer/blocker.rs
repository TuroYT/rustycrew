//! Why a message cannot be sent now, in words that say what to do next.

use crate::app::use_app;
use crate::net::Connection;
use crate::router::{Route, Section};
use crate::ui::{Button, Glyph, Icon, Kind, Overlay, copy};
use leptos::prelude::*;
use leptos::task::spawn_local;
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
        AgentStatus::Ready => None,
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
    /// The sentence that says what is wrong.
    pub fn headline(&self) -> String {
        match self {
            Self::ReadOnly => "This device is read-only. It can follow conversations but not write in them. Pair it again with full access to send messages.".into(),
            Self::Archived => "This thread is archived. Restore it to write in it.".into(),
            Self::NoProject => "Add a project first. A project is a folder on the machine that runs RustyCrew, where the agent works.".into(),
            Self::ProjectMissing { name, path, .. } => {
                format!("The folder of {name} is gone: {path}. Put it back, or remove the project.")
            }
            Self::NoAgents => "No agent was found. RustyCrew drives coding agents such as Claude Code or Codex. Install one, then check again.".into(),
            Self::AgentUnknown { id } => {
                format!("The agent {id} is not set up any more. Pick another one below.")
            }
            Self::AgentChecking { name } => format!("Checking whether {name} is ready."),
            Self::AgentMissing { name, .. } => format!("{name} is not installed."),
            Self::AgentSignedOut { name, .. } => {
                format!("{name} is signed out. Sign in from a terminal, then check again.")
            }
            Self::AgentFailing { name, message } => format!("{name} does not start: {message}"),
            Self::AgentDisabled { name } => format!("{name} is turned off in the settings."),
        }
    }

    /// What the server said about it, shown as it came.
    pub fn hint(&self) -> Option<&str> {
        match self {
            Self::AgentMissing { hint, .. } | Self::AgentSignedOut { hint, .. } => {
                Some(hint.as_str()).filter(|hint| !hint.trim().is_empty())
            }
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
        | Connection::Incompatible { .. } => Link::Down,
    }
}

impl Link {
    pub fn explain(self, connection: &Connection) -> Option<&'static str> {
        match (self, connection) {
            (Self::Up, _) => None,
            (_, Connection::Offline) => {
                Some("This device is offline. Your message stays here until it is back.")
            }
            (Self::Trying, _) => {
                Some("Connecting to the server. Your message stays here until it is back.")
            }
            (Self::Down, _) => Some(
                "The connection to the server was lost. Your message stays here, and sending works again once it is back.",
            ),
        }
    }
}

/// A hint cut into plain text and `code` runs, so that a command shows as one.
pub fn pieces(hint: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut parts = hint.split('`').peekable();
    let mut code = false;
    while let Some(part) = parts.next() {
        // An opening quote that never closes is plain text.
        let unclosed = code && parts.peek().is_none();
        if unclosed {
            out.push((format!("`{part}"), false));
        } else if !part.is_empty() {
            out.push((part.to_owned(), code));
        }
        code = !code;
    }
    out
}

/// The command to copy: the first `code` run of the hint.
pub fn command_of(hint: &str) -> Option<String> {
    pieces(hint)
        .into_iter()
        .find(|(text, code)| *code && !text.trim().is_empty())
        .map(|(text, _)| text)
}

/// The notice above the field. `on_use` switches the agent when another one is ready.
#[component]
pub fn Notice(
    blocker: Blocker,
    /// Agents that could do the work now.
    #[prop(into)]
    agents: Signal<Vec<AgentInfo>>,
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
    let hint = blocker.hint().map(pieces);
    let command = blocker.hint().and_then(command_of);
    let other = Memo::new(move |_| {
        agents.with(|agents| {
            alternative(agents, &current).map(|agent| (agent.id.clone(), agent.name.clone()))
        })
    });
    let headline = blocker.headline();
    let can_check = blocker.can_check_again();
    let is_agent = blocker.is_about_agent();
    let actions = match &blocker {
        Blocker::NoProject => view! {
            <Button kind=Kind::Primary on:click=move |_| app.ui.show(Overlay::AddProject)>"Add a project"</Button>
        }
        .into_any(),
        Blocker::Archived => {
            let restore = move |_| {
                if let Some(id) = &thread_id {
                    let patch = ThreadPatch {
                        archived: Some(false),
                        ..ThreadPatch::default()
                    };
                    app.patch(id, patch);
                }
            };
            view! { <Button on:click=restore>"Restore the thread"</Button> }.into_any()
        }
        Blocker::ProjectMissing { id, .. } => {
            let id = id.clone();
            view! {
                <Button on:click=move |_| app.ui.show(Overlay::ProjectActions(id.clone()))>"Project options"</Button>
            }
            .into_any()
        }
        _ => ().into_any(),
    };
    view! {
        <div class="composer-notice" role="status">
            <Glyph icon=Icon::Info/>
            <div class="composer-notice-text">
                <p>{headline}</p>
                {hint.map(|pieces| view! {
                    <p class="composer-notice-hint">
                        {pieces.into_iter().map(|(text, code)| if code {
                            view! { <code class="command">{text}</code> }.into_any()
                        } else {
                            text.into_any()
                        }).collect_view()}
                    </p>
                })}
            </div>
            <div class="composer-notice-actions">
                {actions}
                {command.map(|command| view! {
                    <Button icon=Icon::Copy on:click=move |_| copy(app, command.clone(), "Command")>"Copy command"</Button>
                })}
                {move || other.get().filter(|_| is_agent).map(|(id, name)| view! {
                    <Button kind=Kind::Primary on:click=move |_| on_use.run(id.clone())>{format!("Use {name}")}</Button>
                })}
                {can_check.then(|| view! {
                    <Button busy=checking on:click=check>"Check again"</Button>
                })}
                {is_agent.then(|| view! {
                    <Button kind=Kind::Ghost on:click=move |_| app.router.go(Route::Settings(Section::Providers))>
                        "Agent settings"
                    </Button>
                })}
            </div>
        </div>
    }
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
        let said: Vec<String> = statuses
            .into_iter()
            .map(|status| {
                blocker(&[agent("a", status)], "a", |_| {})
                    .expect("not ready, so blocked")
                    .headline()
            })
            .collect();
        assert_eq!(
            said,
            [
                "Checking whether A is ready.",
                "A is not installed.",
                "A is signed out. Sign in from a terminal, then check again.",
                "A does not start: bad flag",
                "A is turned off in the settings."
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
    fn hints_are_cut_around_commands() {
        let runs = |hint| pieces(hint);
        assert_eq!(
            runs("Run `claude auth login` first."),
            [
                ("Run ".to_owned(), false),
                ("claude auth login".to_owned(), true),
                (" first.".to_owned(), false)
            ]
        );
        assert_eq!(runs("plain"), [("plain".to_owned(), false)]);
        assert!(runs("").is_empty());
        // An empty pair and a lone backtick do not break it.
        assert_eq!(
            runs("a``b"),
            [("a".to_owned(), false), ("b".to_owned(), false)]
        );
        assert_eq!(
            runs("run `oops"),
            [("run ".to_owned(), false), ("`oops".to_owned(), false)]
        );
        assert_eq!(
            runs("`a` and `b`"),
            [
                ("a".to_owned(), true),
                (" and ".to_owned(), false),
                ("b".to_owned(), true)
            ]
        );
    }

    #[test]
    fn the_command_is_the_first_code_run() {
        assert_eq!(command_of("Run `codex login`."), Some("codex login".into()));
        assert_eq!(command_of("Run codex login in a terminal."), None);
        assert_eq!(command_of("` `"), None);
        assert_eq!(command_of(""), None);
    }

    #[test]
    fn a_blank_hint_is_no_hint() {
        let blocker = Blocker::AgentMissing {
            name: "A".into(),
            hint: "  ".into(),
        };
        assert_eq!(blocker.hint(), None);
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
