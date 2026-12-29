//! What a row has no room for, shown beside it while the pointer rests there.

use super::icon::ProjectIcon;
use crate::app::use_app;
use crate::ui::{AgentLogo, Glyph, Icon};
use leptos::prelude::*;
use rustycrew_i18n::{one, t};
use rustycrew_proto::{OriginKind, StatusReason, Thread, ThreadStatus, WorkspaceKind};

/// `1 terminal process running`, `3 terminal processes running`.
fn processes(count: usize) -> String {
    if one(count) {
        t!(
            format!("{count} terminal process running"),
            format!("{count} processus en cours dans le terminal")
        )
    } else {
        t!(
            format!("{count} terminal processes running"),
            format!("{count} processus en cours dans les terminaux")
        )
    }
}

/// How many commands run in the terminals of a thread.
pub fn running_terminals(thread: Signal<Thread>) -> Memo<usize> {
    let app = use_app();
    Memo::new(move |_| {
        let id = thread.with(|thread| thread.id.clone());
        app.shell.terminals.with(|terminals| {
            let mine = terminals
                .iter()
                .filter(|t| t.thread_id.as_ref() == Some(&id));
            mine.filter(|t| t.busy && t.exit_code.is_none()).count()
        })
    })
}

/// The agent and model a thread runs with, as the user knows them.
fn model_name(thread: Signal<Thread>) -> Memo<String> {
    let app = use_app();
    Memo::new(move |_| {
        let config = thread.with(|thread| thread.config.clone());
        let Some(agent) = app.shell.agent(&config.agent) else {
            return config.model.unwrap_or_default();
        };
        let Some(id) = config.model else {
            return agent.name;
        };
        let model = agent.model(&id);
        let model = model.map_or(id.as_str(), |model| &model.name);
        format!("{}, {model}", agent.name)
    })
}

#[component]
pub fn ThreadDetails(#[prop(into)] thread: Signal<Thread>) -> impl IntoView {
    let app = use_app();
    let shown = thread.get_untracked();
    let project = untrack(|| app.shell.project(&shown.project_id)).map(|p| p.name);
    let processes = running_terminals(thread);
    let model = model_name(thread);
    let agent = {
        let id = shown.config.agent.clone();
        Memo::new(move |_| app.shell.agent(&id))
    };
    let trouble = match (shown.status, &shown.reason) {
        (ThreadStatus::Failed, Some(StatusReason::UsageLimited { .. })) => Some((
            "warning",
            t!("Usage limit reached", "Limite d’utilisation atteinte"),
        )),
        (ThreadStatus::Failed, _) => {
            Some(("error", t!("Error occurred", "Une erreur est survenue")))
        }
        _ => None,
    };
    let origin = shown.origin.as_ref().and_then(|origin| {
        let from = origin
            .thread_id
            .as_ref()
            .and_then(|id| app.shell.thread_untracked(id));
        let title = from.map(|thread| thread.title);
        Some(match origin.kind {
            OriginKind::Fork => t!(
                format!("Forked from {}", title?),
                format!("Dérivé de {}", title?)
            ),
            OriginKind::Delegate => t!(
                format!("Handed off from {}", title?),
                format!("Confié par {}", title?)
            ),
            OriginKind::Schedule => t!(
                "Started by a scheduled task",
                "Lancé par une tâche planifiée"
            )
            .into(),
            OriginKind::Unknown => return None,
        })
    });
    let worktree = shown.workspace.kind == WorkspaceKind::Worktree;
    let line = |icon: Icon, text: String| {
        view! {
            <li><Glyph icon/><span class="truncate" dir="auto">{text}</span></li>
        }
    };
    view! {
        <div class="thread-details">
            <p class="thread-details-title" dir="auto">{shown.title}</p>
            <ul>
                {project.map(|name| view! {
                    <li>
                        <ProjectIcon id=shown.project_id.clone()/>
                        <span class="truncate" dir="auto">{name}</span>
                    </li>
                })}
                {shown.workspace.branch.map(|branch| line(Icon::GitBranch, branch))}
                {worktree.then(|| line(Icon::FolderGit2, shown.workspace.path))}
                <li>
                    <AgentLogo agent/>
                    <span class="truncate">{model}</span>
                </li>
                {origin.map(|text| line(Icon::GitFork, text))}
                {move || match processes.get() {
                    0 => None,
                    count => Some(line(Icon::SquareTerminal, self::processes(count))),
                }}
                {trouble.map(|(class, text)| view! {
                    <li class=class><Glyph icon=Icon::CircleAlert/><span>{text}</span></li>
                })}
            </ul>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processes_are_counted_in_words() {
        assert_eq!(processes(1), "1 terminal process running");
        assert_eq!(processes(2), "2 terminal processes running");
    }
}
