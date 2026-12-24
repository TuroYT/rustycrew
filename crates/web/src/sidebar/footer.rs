//! The bottom of the sidebar: server, agents, and links to the other screens.

use crate::app::use_app;
use crate::net::Connection;
use crate::router::{Route, Section};
use leptos::prelude::*;
use rustycrew_proto::{Access, AgentInfo, AgentStatus};

/// The agents in one line. The flag says whether something needs fixing: one that is
/// ready is enough to work, so the troubles of the others stay in the settings.
fn summary(agents: &[AgentInfo]) -> (String, bool) {
    let count = |wanted: AgentStatus| agents.iter().filter(|a| a.status == wanted).count();
    match count(AgentStatus::Ready) {
        0 if count(AgentStatus::Checking) > 0 => return ("Looking for agents".into(), false),
        0 => {}
        1 => return ("1 agent ready".into(), false),
        n => return (format!("{n} agents ready"), false),
    }
    let trouble = agents.iter().find_map(|agent| match &agent.status {
        AgentStatus::SignedOut { .. } => Some(format!("{} is signed out", agent.name)),
        AgentStatus::Error { .. } => Some(format!("{} does not start", agent.name)),
        _ => None,
    });
    (
        trouble.unwrap_or_else(|| "No agent is installed".into()),
        true,
    )
}

#[component]
pub fn Footer() -> impl IntoView {
    let app = use_app();
    let agents = Memo::new(move |_| app.shell.agents.with(|agents| summary(agents)));
    let server = move || {
        if app.net.status.with(|status| *status != Connection::Live) {
            return "Not connected".to_owned();
        }
        app.shell.server.with(|server| {
            server
                .as_ref()
                .map_or_else(String::new, |server| match server.access {
                    Access::Full => server.name.clone(),
                    Access::ReadOnly => format!("{}, read-only", server.name),
                })
        })
    };
    let link = move |route: Route, text: &'static str, command: &'static str| {
        let target = StoredValue::new(route);
        let here = move || {
            app.router
                .route
                .with(|now| match (now, &target.get_value()) {
                    (Route::Settings(_), Route::Settings(_)) => true,
                    (now, target) => now == target,
                })
        };
        view! {
            <a
                href=move || app.router.href(target.get_value())
                aria-current=move || here().then_some("page")
                data-tip=move || app.commands.shortcut(command).map(|_| text)
                data-tip-keys=move || app.commands.shortcut(command)
                on:click=move |_| app.ui.nav_open.set(false)
            >{text}</a>
        }
    };
    view! {
        <footer class="sidebar-foot">
            <p class="sidebar-status">
                <span class="sidebar-server" class:offline=move || app.net.status.get() != Connection::Live>
                    {server}
                </span>
                <a
                    href=move || app.router.href(Route::Settings(Section::Providers))
                    class:problem=move || agents.with(|(_, problem)| *problem)
                    on:click=move |_| app.ui.nav_open.set(false)
                >
                    {move || agents.with(|(text, _)| text.clone())}
                </a>
            </p>
            <div class="sidebar-links">
                {link(Route::Usage, "Usage", "usage.open")}
                {link(Route::Settings(Section::ScheduledTasks), "Schedules", "schedules.open")}
                {link(Route::Settings(Section::General), "Settings", "settings.open")}
            </div>
        </footer>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Capabilities, Driver};

    fn agent(name: &str, status: AgentStatus) -> AgentInfo {
        AgentInfo {
            id: name.into(),
            name: name.into(),
            driver: Driver::Acp,
            status,
            version: None,
            models: Vec::new(),
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities::default(),
        }
    }

    #[test]
    fn problems_matter_only_while_no_agent_is_ready() {
        let hint = String::new;
        let ready = || agent("Claude Code", AgentStatus::Ready);
        let missing = || agent("Codex", AgentStatus::Missing { hint: hint() });
        let out = || agent("Codex", AgentStatus::SignedOut { hint: hint() });
        for (agents, expected) in [
            (vec![], ("No agent is installed", true)),
            (vec![missing()], ("No agent is installed", true)),
            (
                vec![agent("a", AgentStatus::Checking)],
                ("Looking for agents", false),
            ),
            (vec![ready(), missing()], ("1 agent ready", false)),
            (vec![ready(), ready()], ("2 agents ready", false)),
            (vec![ready(), out()], ("1 agent ready", false)),
            (vec![missing(), out()], ("Codex is signed out", true)),
        ] {
            assert_eq!(summary(&agents), (expected.0.to_owned(), expected.1));
        }
    }
}
