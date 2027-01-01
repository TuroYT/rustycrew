//! The agents found on the server, and how to get the others going.

use crate::app::use_app;
use crate::settings::save::change_settings;
use crate::settings::setup::{StepButton, steps};
use crate::ui::{AgentLogo, Button, Glyph, Icon, Kind, Size, copy};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::AgentsRefresh;
use rustycrew_proto::{AgentId, AgentInfo, AgentStatus, SetupAction};

pub(super) fn is_ready(agent: &AgentInfo) -> bool {
    agent.status == AgentStatus::Ready
}

/// What a hint says, cut at the commands it quotes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    Words(String),
    Command(String),
}

fn pieces(hint: &str) -> Vec<Piece> {
    // An odd number of quotes leaves the last one as it is written.
    let quotes = hint.matches('`').count();
    let whole = quotes - quotes % 2;
    let mut parts = hint.splitn(whole + 1, '`');
    let mut out = Vec::new();
    let mut quoted = false;
    for part in &mut parts {
        if !part.trim().is_empty() {
            out.push(if quoted {
                Piece::Command(part.trim().to_owned())
            } else {
                Piece::Words(part.to_owned())
            });
        }
        quoted = !quoted;
    }
    out
}

/// What the button of a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Need {
    TurnOn,
    /// Opens what to do, under this name.
    Steps(&'static str),
}

fn need(status: &AgentStatus) -> Option<Need> {
    match status {
        AgentStatus::Ready | AgentStatus::Checking | AgentStatus::Unknown => None,
        AgentStatus::Disabled => Some(Need::TurnOn),
        AgentStatus::Missing { .. } => Some(Need::Steps(t!("Set up", "Installer"))),
        AgentStatus::SignedOut { .. } => Some(Need::Steps(t!("Sign in", "Se connecter"))),
        AgentStatus::Error { .. } => Some(Need::Steps(common::DETAILS.get())),
    }
}

fn hint(status: &AgentStatus) -> &str {
    match status {
        AgentStatus::Missing { hint } | AgentStatus::SignedOut { hint } => hint,
        AgentStatus::Error { message } => message,
        _ => "",
    }
}

fn state(agent: &AgentInfo) -> String {
    match &agent.status {
        AgentStatus::Ready => agent.version.clone().unwrap_or_default(),
        AgentStatus::Checking => String::new(),
        AgentStatus::Disabled => t!("Turned off", "Désactivé").into(),
        AgentStatus::Missing { .. } => t!(
            "Not installed on this machine",
            "Pas installé sur cette machine"
        )
        .into(),
        AgentStatus::SignedOut { .. } => {
            t!("Installed, not signed in", "Installé, non connecté").into()
        }
        AgentStatus::Error { .. } => t!("Does not start", "Ne démarre pas").into(),
        AgentStatus::Unknown => common::UNKNOWN_STATE.get().into(),
    }
}

#[component]
pub(super) fn Agents() -> impl IntoView {
    let app = use_app();
    // The ready ones first; each group keeps its order.
    let ids = Memo::new(move |_| {
        app.shell.agents.with(|agents| {
            let (ready, rest): (Vec<_>, Vec<_>) = agents.iter().partition(|agent| is_ready(agent));
            let all = ready.into_iter().chain(rest);
            all.map(|agent| agent.id.clone()).collect::<Vec<_>>()
        })
    });
    let checking = RwSignal::new(false);
    let refresh = Callback::new(move |()| {
        checking.set(true);
        let reply = app.net.call(AgentsRefresh {});
        spawn_local(async move {
            if let Err(error) = reply.await {
                let toasts = app.ui.toasts;
                toasts.error(tf!(
                    "Could not check the agents: {}",
                    "Impossible de vérifier les agents : {}",
                    error.message
                ));
            }
            let _ = checking.try_set(false);
        });
    });
    view! {
        <Show
            when=move || !ids.with(Vec::is_empty)
            fallback=|| view! { <p class="welcome-line">{t!("No agent is known to this server.", "Ce serveur ne connaît aucun agent.")}</p> }
        >
            <ul class="welcome-agents">
                <For each=move || ids.get() key=AgentId::clone let:id>
                    <AgentRow id refresh checking/>
                </For>
            </ul>
        </Show>
    }
}

