//! Making threads of sessions, one after the other, while the user does something else.

use super::pick::{count_of, is_wanted};
use crate::app::App;
use crate::router::Route;
use crate::ui::Toast;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{SessionImport, SessionsList};
use rustycrew_proto::{Millis, ProjectId, RpcError, SessionFolder, ThreadId};
use std::collections::BTreeSet;

/// What "recent" means where nobody chooses session by session.
pub const RECENT_MS: Millis = 30 * 24 * 60 * 60 * 1000;
/// Errors told in full. The others only count.
const TOLD: usize = 5;

/// A session to import, and its title for when that fails.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub call: SessionImport,
    pub title: String,
}

/// Imports one session and opens it.
pub async fn open_one(app: App, wanted: Wanted) -> Result<(), RpcError> {
    let thread = app.net.call(wanted.call).await?;
    let to = Route::Thread(thread.id.clone());
    app.shell.put_thread(thread);
    app.router.go(to);
    Ok(())
}

/// Imports several. A toast tells how far it is, then what came of it.
pub fn bring_in(app: App, all: Vec<Wanted>) {
    if all.is_empty() {
        return;
    }
    let toasts = app.ui.toasts;
    let total = all.len();
    let toast = toasts.show(Toast::loading(progress(0, total)));
    spawn_local(async move {
        let mut threads = Vec::new();
        let mut failed = Vec::new();
        for (done, wanted) in all.into_iter().enumerate() {
            toasts.replace(toast, Toast::loading(progress(done, total)));
            match app.net.call(wanted.call).await {
                Ok(thread) => {
                    threads.push(thread.id.clone());
                    app.shell.put_thread(thread);
                }
                Err(error) => failed.push((wanted.title, error.message)),
            }
        }
        toasts.replace(toast, outcome(app, &threads, &failed));
    });
}

fn progress(done: usize, total: usize) -> String {
    if total == 1 {
        "Importing 1 session…".into()
    } else {
        format!("Importing session {} of {total}…", done + 1)
    }
}

fn outcome(app: App, threads: &[ThreadId], failed: &[(String, String)]) -> Toast {
    let (title, text) = outcome_words(threads.len(), failed);
    let toast = match (threads.len(), failed.len()) {
        (_, 0) => Toast::success(title),
        (0, _) => Toast::error(title),
        _ => Toast::warning(title).stay(),
    };
    let toast = match text {
        Some(text) => toast.text(text),
        // They do not push away what is being worked on.
        None => toast.text("In the sidebar, under Settled."),
    };
    match threads.first() {
        Some(first) => {
            let to = Route::Thread(first.clone());
            let label = if threads.len() == 1 {
                "Open"
            } else {
                "Open the newest"
            };
            toast.action(label, move || app.router.go(to.clone()))
        }
        None => toast,
    }
}

fn outcome_words(done: usize, failed: &[(String, String)]) -> (String, Option<String>) {
    let title = match (done, failed.len()) {
        (done, 0) => format!("Imported {}", count_of(done, "session")),
        (0, _) => "Could not import the sessions".into(),
        (done, missed) => format!("Imported {done} of {} sessions", done + missed),
    };
    let mut lines: Vec<String> = failed
        .iter()
        .take(TOLD)
        .map(|(name, why)| format!("{name}: {why}"))
        .collect();
    if failed.len() > TOLD {
        lines.push(format!("And {} more.", failed.len() - TOLD));
    }
    (title, (!lines.is_empty()).then(|| lines.join("\n")))
}

/// What was said lately in `projects`, newest first.
fn recent(folders: &[SessionFolder], projects: &BTreeSet<ProjectId>, now: Millis) -> Vec<Wanted> {
    let theirs = folders.iter().filter(|folder| {
        let project = folder.project_id.as_ref();
        project.is_some_and(|project| projects.contains(project))
    });
    let mut sessions: Vec<_> = theirs
        .flat_map(|folder| &folder.sessions)
        .filter(|session| is_wanted(session))
        .filter(|session| now.saturating_sub(session.last_active) <= RECENT_MS)
        .collect();
    sessions.sort_by_key(|session| std::cmp::Reverse(session.last_active));
    sessions
        .into_iter()
        .map(|session| Wanted {
            call: SessionImport {
                agent: session.agent.clone(),
                id: session.id.clone(),
                project_id: None,
            },
            title: session.title.clone(),
        })
        .collect()
}

/// Brings in the recent sessions of projects that were just added.
pub fn bring_in_recent(app: App, projects: BTreeSet<ProjectId>) {
    spawn_local(async move {
        match app.net.call(SessionsList {}).await {
            Ok(list) => {
                let now = app.clock.now.get_untracked();
                bring_in(app, recent(&list.folders, &projects, now));
            }
            Err(error) => {
                let toast = Toast::error("Could not read the past sessions").text(error.message);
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
    fn progress_counts_from_one() {
        assert_eq!(progress(0, 1), "Importing 1 session…");
        assert_eq!(progress(0, 3), "Importing session 1 of 3…");
        assert_eq!(progress(2, 3), "Importing session 3 of 3…");
    }
}
