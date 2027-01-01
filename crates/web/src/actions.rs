//! The picture and the keys of a project's actions.

use crate::app::App;
use crate::keys::Stroke;
use crate::new_thread;
use crate::router::Route;
use crate::ui::Icon;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::shortcuts::{Context, action_chord};
use rustycrew_proto::{ActionIcon, ProjectAction};

pub fn icon(of: Option<ActionIcon>) -> Icon {
    match of.unwrap_or_default() {
        ActionIcon::Play => Icon::Play,
        ActionIcon::Test => Icon::FlaskConical,
        ActionIcon::Lint => Icon::ListTodo,
        ActionIcon::Configure => Icon::Wrench,
        ActionIcon::Build => Icon::Hammer,
        ActionIcon::Debug => Icon::Bug,
    }
}

pub fn icon_name(of: ActionIcon) -> &'static str {
    match of {
        ActionIcon::Play => t!("Run", "Lancer"),
        ActionIcon::Test => t!("Test", "Tests"),
        ActionIcon::Lint => t!("Lint", "Vérifications"),
        ActionIcon::Configure => t!("Configure", "Configuration"),
        ActionIcon::Build => t!("Build", "Compilation"),
        ActionIcon::Debug => t!("Debug", "Débogage"),
    }
}

/// The keys of an action as shown on this system.
pub fn keys_label(action: &ProjectAction, mac: bool) -> Option<String> {
    let chord = action_chord(action.shortcut.as_deref()?).ok()?;
    Some(chord.label(mac))
}

/// The action these keys run. As for commands, a terminal and a web page get their keys first.
fn under<'a>(
    actions: &'a [ProjectAction],
    stroke: &Stroke,
    context: &Context,
) -> Option<&'a ProjectAction> {
    if context.modal_open || context.terminal_focus || context.browser_focus {
        return None;
    }
    actions.iter().find(|action| {
        let chord = action
            .shortcut
            .as_deref()
            .and_then(|keys| action_chord(keys).ok());
        chord.is_some_and(|chord| stroke.matches(&chord, context.is_mac))
    })
}

/// What a stroke runs among the actions of the project on screen.
pub fn under_keys(app: App, stroke: &Stroke, context: &Context) -> Option<impl FnOnce() + use<>> {
    if !untrack(|| app.shell.full_access()) {
        return None;
    }
    // A new thread whose address names no project still has one, as in the palette.
    let project = untrack(|| match app.router.workspace.get() {
        Route::New { project } => new_thread::project_of(app, project.as_ref()),
        _ => app.shell.project(&app.current_project()?),
    })?;
    let id = project.id.clone();
    let command = under(&project.actions, stroke, context)?.command.clone();
    Some(move || app.open_terminal(&id, Some(command)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actions() -> Vec<ProjectAction> {
        vec![ProjectAction {
            name: "Test".into(),
            command: "cargo test".into(),
            shortcut: Some("mod+shift+u".into()),
            ..ProjectAction::default()
        }]
    }

    #[test]
    fn keys_run_their_action_but_not_in_a_terminal_or_a_web_page() {
        let stroke = Stroke {
            key: "U".into(),
            code: "KeyU".into(),
            ctrl: true,
            shift: true,
            ..Stroke::default()
        };
        let actions = actions();
        let found = |context: Context| under(&actions, &stroke, &context).is_some();
        assert!(found(Context::default()));
        assert!(found(Context {
            editable_focus: true,
            ..Context::default()
        }));
        for busy in [
            Context {
                terminal_focus: true,
                ..Context::default()
            },
            Context {
                browser_focus: true,
                ..Context::default()
            },
            Context {
                modal_open: true,
                ..Context::default()
            },
            // Ctrl is not Cmd.
            Context {
                is_mac: true,
                ..Context::default()
            },
        ] {
            assert!(!found(busy));
        }
        assert!(under(&[], &stroke, &Context::default()).is_none());
    }
}
