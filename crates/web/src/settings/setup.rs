//! Installing an agent, signing in to it and updating it: the buttons, and the way to the terminal
//! where it happens.

use super::agents::{AgentAdvice, advice, command_in};
use super::controls::{Block, Row, Words};
use crate::app::{App, use_app};
use crate::new_thread::scratch;
use crate::router::Route;
use crate::ui::{Button, Icon};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{AgentSetupGet, AgentSetupRun};
use rustycrew_proto::{
    AgentId, AgentInfo, AgentSetup, AgentStatus, AgentStep, RpcError, SetupAction,
};

/// The name of a step, and what it does.
fn words(action: SetupAction, status: &AgentStatus) -> Option<(&'static str, &'static str)> {
    Some(match action {
        SetupAction::Install => (
            t!("Install", "Installer"),
            t!(
                "Downloads and runs the official installer on the computer of the server.",
                "Télécharge et lance l’installateur officiel sur l’ordinateur du serveur."
            ),
        ),
        SetupAction::SignIn if *status == AgentStatus::Ready => (
            t!("Change account", "Changer de compte"),
            t!(
                "Signs in again. The new account replaces this one, also in your terminal. To keep both, add a provider.",
                "Relance la connexion. Le nouveau compte remplace celui-ci, aussi dans votre terminal. Pour garder les deux, ajoutez un fournisseur."
            ),
        ),
        SetupAction::SignIn => (
            t!("Sign in", "Se connecter"),
            t!(
                "Opens the sign-in of the agent in a terminal. Follow what it says there.",
                "Ouvre la connexion de l’agent dans un terminal. Suivez ce qu’il y indique."
            ),
        ),
        SetupAction::Update => (
            t!("Update", "Mettre à jour"),
            t!(
                "Looks for a newer version and installs it. Running threads keep theirs until they restart.",
                "Cherche une version plus récente et l’installe. Les fils en cours gardent la leur jusqu’à leur redémarrage."
            ),
        ),
        SetupAction::Unknown => return None,
    })
}

/// What the server can do for an agent, read anew each time its state changes. `None` until it
/// answered, and when it does not say: an older server, or a device that may only watch.
pub(crate) fn steps(app: App, info: Memo<Option<AgentInfo>>) -> RwSignal<Option<AgentSetup>> {
    let setup = RwSignal::new(None);
    let asked = Memo::new(move |_| {
        info.with(|info| {
            info.as_ref()
                .map(|info| (info.id.clone(), info.status.clone(), info.version.clone()))
        })
    });
    // Only the newest request may fill it: an older one may answer late.
    let latest = StoredValue::new(0u32);
    Effect::new(move |_| {
        let Some((agent, status, _)) = asked.get() else {
            return setup.set(None);
        };
        let ticket = latest.get_value().wrapping_add(1);
        latest.set_value(ticket);
        if status == AgentStatus::Checking || !app.shell.full_access() {
            return;
        }
        let reply = app.net.call(AgentSetupGet { agent });
        spawn_local(async move {
            let answer = reply.await.ok();
            if latest.try_get_value() == Some(ticket) {
                let _ = setup.try_set(answer);
            }
        });
    });
    setup
}

/// Starts a step and shows the terminal it runs in.
pub(crate) fn start(app: App, agent: AgentId, action: SetupAction, busy: RwSignal<bool>) {
    busy.set(true);
    let first = app
        .shell
        .projects
        .with_untracked(|all| all.first().map(|p| p.id.clone()));
    spawn_local(async move {
        let started = async {
            // A terminal belongs to a project, even when there is none yet.
            let project = match first {
                Some(project) => project,
                None => scratch(app).await?,
            };
            let call = AgentSetupRun {
                agent,
                action,
                project_id: project.clone(),
                // The view sends its real size as soon as it shows the terminal.
                cols: 120,
                rows: 30,
            };
            let terminal = app.net.call(call).await?;
            // One that was running already may be in another project.
            Ok::<_, RpcError>((terminal.project_id.clone(), terminal))
        };
        match started.await {
            Ok((project, terminal)) => {
                let route = Route::New {
                    project: Some(project.clone()),
                };
                app.router.go(route);
                app.ui.terminal.set(Some(terminal.id));
                app.panels.set_drawer(None, &project, true);
            }
            Err(error) => app.ui.toasts.error(error.message),
        }
        let _ = busy.try_set(false);
    });
}

