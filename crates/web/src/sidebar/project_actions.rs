//! The dialog that edits the commands of a project.

use crate::actions;
use crate::app::use_app;
use crate::commands::rules::{is_reserved, spec};
use crate::keys::{Chord, Stroke};
use crate::ui::{
    Button, Dialog, Icon, IconButton, Kind, Select, SelectOption, Switch, TextField, unique,
};
use leptos::prelude::*;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::ProjectUpdate;
use rustycrew_proto::shortcuts::action_chord;
use rustycrew_proto::{ActionIcon, ProjectAction, ProjectId};

/// One action being edited.
#[derive(Clone, Copy)]
struct Draft {
    key: u64,
    name: RwSignal<String>,
    command: RwSignal<String>,
    on_worktree: RwSignal<bool>,
    icon: RwSignal<ActionIcon>,
    /// Empty for none.
    shortcut: RwSignal<String>,
}

impl Draft {
    fn new(action: ProjectAction) -> Self {
        Self {
            key: unique(),
            name: RwSignal::new(action.name),
            command: RwSignal::new(action.command),
            on_worktree: RwSignal::new(action.on_worktree),
            icon: RwSignal::new(action.icon.unwrap_or_default()),
            shortcut: RwSignal::new(action.shortcut.unwrap_or_default()),
        }
    }

    fn read(&self) -> ProjectAction {
        ProjectAction {
            name: self.name.get_untracked(),
            command: self.command.get_untracked(),
            on_worktree: self.on_worktree.get_untracked(),
            icon: Some(self.icon.get_untracked()),
            // Empty removes them.
            shortcut: Some(self.shortcut.get_untracked()),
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
                return Err(tf!(
                    "Give {name} a command, or remove it.",
                    "Donnez une commande à {name}, ou retirez-la."
                ));
            }
            (unnamed, false) => {
                if let Some(keys) = action.shortcut.as_deref().filter(|keys| !keys.is_empty()) {
                    action_chord(keys)?;
                }
                tidied.push(ProjectAction {
                    name: if unnamed { command } else { name }.to_owned(),
                    command: command.to_owned(),
                    on_worktree: action.on_worktree,
                    icon: action.icon,
                    shortcut: action.shortcut.clone(),
                });
            }
        }
    }
    Ok(tidied)
}

/// The picture and the keys of one action.
#[component]
fn Looks(draft: Draft) -> impl IntoView {
    let app = use_app();
    let mac = app.commands.is_mac();
    let icons = ActionIcon::ALL.iter().enumerate().map(|(at, icon)| {
        let mut option = SelectOption::new(at.to_string(), actions::icon_name(*icon));
        option.icon = Some(actions::icon(Some(*icon)));
        option
    });
    let icons: Vec<SelectOption> = icons.collect();
    let chosen = Signal::derive(move || {
        let at = ActionIcon::ALL
            .iter()
            .position(|icon| *icon == draft.icon.get());
        at.unwrap_or_default().to_string()
    });
    let shown = move || {
        let keys = draft.shortcut.get();
        keys.parse::<Chord>().map_or(keys, |chord| chord.label(mac))
    };
    let warning = move || {
        let keys = draft.shortcut.get();
        if keys.is_empty() {
            return None;
        }
        let chord = match action_chord(&keys) {
            Ok(chord) => chord,
            Err(problem) => return Some(problem),
        };
        let mut titles: Vec<&str> = app.commands.rules().with(|rules| {
            let same = rules.iter().filter(|rule| rule.chord == chord);
            same.filter_map(|rule| Some(spec(&rule.command)?.title.get()))
                .collect()
        });
        titles.dedup();
        if !titles.is_empty() {
            let titles = titles.join(", ");
            return Some(tf!(
                "These keys also run: {titles}. The action wins while its project is open.",
                "Ces touches lancent aussi : {titles}. L’action l’emporte quand son projet est ouvert."
            ));
        }
        is_reserved(&chord, mac).then(|| {
            t!(
                "A browser tab keeps these keys for itself. They work in the desktop window.",
                "Un onglet du navigateur garde ces touches pour lui. Elles marchent dans la fenêtre de bureau."
            )
            .to_owned()
        })
    };
    let record = move |event: web_sys::KeyboardEvent| {
        let plain = !(event.ctrl_key() || event.meta_key() || event.alt_key() || event.shift_key());
        // These keep their job: moving on, saving, closing.
        if event.key() == "Tab" || plain && matches!(event.key().as_str(), "Enter" | "Escape") {
            return;
        }
        event.prevent_default();
        event.stop_propagation();
        // not translated
        if plain && matches!(event.key().as_str(), "Backspace" | "Delete") {
            draft.shortcut.set(String::new());
        } else if let Some(chord) = Stroke::from_event(&event).to_chord(mac) {
            draft.shortcut.set(chord.to_string());
        }
    };
    view! {
        <div class="action-looks">
            <Select
                options=icons value=chosen label=t!("Icon", "Icône")
                on_change=move |at: String| {
                    if let Some(icon) = at.parse().ok().and_then(|at: usize| ActionIcon::ALL.get(at)) {
                        draft.icon.set(*icon);
                    }
                }
            />
            <input
                class="input mono" type="text" readonly=true prop:value=shown on:keydown=record
                aria-label=t!("Shortcut", "Raccourci")
                placeholder=t!("Shortcut: press the keys", "Raccourci : tapez les touches")
            />
            <Show when=move || draft.shortcut.with(|keys| !keys.is_empty())>
                <IconButton icon=Icon::X label=t!("Remove the shortcut", "Retirer le raccourci") on:click=move |_| draft.shortcut.set(String::new())/>
            </Show>
        </div>
        {move || warning().map(|text| view! { <p class="note action-warning" role="status">{text}</p> })}
    }
}

#[component]
pub fn ProjectActions(id: ProjectId) -> impl IntoView {
    let app = use_app();
    let project = untrack(|| app.shell.project(&id));
    let name = project.as_ref().map(|p| p.name.clone()).unwrap_or_default();
    let actions = project.map(|p| p.actions).unwrap_or_default();
    let blank = ProjectAction::default;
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
            <Button on:click=move |_| close()>{common::CANCEL.get()}</Button>
            <Button kind=Kind::Primary on:click=move |_| save()>{t!("Save actions", "Enregistrer les actions")}</Button>
        }
        .into_any()
    };
    view! {
        <Dialog title=tf!("Actions of {name}", "Actions de {name}") on_close=move |()| close() footer=Box::new(footer)>
            <p>{t!("Commands you run often, such as a test suite or a development server. Each runs in a terminal of the project.", "Des commandes que vous lancez souvent, comme une suite de tests ou un serveur de développement. Chacune s’exécute dans un terminal du projet.")}</p>
            <For each=move || drafts.get() key=|draft| draft.key let:draft>
                <div class="action-draft">
                    <TextField label=common::NAME.get() value=draft.name placeholder=t!("Test", "Tests")/>
                    <TextField
                        label=common::COMMAND.get() value=draft.command mono=true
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
                    <Looks draft/>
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
            ..ProjectAction::default()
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
    fn a_shortcut_one_would_type_is_refused() {
        let keys = |keys: &str| ProjectAction {
            shortcut: Some(keys.into()),
            ..action("Dev", "run")
        };
        assert!(tidy([keys("t")]).is_err());
        assert_eq!(tidy([keys("mod+shift+u")]), Ok(vec![keys("mod+shift+u")]));
    }

    #[test]
    fn an_action_needs_a_command() {
        assert_eq!(
            tidy([action("Dev", " ")]),
            Err("Give Dev a command, or remove it.".to_owned())
        );
    }
}
