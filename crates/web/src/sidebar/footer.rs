//! The bottom of the sidebar: the other screens, and what can be undone.

use super::undo::UndoNotice;
use crate::app::use_app;
use crate::router::{Route, Section};
use crate::ui::{Glyph, Icon};
use leptos::prelude::*;
use rustycrew_i18n::{common, t};
use rustycrew_proto::{AgentInfo, AgentStatus};

/// Whether no agent can work, so that the settings ask to be opened. One that is ready is
/// enough: the troubles of the others stay in there.
fn needs_attention(agents: &[AgentInfo]) -> bool {
    let any = |status: AgentStatus| agents.iter().any(|agent| agent.status == status);
    !any(AgentStatus::Ready) && !any(AgentStatus::Checking)
}

#[component]
pub fn Footer() -> impl IntoView {
    let app = use_app();
    let away = Memo::new(move |_| {
        app.router
            .route
            .with(|route| route.is_modal() || *route == Route::PullRequests)
    });
    let attention = Memo::new(move |_| app.shell.agents.with(|agents| needs_attention(agents)));
    let link = move |route: Route, label: &'static str, command: &'static str, icon: AnyView| {
        view! {
            <a
                class="foot-link" draggable="false" href=move || app.router.href(route.clone())
                aria-label=label data-tip=label data-tip-side="above" data-tip-keys=move || app.commands.shortcut(command)
            >{icon}</a>
        }
    };
    view! {
        <footer class="sidebar-foot">
            {move || if away.get() {
                view! {
                    <button
                        type="button" class="foot-back"
                        on:click=move |_| {
                            if app.router.route.with_untracked(Route::is_modal) {
                                app.router.close_modal();
                            } else {
                                app.router.back();
                            }
                        }
                    >
                        <Glyph icon=Icon::ArrowLeft/>
                        {common::BACK.get()}
                    </button>
                }.into_any()
            } else {
                let settings = view! {
                    <Glyph icon=Icon::Settings/>
                    <Show when=move || attention.get()>
                        <span class="foot-dot" role="img" aria-label=t!("No agent is ready", "Aucun agent n’est prêt")></span>
                    </Show>
                }.into_any();
                let pulls = view! { <Glyph icon=Icon::GitPullRequestArrow/> }.into_any();
                let usage = view! { <Glyph icon=Icon::ChartNoAxesColumn/> }.into_any();
                view! {
                    <nav class="foot-links" aria-label=t!("Screens", "Écrans")>
                        {link(Route::Settings(Section::General), common::SETTINGS.get(), "settings.open", settings)}
                        {link(Route::PullRequests, t!("Pull requests", "Pull requests"), "pull_requests.open", pulls)}
                        {link(Route::Usage, t!("Usage", "Utilisation"), "usage.open", usage)}
                    </nav>
                }.into_any()
            }}
            <UndoNotice/>
        </footer>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Capabilities, Driver};

    fn agent(status: AgentStatus) -> AgentInfo {
        AgentInfo {
            id: "a".into(),
            name: "a".into(),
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
        let missing = || {
            agent(AgentStatus::Missing {
                hint: String::new(),
            })
        };
        assert!(needs_attention(&[]));
        assert!(needs_attention(&[missing()]));
        assert!(!needs_attention(&[missing(), agent(AgentStatus::Checking)]));
        assert!(!needs_attention(&[missing(), agent(AgentStatus::Ready)]));
    }
}
