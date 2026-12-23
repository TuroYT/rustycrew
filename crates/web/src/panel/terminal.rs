//! Terminals, in the drawer and in the panel. Styles: `styles/terminal.css`.

use crate::app::use_app;
use leptos::prelude::*;

/// The terminals of the current project, one at a time, with a way to open and close
/// them. The current one is `Ui::terminal`; its output comes from
/// `App::terminals.attach`. Mark the root with `data-keys="terminal"`.
#[component]
pub fn TerminalDeck(
    /// In the drawer under the conversation, else in the right panel.
    in_drawer: bool,
) -> impl IntoView {
    let app = use_app();
    let titles = move || {
        let project = app.current_project();
        app.shell.terminals.with(|list| {
            list.iter()
                .filter(|terminal| Some(&terminal.project_id) == project.as_ref())
                .map(|terminal| view! { <li>{terminal.title.clone()}</li> })
                .collect_view()
        })
    };
    view! {
        <div class="terminal-deck" class:in-drawer=in_drawer data-keys="terminal">
            <ul>{titles}</ul>
        </div>
    }
}
