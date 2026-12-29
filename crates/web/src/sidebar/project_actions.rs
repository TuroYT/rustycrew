//! The dialog that edits the commands of a project.

use crate::app::use_app;
use crate::ui::{Button, Dialog, Icon, IconButton, Kind, Switch, TextField, unique};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::ProjectUpdate;
use rustycrew_proto::{ProjectAction, ProjectId};

/// One action being edited.
#[derive(Clone, Copy)]
struct Draft {
    key: u64,
    name: RwSignal<String>,
    command: RwSignal<String>,
    on_worktree: RwSignal<bool>,
}

impl Draft {
    fn new(action: ProjectAction) -> Self {
        Self {
            key: unique(),
            name: RwSignal::new(action.name),
            command: RwSignal::new(action.command),
            on_worktree: RwSignal::new(action.on_worktree),
        }
    }

    fn read(&self) -> ProjectAction {
        ProjectAction {
            name: self.name.get_untracked(),
            command: self.command.get_untracked(),
            on_worktree: self.on_worktree.get_untracked(),
        }
    }
}

/// Trims, drops blank lines, and names an action after its command when it has no name.
fn tidy(actions: impl IntoIterator<Item = ProjectAction>) -> Result<Vec<ProjectAction>, String> {
    let mut tidied = Vec::new();
    for action in actions {
        let (name, command) = (action.name.trim(), action.command.trim());
        match (name.is_empty(), command.is_empty()) {
            (true, true) => {}
            (false, true) => {
                return Err(t!(
                    format!("Give {name} a command, or remove it."),
                    format!("Donnez une commande à {name}, ou retirez-la.")
                ));
            }
            (unnamed, false) => tidied.push(ProjectAction {
                name: if unnamed { command } else { name }.to_owned(),
                command: command.to_owned(),
                on_worktree: action.on_worktree,
            }),
        }
    }
    Ok(tidied)
}

#[component]
pub fn ProjectActions(id: ProjectId) -> impl IntoView {
    let app = use_app();
    let project = untrack(|| app.shell.project(&id));
    let name = project.as_ref().map(|p| p.name.clone()).unwrap_or_default();
    let actions = project.map(|p| p.actions).unwrap_or_default();
    let blank = || ProjectAction {
        name: String::new(),
        command: String::new(),
        on_worktree: false,
    };
    let first = if actions.is_empty() {
        vec![blank()]
    } else {
        actions
    };
    let drafts = RwSignal::new(first.into_iter().map(Draft::new).collect::<Vec<_>>());
    let error = RwSignal::new(None::<String>);
    let close = move || app.ui.close_overlay();
    // The drafts of removed rows live until the dialog closes.
    let owner = Owner::current();
    let add = move |_| {
        let draft = match &owner {
            Some(owner) => owner.with(|| Draft::new(blank())),
            None => Draft::new(blank()),
        };
        drafts.update(|drafts| drafts.push(draft));
    };
    let save = move || {
        match tidy(
            drafts.with_untracked(|drafts| drafts.iter().map(Draft::read).collect::<Vec<_>>()),
        ) {
            Err(problem) => error.set(Some(problem)),
            Ok(actions) => {
                // Read again: something else may have changed since the dialog opened.
                let Some(mut project) = untrack(|| app.shell.project(&id)) else {
                    return close();
                };
                project.actions = actions;
                app.net
                    .call_then(ProjectUpdate { project }, move |reply| match reply {
                        Ok(_) => close(),
                        Err(failed) => {
                            let _ = error.try_set(Some(failed.message));
                        }
                    });
            }
        }
    };
    let footer = move || {
        view! {
            <Button on:click=move |_| close()>{t!("Cancel", "Annuler")}</Button>
            <Button kind=Kind::Primary on:click=move |_| save()>{t!("Save actions", "Enregistrer les actions")}</Button>
        }
        .into_any()
    };
    view! {
        <Dialog title=t!(format!("Actions of {name}"), format!("Actions de {name}")) on_close=move |()| close() footer=Box::new(footer)>
            <p>{t!("Commands you run often, such as a test suite or a development server. Each runs in a terminal of the project.", "Des commandes que vous lancez souvent, comme une suite de tests ou un serveur de développement. Chacune s’exécute dans un terminal du projet.")}</p>
            <For each=move || drafts.get() key=|draft| draft.key let:draft>
                <div class="action-draft">
                    <TextField label=t!("Name", "Nom") value=draft.name placeholder=t!("Test", "Tests")/>
                    <TextField
                        label=t!("Command", "Commande") value=draft.command mono=true
                        // A command, not translated.
                        placeholder="cargo test"
                    />
                    <IconButton icon=Icon::Trash2 label=t!("Remove this action", "Retirer cette action") on:click=move |_| {
                        drafts.update(|drafts| drafts.retain(|other| other.key != draft.key));
                    }/>
                    <Switch
                        label=t!("Also run it when a worktree is created", "La lancer aussi à la création d’un worktree") checked=draft.on_worktree
                        on_change=move |on| draft.on_worktree.set(on)
                    />
                </div>
            </For>
            <Button icon=Icon::Plus on:click=add>{t!("Add an action", "Ajouter une action")}</Button>
            {move || error.get().map(|error| view! { <p class="form-error" role="alert">{error}</p> })}
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(name: &str, command: &str) -> ProjectAction {
        ProjectAction {
            name: name.into(),
            command: command.into(),
            on_worktree: true,
        }
    }

    #[test]
    fn blank_actions_disappear_and_unnamed_ones_take_their_command() {
        let tidied = tidy([
            action(" ", ""),
            action("", " cargo test "),
            action(" Dev ", "trunk serve"),
        ]);
        assert_eq!(
            tidied,
            Ok(vec![
                action("cargo test", "cargo test"),
                action("Dev", "trunk serve")
            ])
        );
        assert_eq!(tidy([]), Ok(vec![]));
    }

    #[test]
    fn an_action_needs_a_command() {
        assert_eq!(
            tidy([action("Dev", " ")]),
            Err("Give Dev a command, or remove it.".to_owned())
        );
    }
}