#[component]
fn AgentRow(id: AgentId, refresh: Callback<()>, checking: RwSignal<bool>) -> impl IntoView {
    let app = use_app();
    let agent = {
        let id = id.clone();
        Memo::new(move |_| app.shell.agent(&id))
    };
    let status = Memo::new(move |_| {
        agent.with(|agent| {
            agent
                .as_ref()
                .map_or(AgentStatus::Checking, |agent| agent.status.clone())
        })
    });
    let name = move || agent.with(|agent| agent.as_ref().map(|agent| agent.name.clone()));
    let open = RwSignal::new(false);
    let saving = RwSignal::new(false);
    let turn_on = move || {
        saving.set(true);
        let saved = change_settings(app, |settings| {
            settings.agents.entry(id.clone()).or_default().enabled = true;
        });
        spawn_local(async move {
            match saved.await {
                Ok(settings) => app.shell.settings.set(settings),
                Err(error) => app.ui.toasts.error(tf!(
                    "Could not turn it on: {}",
                    "Impossible de l’activer : {}",
                    error.message
                )),
            }
            let _ = saving.try_set(false);
        });
    };
    let trailing = move || {
        match (status.get(), status.with(need)) {
        (AgentStatus::Ready, _) => view! {
            <span class="welcome-ready"><Glyph icon=Icon::Check/>{t!("Ready", "Prêt")}</span>
        }
        .into_any(),
        (_, Some(Need::TurnOn)) => {
            let turn_on = turn_on.clone();
            view! {
                <Button size=Size::Xs busy=saving on:click=move |_| turn_on()>{t!("Turn on", "Activer")}</Button>
            }
            .into_any()
        }
        (_, Some(Need::Steps(words))) => view! {
            <Button
                size=Size::Xs
                attr:aria-expanded=move || if open.get() { "true" } else { "false" }
                on:click=move |_| open.update(|open| *open = !*open)
            >
                {words}
            </Button>
        }
        .into_any(),
        _ => view! { <span class="welcome-checking" role="status">{t!("Checking…", "Vérification…")}</span> }.into_any(),
    }
    };
    let has_steps =
        move || open.get() && status.with(|status| matches!(need(status), Some(Need::Steps(_))));
    view! {
        <li>
            <div class="welcome-agent">
                <AgentLogo agent/>
                <span class="welcome-name truncate">{name}</span>
                <span class="welcome-state truncate">
                    {move || agent.with(|agent| agent.as_ref().map(state))}
                </span>
                {trailing}
            </div>
            <Show when=has_steps>
                <div class="welcome-steps">
                    <p>{move || status.with(|status| pieces(hint(status))).into_iter().map(|piece| match piece {
                        Piece::Words(words) => view! { <span>{words}</span> }.into_any(),
                        Piece::Command(command) => view! { <Command command/> }.into_any(),
                    }).collect_view()}</p>
                    <SetupSteps agent/>
                    <Button
                        size=Size::Xs icon=Icon::RefreshCw busy=checking
                        on:click=move |_| refresh.run(())
                    >
                        {t!("Check again", "Vérifier à nouveau")}
                    </Button>
                </div>
            </Show>
        </li>
    }
}

/// Buttons for what the server can do by itself, each with the command it runs.
#[component]
fn SetupSteps(agent: Memo<Option<AgentInfo>>) -> impl IntoView {
    let setup = steps(use_app(), agent);
    let busy = RwSignal::new(false);
    let buttons = move || {
        let id = agent.with_untracked(|agent| agent.as_ref().map(|agent| agent.id.clone()))?;
        let steps = setup.get()?.steps.into_iter();
        let buttons = steps.filter_map(|step| {
            let label = match step.action {
                SetupAction::Install => t!("Install", "Installer"),
                SetupAction::SignIn => t!("Sign in", "Se connecter"),
                SetupAction::Update | SetupAction::Unknown => return None,
            };
            let (agent, action) = (id.clone(), step.action);
            Some(view! {
                <div class="setup-step">
                    <StepButton agent action label busy/>
                    <code class="setup-command" dir="ltr">{step.command}</code>
                </div>
            })
        });
        Some(buttons.collect_view())
    };
    view! { {buttons} }
}

/// A command to run in a terminal of the machine that runs RustyCrew.
#[component]
fn Command(command: String) -> impl IntoView {
    let app = use_app();
    let text = command.clone();
    view! {
        <span class="welcome-command">
            <code dir="ltr">{command}</code>
            <Button
                kind=Kind::Ghost size=Size::Xs icon=Icon::Copy
                on:click=move |_| copy(app, text.clone(), common::COMMAND.get())
            >
                {common::COPY.get()}
            </Button>
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Piece {
        Piece::Words(text.into())
    }
    fn command(text: &str) -> Piece {
        Piece::Command(text.into())
    }

    #[test]
    fn commands_are_taken_out_of_a_hint() {
        assert_eq!(pieces(""), []);
        assert_eq!(pieces("Install it."), [words("Install it.")]);
        assert_eq!(
            pieces("Run `claude login`, then come back."),
            [
                words("Run "),
                command("claude login"),
                words(", then come back.")
            ]
        );
        assert_eq!(
            pieces("`a` or `b`"),
            [command("a"), words(" or "), command("b")]
        );
    }

    #[test]
    fn a_quote_that_does_not_close_stays_as_it_is() {
        assert_eq!(pieces("Run `é"), [words("Run `é")]);
        assert_eq!(pieces("`a` then `b"), [command("a"), words(" then `b")]);
    }

    #[test]
    fn each_state_has_its_button() {
        let hint = String::new;
        assert_eq!(need(&AgentStatus::Ready), None);
        assert_eq!(need(&AgentStatus::Checking), None);
        assert_eq!(need(&AgentStatus::Disabled), Some(Need::TurnOn));
        assert_eq!(
            need(&AgentStatus::SignedOut { hint: hint() }),
            Some(Need::Steps("Sign in"))
        );
    }
}
