//! Where a thread works, and whether anything is working there.

use super::{Reply, conflict, invalid, not_found, paths};
use crate::{Shared, util::internal};
use rustycrew_git::Repo;
use rustycrew_proto::*;
use std::path::{Path, PathBuf};

/// A thread, its project and the real folder of its workspace.
pub struct Located {
    pub thread: Thread,
    pub project: Project,
    /// Canonical.
    pub root: PathBuf,
}

impl Located {
    /// The worktree of this thread is created with its first message. Until then its
    /// path is the project's own folder, which nothing here may change.
    pub fn pending_worktree(&self) -> bool {
        is_pending(&self.thread.workspace, &self.project)
    }

    pub fn path(&self) -> &str {
        &self.thread.workspace.path
    }

    pub fn refuse_if_pending(&self) -> Reply<()> {
        if self.pending_worktree() {
            return Err(conflict(
                "This thread has no worktree yet. It is created with the first message.",
            ));
        }
        Ok(())
    }

    /// The branch changes are compared with: the one the work started from, else the project's.
    pub async fn base_branch(&self, repo: &Repo) -> Reply<String> {
        let known = self
            .thread
            .workspace
            .base_branch
            .clone()
            .or_else(|| self.project.default_branch.clone());
        if let Some(branch) = known {
            return Ok(branch);
        }
        match repo.default_branch().await {
            Ok(Some(branch)) => Ok(branch),
            Ok(None) => Err(invalid(
                "The branch this work started from is unknown. Set the default branch of the project.",
            )),
            Err(error) => Err(super::git_error(error)),
        }
    }
}

pub fn is_pending(workspace: &Workspace, project: &Project) -> bool {
    workspace.kind == WorkspaceKind::Worktree
        && workspace.branch.is_none()
        && workspace.path == project.path
}

pub async fn locate(app: &Shared, id: &ThreadId) -> Reply<Located> {
    let thread = app.store.thread(id).await.map_err(internal)?;
    let Some(thread) = thread else {
        return Err(not_found("This thread no longer exists."));
    };
    let project = app
        .store
        .project(&thread.project_id)
        .await
        .map_err(internal)?;
    let Some(project) = project else {
        return Err(not_found("The project of this thread no longer exists."));
    };
    let root = canonical_folder(&thread.workspace.path).await?;
    Ok(Located {
        thread,
        project,
        root,
    })
}

/// The folder of a project or workspace, resolved. Says so when it is gone.
pub async fn canonical_folder(path: &str) -> Reply<PathBuf> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let root = paths::canonical(Path::new(&path))?;
        if root.is_dir() {
            Ok(root)
        } else {
            Err(invalid(format!("{path} is not a folder.")))
        }
    })
    .await
    .map_err(internal)?
}

/// `None` when the folder is not in a git working tree.
pub async fn repository(located: &Located) -> Reply<Option<Repo>> {
    Repo::discover(&located.root)
        .await
        .map_err(super::git_error)
}

/// The threads that work in this folder, archived ones left out.
pub async fn threads_at(app: &Shared, path: &str) -> Reply<Vec<Thread>> {
    let all = app.store.threads(false).await.map_err(internal)?;
    Ok(all
        .into_iter()
        .filter(|thread| thread.workspace.path == path)
        .collect())
}

/// Several threads can share one folder, so one of them working is enough to refuse.
pub async fn refuse_while_working(app: &Shared, located: &Located) -> Reply<()> {
    let sharing = threads_at(app, &located.thread.workspace.path).await?;
    match sharing.iter().find(|other| other.status.is_busy()) {
        None => Ok(()),
        Some(other) => Err(conflict(format!(
            "The agent is working in this folder (“{}”). Wait for it to finish, or stop it, then try again.",
            other.title
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(path: &str) -> Project {
        Project {
            id: "p".into(),
            name: "p".into(),
            path: path.into(),
            is_git: true,
            default_branch: None,
            missing: false,
            position: 0,
            pinned: false,
            created_at: 0,
            default_config: None,
            default_workspace: None,
            actions: Vec::new(),
            scratch: false,
            agent_browser: None,
        }
    }

    fn workspace(kind: WorkspaceKind, path: &str, branch: Option<&str>) -> Workspace {
        Workspace {
            kind,
            path: path.into(),
            branch: branch.map(Into::into),
            base_branch: None,
            borrowed: false,
        }
    }

    #[test]
    fn a_worktree_that_was_not_made_yet_is_pending() {
        let project = project("/work/app");
        let pending = workspace(WorkspaceKind::Worktree, "/work/app", None);
        assert!(is_pending(&pending, &project));
        let made = workspace(WorkspaceKind::Worktree, "/data/wt/app/x", Some("crew/x"));
        assert!(!is_pending(&made, &project));
        // A local thread works in the project folder, and that is its place.
        let local = workspace(WorkspaceKind::Local, "/work/app", None);
        assert!(!is_pending(&local, &project));
        let detached = workspace(WorkspaceKind::Worktree, "/data/wt/app/x", None);
        assert!(!is_pending(&detached, &project));
    }
}
