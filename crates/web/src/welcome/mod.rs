//! The first thing a new user sees: which agents are ready, and which projects to bring in.
//! Styles: `styles/composer.css`.

mod agents;
mod projects;

use crate::app::{App, use_app};
use crate::prefs::storage;
use crate::router::Route;
use crate::ui::{Button, InlineButton, InlineTone};
use agents::{Agents, is_ready};
use leptos::prelude::*;
use projects::{Import, Projects};
use rustycrew_i18n::{one, t};

/// Set once the welcome was gone through, on this device.
pub(crate) const DONE: &str = "rustycrew.welcome";

/// Whether to welcome: nothing is there yet, and the address asks for nothing else, so that
/// a direct link always opens.
fn is_due(done: bool, full_access: bool, is_home: bool, is_empty: bool) -> bool {
    !done && full_access && is_home && is_empty
}

/// Decided once, when the client opens: adding a project from the welcome does not end it.
pub fn starts(app: App) -> bool {
    untrack(|| {
        is_due(
            storage::get(DONE).is_some(),
            app.shell.full_access(),
            app.router.route.get() == Route::New { project: None },
            app.shell.projects.with(Vec::is_empty)
                && app.shell.threads.with(|threads| threads.is_empty()),
        )
    })
}

/// "Import 2 projects and start", or only "Start".
fn start_words(selected: usize, busy: bool) -> String {
    match (busy, selected) {
        (true, 0) => t!("Starting…", "Démarrage…").into(),
        (true, _) => t!("Importing…", "Importation…").into(),
        (false, 0) => t!("Start", "Commencer").into(),
        (false, n) if one(n) => t!(
            format!("Import {n} project and start"),
            format!("Importer {n} projet et commencer")
        ),
        (false, n) => t!(
            format!("Import {n} projects and start"),
            format!("Importer {n} projets et commencer")
        ),
    }
}

fn headline(ready: usize) -> (&'static str, String) {
    match ready {
        0 => (
            t!("Set up your agents.", "Configurez vos agents."),
            t!(
                "Install, sign in, check again.",
                "Installez, connectez-vous, vérifiez à nouveau."
            )
            .into(),
        ),
        n => (
            t!("You're set.", "C’est prêt."),
            if one(n) {
                t!(format!("{n} agent ready."), format!("{n} agent prêt."))
            } else {
                t!(format!("{n} agents ready."), format!("{n} agents prêts."))
            },
        ),
    }
}

/// One part of the page, its name on the left.
#[component]
pub(crate) fn Part(title: &'static str, children: Children) -> impl IntoView {
    view! {
        <section class="welcome-part">
            <h2>{title}</h2>
            <div class="welcome-body">{children()}</div>
        </section>
    }
}

#[component]
pub fn Welcome(on_done: Callback<()>) -> impl IntoView {
    let app = use_app();
    let ready = Memo::new(move |_| {
        app.shell
            .agents
            .with(|agents| agents.iter().filter(|agent| is_ready(agent)).count())
    });
    let import = Import::new(app);
    let finish = Callback::new(move |()| {
        // Without the storage it shows again next time, which does no harm.
        storage::set(DONE, &true);
        on_done.run(());
    });
    let start = move |_| {
        import.run(Callback::new(move |first| {
            if let Some(project) = first {
                app.router.go(Route::New {
                    project: Some(project),
                });
            }
            finish.run(());
        }));
    };
    let has_agent = Memo::new(move |_| ready.get() > 0);
    view! {
        <main class="welcome" aria-label=t!("Welcome", "Bienvenue")>
            <crate::connection::Banner/>
            <div class="welcome-page">
                <h1 class="cut-xl">{move || headline(ready.get()).0}</h1>
                <p class="welcome-about-agents">{move || headline(ready.get()).1}</p>
                <div class="welcome-parts">
                    <crate::t3_import::WelcomeOffer/>
                    <Part title=t!("Agents", "Agents")><Agents/></Part>
                    <Show when=move || has_agent.get()>
                        <Part title=t!("Projects", "Projets")><Projects import/></Part>
                    </Show>
                </div>
                <div class="welcome-foot">
                    <span class="welcome-later">
                        {move || (!has_agent.get()).then_some(t!(
                            "Your projects come after your first agent is ready.",
                            "Vos projets viendront quand votre premier agent sera prêt."
                        ))}
                    </span>
                    <Show when=move || !has_agent.get()>
                        <InlineButton tone=InlineTone::Muted on:click=move |_| finish.run(())>
                            {t!("Start without an agent", "Commencer sans agent")}
                        </InlineButton>
                    </Show>
                    <Button
                        kind=crate::ui::Kind::Primary busy=import.busy
                        disabled=Signal::derive(move || !has_agent.get()) on:click=start
                    >
                        {move || start_words(import.count(), import.busy.get())}
                    </Button>
                </div>
            </div>
        </main>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_only_opens_by_itself_on_an_empty_home() {
        assert!(is_due(false, true, true, true));
        assert!(!is_due(true, true, true, true));
        assert!(!is_due(false, false, true, true));
        assert!(!is_due(false, true, false, true));
        assert!(!is_due(false, true, true, false));
    }

    #[test]
    fn the_button_says_what_it_brings_in() {
        assert_eq!(start_words(0, false), "Start");
        assert_eq!(start_words(1, false), "Import 1 project and start");
        assert_eq!(start_words(2, false), "Import 2 projects and start");
        assert_eq!(start_words(0, true), "Starting…");
        assert_eq!(start_words(3, true), "Importing…");
        assert_eq!(headline(1).1, "1 agent ready.");
        assert_eq!(headline(0).0, "Set up your agents.");
    }
}