/// The button of a step.
#[component]
pub(crate) fn StepButton(
    agent: AgentId,
    action: SetupAction,
    label: &'static str,
    busy: RwSignal<bool>,
) -> impl IntoView {
    let app = use_app();
    view! {
        <Button icon=Icon::Terminal busy on:click=move |_| start(app, agent.clone(), action, busy)>
            {label}
        </Button>
    }
}

/// The problem of an agent and what can be done about it, or for it.
#[component]
pub(super) fn Setup(info: Memo<Option<AgentInfo>>) -> impl IntoView {
    let setup = steps(use_app(), info);
    let busy = RwSignal::new(false);
    let status = Memo::new(move |_| {
        info.with(|info| {
            info.as_ref()
                .map_or(AgentStatus::Unknown, |i| i.status.clone())
        })
    });
    let has_steps = Memo::new(move |_| {
        setup.with(|setup| setup.as_ref().is_some_and(|setup| !setup.steps.is_empty()))
    });
    let problem = move || {
        let text = status.with(|status| advice(status).map(str::to_owned))?;
        // The button below runs it, for the right account.
        let command = command_in(&text).filter(|_| !has_steps.get());
        Some(view! { <AgentAdvice text command/> })
    };
    let row = move |step: AgentStep| {
        let agent = info.with_untracked(|info| info.as_ref().map(|info| info.id.clone()))?;
        let action = step.action;
        let (label, hint) = status.with_untracked(|status| words(action, status))?;
        let words = Words::Text {
            title: Signal::stored(label.to_owned()),
            hint: Signal::stored(hint.to_owned()),
        };
        let command = step.command;
        let note = move || view! { <code class="setup-command" dir="ltr">{command.clone()}</code> };
        Some(view! {
            <Row words note=note>
                <StepButton agent action label busy/>
            </Row>
        })
    };
    let rows = move || {
        let setup = setup.get()?;
        if setup.folder.is_none() && setup.steps.is_empty() {
            return None;
        }
        let folder = setup.folder.map(|folder| {
            let words = Words::Text {
                title: Signal::stored(t!("Account folder", "Dossier du compte").to_owned()),
                hint: Signal::stored(
                    t!(
                        "Where the agent keeps its sign-in, its settings and its skills.",
                        "Là où l’agent garde sa connexion, ses réglages et ses compétences."
                    )
                    .to_owned(),
                ),
            };
            view! { <Row words><code class="setup-command" dir="ltr">{folder}</code></Row> }
        });
        // Read again when the state changes, as the words depend on it.
        status.track();
        let steps = setup.steps.into_iter().filter_map(row).collect_view();
        Some(view! {
            <Block title={t!("Installation and account", "Installation et compte")}>
                {folder}
                {steps}
            </Block>
        })
    };
    view! {
        {problem}
        {rows}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_step_has_its_words_and_an_unknown_one_none() {
        let out = AgentStatus::SignedOut { hint: "x".into() };
        let title = |action, status: &AgentStatus| words(action, status).map(|(title, _)| title);
        assert_eq!(title(SetupAction::SignIn, &out), Some("Sign in"));
        assert_eq!(
            title(SetupAction::SignIn, &AgentStatus::Ready),
            Some("Change account")
        );
        assert_eq!(title(SetupAction::Install, &out), Some("Install"));
        assert_eq!(title(SetupAction::Update, &out), Some("Update"));
        assert_eq!(title(SetupAction::Unknown, &out), None);
    }
}
