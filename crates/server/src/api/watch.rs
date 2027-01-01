//! Keeps the pull requests of threads fresh while somebody looks.
//!
//! GitHub is asked about a folder at most every two minutes, and only while a client is
//! connected or its agent is to be woken, see [`wake`]. Pull requests that are merged or closed are final and never asked again.

use super::{gitwork, trust, wake, workspace};
use crate::util::lock;
use crate::{App, Shared, hub::ClientId};
use rustycrew_git::Repo;
use rustycrew_proto::*;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::time::Instant;

/// A folder is asked about again after this long, at the earliest.
const MIN_INTERVAL: Duration = Duration::from_secs(120);
/// How often the watcher looks at what is due.
const TICK: Duration = Duration::from_secs(20);
/// Folders asked per look, so that one slow `gh` cannot hold up the others for long.
const PER_TICK: usize = 4;
/// Threads untouched for longer than this are not watched.
const STALE_AFTER_MS: Millis = 14 * 24 * 60 * 60 * 1000;

/// Clients that called us, to find out later whether any is still connected.
static SEEN: Mutex<Vec<ClientId>> = Mutex::new(Vec::new());

/// Remembers a client that makes calls. The hub knows who is still connected.
pub fn seen(client: ClientId) {
    let mut seen = lock(&SEEN);
    if !seen.contains(&client) {
        seen.push(client);
    }
}

/// Whether some client that called us is still connected. Forgets those that left.
pub(super) fn somebody_looks(app: &App) -> bool {
    let mut seen = lock(&SEEN);
    seen.retain(|client| app.hub.waiting(*client).is_some());
    !seen.is_empty()
}

/// Called once by the scheduler's start. Holds nothing of the server between two looks.
pub fn watch_pull_requests(app: &Shared) {
    tokio::spawn(run(Arc::downgrade(app)));
}

async fn run(app: Weak<App>) {
    let mut asked: HashMap<String, Instant> = HashMap::new();
    let mut listened: HashMap<String, Instant> = HashMap::new();
    loop {
        tokio::time::sleep(TICK).await;
        let Some(app) = app.upgrade() else { return };
        look(&app, &mut asked).await;
        wake::look(&app, &mut listened).await;
    }
}

/// One pass: the folders whose pull request may still change and that were not asked
/// about lately, the ones asked about longest ago first.
async fn look(app: &Shared, asked: &mut HashMap<String, Instant>) {
    let is_seen = somebody_looks(app);
    let Ok(settings) = app.store.settings().await else {
        return;
    };
    let Ok(threads) = app.store.threads(false).await else {
        return;
    };
    let Ok(projects) = app.store.projects().await else {
        return;
    };
    let projects: HashMap<_, _> = projects.into_iter().map(|p| (p.id.clone(), p)).collect();
    let now = crate::util::now();
    let mut folders: HashMap<&str, (&Project, bool)> = HashMap::new();
    for thread in &threads {
        let Some(project) = projects.get(&thread.project_id).filter(|p| p.is_git) else {
            continue;
        };
        let state = thread.pull_request.as_ref().map(|pr| pr.state);
        let final_state = matches!(state, Some(PrState::Merged | PrState::Closed));
        let stale = now - thread.last_activity_at > STALE_AFTER_MS;
        let watched = (is_seen || thread.watches_pull_request(&settings))
            && !final_state
            && !stale
            && thread.settled_at.is_none()
            && !workspace::is_pending(&thread.workspace, project)
            && trust::check_borrowed(&thread.workspace, project).is_ok();
        // One thread that can still change is enough to ask about the folder.
        let entry = folders
            .entry(&thread.workspace.path)
            .or_insert((project, false));
        entry.1 |= watched;
    }
    let live: HashSet<&str> = folders.keys().copied().collect();
    asked.retain(|path, _| live.contains(path.as_str()));
    let mut due: Vec<(&str, &Project)> = folders
        .into_iter()
        .filter(|(_, (_, watched))| *watched)
        .filter(|(path, _)| {
            asked
                .get(*path)
                .is_none_or(|at| at.elapsed() >= MIN_INTERVAL)
        })
        .map(|(path, (project, _))| (path, project))
        .collect();
    due.sort_by_key(|(path, _)| asked.get(*path).copied());
    for (path, project) in due.into_iter().take(PER_TICK) {
        asked.insert(path.to_owned(), Instant::now());
        refresh(app, path, project).await;
    }
}

async fn refresh(app: &Shared, path: &str, project: &Project) {
    let repo = match Repo::discover(Path::new(path)).await {
        Ok(Some(repo)) => repo,
        Ok(None) => return,
        Err(error) => {
            tracing::debug!("cannot look at the repository of {path}: {error}");
            return;
        }
    };
    match repo.pull_request().await {
        Ok(found) => gitwork::update_threads(app, path, project, None, Some(found)).await,
        // `gh` missing or signed out: the pull request is unknown, not gone.
        Err(error) => tracing::debug!("pull request of {path} not read: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_is_remembered_once() {
        let client = ClientId(9_000_001);
        seen(client);
        seen(client);
        let count = lock(&SEEN).iter().filter(|known| **known == client).count();
        assert_eq!(count, 1);
    }
}
