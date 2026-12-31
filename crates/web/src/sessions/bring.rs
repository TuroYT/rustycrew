//! Making threads of sessions, one after the other, while the user does something else.

use super::offer;
use super::pick::{Thing, count_of, is_wanted};
use crate::app::App;
use crate::prefs::Shelf;
use crate::router::Route;
use crate::ui::Toast;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, plural, t, tf};
use rustycrew_proto::rpc::{SessionImport, SessionsList};
use rustycrew_proto::{Millis, PastSession, ProjectId, RpcError, SessionFolder, Thread, ThreadId};
use std::collections::BTreeSet;
use wasm_bindgen::JsCast;

/// What "recent" means where nobody chooses session by session.
pub const RECENT_MS: Millis = 30 * 24 * 60 * 60 * 1000;
/// Errors told in full. The others only count.
const TOLD: usize = 5;

/// A session to import, and its title for when that fails.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub call: SessionImport,
    pub title: String,
    pub last_active: Millis,
    /// It goes where threads without a project are.
    pub no_project: bool,
    /// The folder that becomes a project with it.
    pub new_project: Option<String>,
}

impl Wanted {
    /// Without a project the server finds the one of its folder.
    pub fn new(session: &PastSession, project: Option<ProjectId>) -> Self {
        Self {
            call: SessionImport {
                agent: session.agent.clone(),
                id: session.id.clone(),
                project_id: project,
                trust: None,
            },
            title: session.title.clone(),
            last_active: session.last_active,
            no_project: false,
            new_project: None,
        }
    }
}

/// What to import of `sessions`, all in the same place.
pub fn newest_first<'a>(
    sessions: impl Iterator<Item = &'a PastSession>,
    project: Option<&ProjectId>,
) -> Vec<Wanted> {
    let mut wanted: Vec<_> = sessions
        .map(|session| Wanted::new(session, project.cloned()))
        .collect();
    wanted.sort_by_key(|wanted| std::cmp::Reverse(wanted.last_active));
    wanted
}

/// Imports one, after making sure that there is a place for what has no project.
async fn import(app: App, mut wanted: Wanted) -> Result<Thread, RpcError> {
    if wanted.no_project {
        let known = app
            .shell
            .scratch
            .with_untracked(|project| Some(project.as_ref()?.id.clone()));
        wanted.call.project_id = Some(match known {
            Some(id) => id,
            None => crate::new_thread::scratch(app).await?,
        });
    }
    let (agent, id) = (wanted.call.agent.clone(), wanted.call.id.clone());
    let thread = app.net.call(wanted.call).await?;
    app.shell.put_thread(thread.clone());
    offer::taken(app, &agent, &id);
    Ok(thread)
}

/// Asks about the folders that become projects. After a no, their sessions are left out.
async fn vouched(app: App, mut all: Vec<Wanted>) -> Vec<Wanted> {
    let new: BTreeSet<String> = all.iter().filter_map(|w| w.new_project.clone()).collect();
    let new: Vec<String> = new.into_iter().collect();
    if let Some(trusted) = crate::trust::ask_about(app, &new).await {
        for wanted in &mut all {
            let folder = wanted.new_project.as_ref();
            wanted.call.trust = folder.and_then(|folder| trusted.get(folder)).cloned();
        }
    } else {
        all.retain(|wanted| wanted.new_project.is_none());
    }
    all
}

/// Imports one session and opens it. Says whether it did: a folder may not be trusted.
pub async fn open_one(app: App, wanted: Wanted) -> Result<bool, RpcError> {
    let Some(wanted) = vouched(app, vec![wanted]).await.pop() else {
        return Ok(false);
    };
    let thread = import(app, wanted).await?;
    app.router.go(Route::Thread(thread.id));
    Ok(true)
}

/// Imports several. A toast tells how far it is, then what came of it.
pub fn bring_in(app: App, all: Vec<Wanted>) {
    let toasts = app.ui.toasts;
    spawn_local(async move {
        let all = vouched(app, all).await;
        if all.is_empty() {
            return;
        }
        let total = all.len();
        let toast = toasts.show(Toast::loading(progress(0, total)));
        let mut threads = Vec::new();
        let mut failed = Vec::new();
        for (done, wanted) in all.into_iter().enumerate() {
            toasts.replace(toast, Toast::loading(progress(done, total)));
            let title = wanted.title.clone();
            match import(app, wanted).await {
                Ok(thread) => threads.push(thread),
                Err(error) => failed.push((title, error.message)),
            }
        }
        unfold(app, &threads);
        toasts.replace(toast, outcome(app, &threads, &failed));
    });
}

