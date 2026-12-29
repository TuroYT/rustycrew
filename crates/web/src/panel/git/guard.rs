//! The question asked before the default branch changes on the remote.

use super::Repo;
use super::plan::{self, Action};
use super::work::{self, Task};
use crate::ui::{AlertDialog, Button, Kind, Size};
use leptos::prelude::*;
use rustycrew_i18n::t;

#[component]
pub fn DefaultBranchDialog(repo: Repo, action: Action) -> impl IntoView {
    let app = repo.app;
    let asked = Memo::new(move |_| repo.read(|status| plan::guard(action, status)).flatten());
    // Another branch was checked out meanwhile: there is nothing left to ask.
    Effect::new(move || {
        if repo.read(|_| ()).is_some() && asked.with(Option::is_none) {
            app.ui.close_overlay();
        }
    });
    let run = move |new_branch: bool| {
        app.ui.close_overlay();
        let task = Task {
            new_branch,
            ..Task::new(action)
        };
        work::start(app, &repo.thread(), task);
    };
    // A branch is named after what is committed on it.
    let nameless = move || {
        let branch = repo.read(|status| status.branch.clone()).flatten();
        let reason = |branch| {
            t!(
                format!(
                    "There are no changes to commit, so a feature branch can't be named. Create a branch yourself or continue on {branch}."
                ),
                format!(
                    "Il n’y a rien à commiter, donc impossible de nommer une branche de travail. Créez une branche vous-même ou continuez sur {branch}."
                )
            )
        };
        branch.filter(|_| !action.commits()).map(reason)
    };
    move || {
        asked.get().map(|guard| {
            let go_on = StoredValue::new(guard.go_on);
            view! {
                <AlertDialog
                    title=guard.title on_close=move |()| app.ui.close_overlay()
                    footer=Box::new(move || view! {
                        <Button size=Size::Sm attr:autofocus=true on:click=move |_| app.ui.close_overlay()>
                            {t!("Abort", "Abandonner")}
                        </Button>
                        <Button size=Size::Sm on:click=move |_| run(false)>{go_on.get_value()}</Button>
                        <Button
                            kind=Kind::Primary size=Size::Sm
                            disabled=Signal::derive(move || nameless().is_some())
                            on:click=move |_| run(true)
                        >{t!("Check out feature branch & continue", "Créer une branche de travail et continuer")}</Button>
                    }.into_any())
                >
                    {guard.text}
                    {move || nameless().map(|reason| view! { <p class="guard-note">{reason}</p> })}
                </AlertDialog>
            }
        })
    }
}
