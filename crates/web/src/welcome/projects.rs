//! The folders the user already works in, found on the server, and which to add.

use crate::app::{App, use_app};
use crate::ui::{Button, Checkbox, Glyph, Icon, Kind, ScrollFade, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, plural, t, tf};
use rustycrew_proto::rpc::{ProjectAdd, ProjectsScan};
use rustycrew_proto::{Millis, ProjectId, RepoCandidate};
use std::collections::BTreeSet;

const RECENT_MS: Millis = 30 * 24 * 60 * 60 * 1000;
/// Fewer sessions than this look like a try.
const ENOUGH_SESSIONS: u32 = 3;

/// The ones to propose: worked in lately, more than once.
fn proposed(found: &[RepoCandidate], now: Millis) -> BTreeSet<String> {
    let recent = found.iter().filter(|repo| {
        repo.sessions >= ENOUGH_SESSIONS
            && repo
                .last_active
                .is_some_and(|at| now.saturating_sub(at) <= RECENT_MS)
    });
    recent.map(|repo| repo.path.clone()).collect()
}

/// "12 sessions, 3 hours ago" and where it comes from.
fn about(repo: &RepoCandidate, now: Millis) -> String {
    let sessions = match repo.sessions {
        0 => None,
        n => Some(plural!(
            n,
            ["{n} session", "{n} sessions"],
            ["{n} session", "{n} sessions"]
        )),
    };
    let when = repo.last_active.map(|at| crate::clock::ago_long(now, at));
    let parts = [sessions, when, repo.git_remote.clone()];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

#[derive(Clone, Debug, PartialEq)]
enum Scan {
    Idle,
    Running,
    Done,
    Failed(String),
}

/// What was found and what will be added.
#[derive(Clone, Copy)]
pub(super) struct Import {
    app: App,
    scan: RwSignal<Scan>,
    found: RwSignal<Vec<RepoCandidate>>,
    selected: RwSignal<BTreeSet<String>>,
    pub busy: RwSignal<bool>,
    failed: RwSignal<Option<String>>,
    /// The recent sessions of what is added come along.
    sessions: RwSignal<bool>,
}

impl Import {
    pub fn new(app: App) -> Self {
        Self {
            app,
            scan: RwSignal::new(Scan::Idle),
            found: RwSignal::default(),
            selected: RwSignal::default(),
            busy: RwSignal::new(false),
            failed: RwSignal::new(None),
            sessions: RwSignal::new(true),
        }
    }

    pub fn count(&self) -> usize {
        self.selected.with(BTreeSet::len)
    }

    fn find(&self) {
        let this = *self;
        this.scan.set(Scan::Running);
        let reply = this.app.net.call(ProjectsScan {});
        spawn_local(async move {
            let next = match reply.await {
                Ok(found) => {
                    let proposed = proposed(&found, crate::clock::now());
                    let _ = this.selected.try_set(proposed);
                    let _ = this.found.try_set(found);
                    Scan::Done
                }
                Err(error) => Scan::Failed(error.message),
            };
            let _ = this.scan.try_set(next);
        });
    }

    /// Adds what is ticked, one after the other, then hands over the first one. Stops at the
    /// first that cannot be added: it stays ticked, those already added do not.
    pub fn run(&self, then: Callback<Option<ProjectId>>) {
        let this = *self;
        if this.busy.get_untracked() {
            return;
        }
        this.busy.set(true);
        this.failed.set(None);
        // In the order they are shown, so that the first one is the most recent.
        let paths: Vec<String> = this.selected.with_untracked(|selected| {
            this.found.with_untracked(|found| {
                let shown = found.iter().map(|repo| repo.path.clone());
                shown.filter(|path| selected.contains(path)).collect()
            })
        });
        spawn_local(async move {
            let folders: Vec<_> = paths.iter().map(crate::trust::at).collect();
            if !crate::trust::ask(this.app, &folders).await {
                let _ = this.busy.try_set(false);
                return;
            }
            let mut first = None;
            let mut added = BTreeSet::new();
            for path in paths {
                let reply = this.app.net.call(ProjectAdd {
                    path: path.clone(),
                    trust: Some(path.clone()),
                });
                match reply.await {
                    Ok(project) => {
                        added.insert(project.id.clone());
                        first.get_or_insert(project.id);
                        this.selected.try_update(|selected| selected.remove(&path));
                    }
                    Err(error) => {
                        let words = tf!(
                            "Could not add {path}: {}",
                            "Impossible d’ajouter {path} : {}",
                            error.message
                        );
                        let _ = this.failed.try_set(Some(words));
                        let _ = this.busy.try_set(false);
                        return;
                    }
                }
            }
            let _ = this.busy.try_set(false);
            // Goes on while the user starts.
            if !added.is_empty() && this.sessions.try_get_untracked() == Some(true) {
                crate::sessions::bring_in_recent(this.app, added);
            }
            then.run(first);
        });
    }
}

#[component]
pub(super) fn Projects(import: Import) -> impl IntoView {
    let retry = move || {
        view! {
            <Button kind=Kind::Ghost size=Size::Sm on:click=move |_| import.find()>{common::RETRY.get()}</Button>
        }
    };
    view! {
        {move || match import.scan.get() {
            Scan::Idle => view! {
                <div class="welcome-find">
                    <Glyph icon=Icon::FolderSearch/>
                    <span class="welcome-words">
                        <strong>{t!("Bring in your projects", "Ajoutez vos projets")}</strong>
                        <small>
                            {t!(
                                "RustyCrew can read the session history of your agents to find the folders you worked in, and their git remotes.",
                                "RustyCrew peut lire l’historique des sessions de vos agents pour trouver les dossiers où vous avez travaillé, et leurs dépôts distants Git."
                            )}
                        </small>
                    </span>
                    <Button size=Size::Sm on:click=move |_| import.find()>{t!("Find my projects", "Trouver mes projets")}</Button>
                </div>
            }.into_any(),
            Scan::Running => view! {
                <p class="welcome-line" role="status">{t!("Looking for projects in the history of your agents…", "Recherche de projets dans l’historique de vos agents…")}</p>
            }.into_any(),
            Scan::Failed(why) => view! {
                <div class="welcome-find" role="alert">
                    <span class="welcome-words">{tf!("Could not check projects. {why}", "Impossible de vérifier les projets. {why}")}</span>
                    {retry()}
                </div>
            }.into_any(),
            Scan::Done if import.found.with(Vec::is_empty) => view! {
                <div class="welcome-find" role="status">
                    <span class="welcome-words">{t!("No projects found. You can add a folder once you start.", "Aucun projet trouvé. Vous pourrez ajouter un dossier après le démarrage.")}</span>
                    {retry()}
                </div>
            }.into_any(),
            Scan::Done => view! { <Found import/> }.into_any(),
        }}
        {move || import.failed.get().map(|why| view! { <p class="welcome-failed" role="alert">{why}</p> })}
    }
}

#[component]
fn Found(import: Import) -> impl IntoView {
    let app = use_app();
    let total = move || import.found.with(Vec::len);
    let all = move |_| {
        let every = import
            .found
            .with_untracked(|found| found.iter().map(|repo| repo.path.clone()).collect());
        import.selected.set(every);
    };
    let locked = import.busy;
    let rows = move || {
        import
            .found
            .get()
            .into_iter()
            .map(|repo| {
                let words = about(&repo, app.clock.now.get_untracked());
                let RepoCandidate { path, name, .. } = repo;
                let (ticked, changed) = (path.clone(), path.clone());
                view! {
                    <li class="welcome-repo">
                        <Checkbox
                            label=format!("{name}, {path}") bare=true disabled=locked
                            checked=Signal::derive(move || import.selected.with(|s| s.contains(&ticked)))
                            on_change=move |on: bool| import.selected.update(|selected| {
                                if on {
                                    selected.insert(changed.clone());
                                } else {
                                    selected.remove(&changed);
                                }
                            })
                        />
                        <span class="welcome-words">
                            <span class="truncate" dir="auto">{name}</span>
                            <small class="truncate" dir="ltr">{path}</small>
                        </span>
                        <small class="welcome-about truncate">{words}</small>
                    </li>
                }
            })
            .collect_view()
    };
    view! {
        <div class="welcome-select">
            <span role="status">{move || {
                let (on, all) = (import.count(), total());
                plural!(on, ["{on} of {all} selected", "{on} of {all} selected"], ["{on} sur {all} sélectionné", "{on} sur {all} sélectionnés"])
            }}</span>
            <Button
                kind=Kind::Ghost size=Size::Xs on:click=all
                disabled=Signal::derive(move || locked.get() || import.count() == total())
            >
                {t!("Select all", "Tout sélectionner")}
            </Button>
            <Button
                kind=Kind::Ghost size=Size::Xs on:click=move |_| import.selected.set(BTreeSet::new())
                disabled=Signal::derive(move || locked.get() || import.count() == 0)
            >
                {t!("Select none", "Tout désélectionner")}
            </Button>
        </div>
        <ScrollFade class="welcome-repos"><ul aria-label=t!("Projects found", "Projets trouvés")>{rows}</ul></ScrollFade>
        <div class="welcome-sessions">
            <Checkbox
                label=t!("Also bring in their conversations of the last 30 days", "Reprendre aussi leurs conversations des 30 derniers jours")
                checked=import.sessions disabled=locked on_change=move |on| import.sessions.set(on)
            />
            <small>{t!("Older ones stay on this machine. Import them any time from the list of projects.", "Les plus anciennes restent sur cette machine. Importez-les quand vous voulez depuis la liste des projets.")}</small>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Millis = 100 * 24 * 60 * 60 * 1000;

    fn repo(path: &str, sessions: u32, last_active: Option<Millis>) -> RepoCandidate {
        RepoCandidate {
            path: path.into(),
            name: path.trim_start_matches('/').into(),
            git_remote: None,
            last_active,
            sessions,
        }
    }

    #[test]
    fn only_what_is_worked_in_lately_is_proposed() {
        let found = [
            repo("/at-the-limit", ENOUGH_SESSIONS, Some(NOW - RECENT_MS)),
            repo("/too-old", 40, Some(NOW - RECENT_MS - 1)),
            repo("/one-short", ENOUGH_SESSIONS - 1, Some(NOW)),
            repo("/never", 9, None),
        ];
        let proposed = proposed(&found, NOW);
        assert_eq!(proposed.into_iter().collect::<Vec<_>>(), ["/at-the-limit"]);
        assert!(super::proposed(&[], NOW).is_empty());
    }

    #[test]
    fn a_folder_says_what_is_known_of_it() {
        assert_eq!(about(&repo("/a", 0, None), NOW), "");
        assert_eq!(about(&repo("/a", 1, None), NOW), "1 session");
        let mut known = repo("/a", 2, None);
        known.git_remote = Some("github.com/ada/a".into());
        assert_eq!(about(&known, NOW), "2 sessions, github.com/ada/a");
    }
}