fn progress(done: usize, total: usize) -> String {
    if total == 1 {
        t!("Importing 1 session…", "Importation d’une session…").into()
    } else {
        let at = done + 1;
        tf!(
            "Importing session {at} of {total}…",
            "Importation de la session {at} sur {total}…"
        )
    }
}

/// Opens the lists that would hide what just came in.
fn unfold(app: App, threads: &[Thread]) {
    let settled = threads.iter().any(|thread| thread.settled_at.is_some());
    let hidden = |filter: &BTreeSet<ProjectId>| {
        !filter.is_empty()
            && threads
                .iter()
                .any(|thread| !filter.contains(&thread.project_id))
    };
    app.prefs.update(|prefs| {
        if settled {
            prefs.shelves_open.insert(Shelf::Settled);
        }
        for thread in threads {
            prefs.collapsed.remove(&thread.project_id);
        }
        if hidden(&prefs.project_filter) {
            prefs.project_filter.clear();
        }
    });
}

/// Brings the row of a thread into view, wherever the user went meanwhile.
fn show(app: App, thread: &ThreadId) {
    app.prefs.update(|prefs| {
        prefs.sidebar_open = true;
        prefs.shelves_open.insert(Shelf::Settled);
    });
    app.sidebar.query.set(String::new());
    app.ui.nav_open.set(true);
    let selector = format!(".thread-link[data-thread='{thread}']");
    request_animation_frame(move || {
        if let Ok(Some(row)) = document().query_selector(&selector) {
            row.scroll_into_view();
            crate::ui::refocus(row.dyn_ref::<web_sys::HtmlElement>());
        }
    });
}

fn outcome(app: App, threads: &[Thread], failed: &[(String, String)]) -> Toast {
    let (title, text) = outcome_words(threads.len(), failed);
    let toast = match (threads.len(), failed.len()) {
        (_, 0) => Toast::success(title),
        (0, _) => Toast::error(title),
        _ => Toast::warning(title).stay(),
    };
    let settled = threads.iter().filter(|thread| thread.settled_at.is_some());
    let toast = match text.or_else(|| place_words(threads.len(), settled.count())) {
        Some(text) => toast.text(text),
        None => toast,
    };
    match threads {
        [] => toast,
        [one] => {
            let to = Route::Thread(one.id.clone());
            toast.action(common::OPEN.get(), move || app.router.go(to.clone()))
        }
        [newest, ..] => {
            let newest = newest.id.clone();
            toast.action(t!("Show", "Afficher"), move || show(app, &newest))
        }
    }
}

/// Where to look for what does not show at the top of the sidebar.
fn place_words(all: usize, settled: usize) -> Option<String> {
    match settled {
        0 => None,
        n if n == all => Some(
            t!(
                "In the sidebar, under Settled.",
                "Dans la barre latérale, sous Classés."
            )
            .into(),
        ),
        1 => Some(
            t!(
                "In the sidebar, the older one under Settled.",
                "Dans la barre latérale, la plus ancienne est sous Classés."
            )
            .into(),
        ),
        n => Some(tf!(
            "In the sidebar, the {n} older ones under Settled.",
            "Dans la barre latérale, les {n} plus anciennes sont sous Classés."
        )),
    }
}

fn outcome_words(done: usize, failed: &[(String, String)]) -> (String, Option<String>) {
    let title = match (done, failed.len()) {
        (done, 0) => {
            let sessions = count_of(done, Thing::Session);
            tf!("Imported {sessions}", "Importation réussie : {sessions}")
        }
        (0, _) => t!(
            "Could not import the sessions",
            "Impossible d’importer les sessions"
        )
        .into(),
        (done, missed) => {
            let total = done + missed;
            tf!(
                "Imported {done} of {total} sessions",
                "Sessions importées : {done} sur {total}"
            )
        }
    };
    let mut lines: Vec<String> = failed
        .iter()
        .take(TOLD)
        .map(|(name, why)| format!("{name}: {why}"))
        .collect();
    if failed.len() > TOLD {
        let more = failed.len() - TOLD;
        lines.push(plural!(
            more,
            ["And {more} more.", "And {more} more."],
            ["Et {more} autre.", "Et {more} autres."]
        ));
    }
    (title, (!lines.is_empty()).then(|| lines.join("\n")))
}

/// What was said lately in `projects`, newest first.
fn recent(folders: &[SessionFolder], projects: &BTreeSet<ProjectId>, now: Millis) -> Vec<Wanted> {
    let theirs = folders.iter().filter(|folder| {
        let project = folder.project_id.as_ref();
        project.is_some_and(|project| projects.contains(project))
    });
    let sessions = theirs
        .flat_map(|folder| &folder.sessions)
        .filter(|session| is_wanted(session))
        .filter(|session| now.saturating_sub(session.last_active) <= RECENT_MS);
    newest_first(sessions, None)
}

/// Brings in the recent sessions of projects that were just added.
pub fn bring_in_recent(app: App, projects: BTreeSet<ProjectId>) {
    offer::remember(app, projects.iter().cloned());
    spawn_local(async move {
        match app.net.call(SessionsList {}).await {
            Ok(list) => {
                let now = app.clock.now.get_untracked();
                bring_in(app, recent(&list.folders, &projects, now));
            }
            Err(error) => {
                let toast = Toast::error(t!(
                    "Could not read the past sessions",
                    "Impossible de lire les sessions passées"
                ))
                .text(error.message);
                app.ui.toasts.show(toast);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::pick::tests::{folder, session};
    use super::*;

    const NOW: Millis = RECENT_MS * 3;

    #[test]
    fn only_recent_sessions_of_the_added_projects_come_along() {
        let at = |id: &str, last_active| {
            let mut session = session(id, id);
            session.last_active = last_active;
            session
        };
        let mut here = at("here", NOW);
        here.thread_id = Some("t".into());
        let folders = [
            folder(
                "/a",
                Some("a"),
                vec![
                    at("edge", NOW - RECENT_MS),
                    at("old", NOW - RECENT_MS - 1),
                    here,
                ],
            ),
            folder("/b", Some("b"), vec![at("new", NOW)]),
            folder("/c", Some("c"), vec![at("not-added", NOW)]),
            folder("/d", None, vec![at("no-project", NOW)]),
        ];
        let added = ["a", "b"].map(ProjectId::from).into();
        let titles: Vec<_> = recent(&folders, &added, NOW)
            .into_iter()
            .map(|wanted| wanted.title)
            .collect();
        assert_eq!(titles, ["new", "edge"]);
        assert!(recent(&[], &added, NOW).is_empty());
    }

    #[test]
    fn the_outcome_names_what_failed_and_stops_at_a_few() {
        let failed = |n: usize| vec![("Title".to_owned(), "Gone.".to_owned()); n];
        assert_eq!(outcome_words(1, &[]), ("Imported 1 session".into(), None));
        assert_eq!(
            outcome_words(2, &failed(1)),
            (
                "Imported 2 of 3 sessions".into(),
                Some("Title: Gone.".into())
            )
        );
        let (title, text) = outcome_words(0, &failed(TOLD));
        assert_eq!(title, "Could not import the sessions");
        assert!(!text.unwrap_or_default().contains("more"));
        let (_, text) = outcome_words(0, &failed(TOLD + 1));
        assert!(text.unwrap_or_default().ends_with("And 1 more."));
    }

    #[test]
    fn the_outcome_says_which_ones_are_put_aside() {
        assert_eq!(place_words(3, 0), None);
        assert_eq!(place_words(0, 0), None);
        let words = |all, settled| place_words(all, settled).unwrap_or_default();
        assert_eq!(words(1, 1), "In the sidebar, under Settled.");
        assert_eq!(words(2, 1), "In the sidebar, the older one under Settled.");
        assert_eq!(
            words(9, 7),
            "In the sidebar, the 7 older ones under Settled."
        );
    }

    #[test]
    fn progress_counts_from_one() {
        assert_eq!(progress(0, 1), "Importing 1 session…");
        assert_eq!(progress(0, 3), "Importing session 1 of 3…");
        assert_eq!(progress(2, 3), "Importing session 3 of 3…");
    }
}
