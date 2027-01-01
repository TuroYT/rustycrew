//! A thread that starts on the pull request of somebody.

use super::{Engine, NewThread, Reply, git_failed, invalid, workspace};
use crate::{
    Shared,
    api::existing_project,
    util::{first_chars, internal},
};
use rustycrew_git::Repo;
use rustycrew_proto::*;
use std::path::Path;

const TITLE_CHARS: usize = 80;

impl Engine {
    /// A thread in a new worktree on the branch of a pull request, without a first message.
    /// The setup commands of the project are left out: they would run what its author wrote
    /// before anybody here has read it.
    pub async fn create_for_pull_request(
        &self,
        app: &Shared,
        project: &ProjectId,
        number: u64,
    ) -> Reply<Thread> {
        let project = existing_project(app, project).await?;
        let settings = app.store.settings().await.map_err(internal)?;
        let repo = match Repo::discover(Path::new(&project.path)).await {
            Ok(Some(repo)) => repo,
            Ok(None) => return invalid(format!("{} is not a git repository.", project.name)),
            Err(error) => return git_failed(error),
        };
        let seen = repo
            .pull_request_numbered(number)
            .await
            .or_else(git_failed)?;
        let config = project.default_config.clone();
        let new = NewThread {
            project_id: project.id.clone(),
            config: config.unwrap_or_else(|| settings.default_config.clone()),
            workspace: WorkspaceKind::Worktree,
            base_branch: None,
            title: Some(format!(
                "#{number} {}",
                first_chars(&seen.title, TITLE_CHARS)
            )),
            origin: None,
            message: None,
        };
        let place = Workspace {
            kind: WorkspaceKind::Worktree,
            path: project.path.clone(),
            branch: None,
            base_branch: Some(seen.base.clone()),
            borrowed: false,
        };
        // First, as it may refuse the agent.
        let mut draft = self.draft(app, new, Some(place)).await?;
        let worktree = self
            .worktree_for(app, &project, &settings, &repo, number)
            .await?;
        let path = worktree.root().to_string_lossy().into_owned();
        draft.thread.workspace.branch = worktree.current_branch().await.or_else(git_failed)?;
        draft.thread.workspace.path = path;
        draft.thread.pull_request = Some(seen);
        if let Err(error) = app.store.thread_save(&draft.thread).await {
            if let Err(left) = repo.worktree_remove(worktree.root(), true).await {
                tracing::warn!("could not remove the worktree of a lost thread: {left}");
            }
            return Err(internal(error));
        }
        self.begin(app, draft).await
    }

    async fn worktree_for(
        &self,
        app: &Shared,
        project: &Project,
        settings: &Settings,
        repo: &Repo,
        number: u64,
    ) -> Reply<Repo> {
        let root = workspace::worktree_root(settings, app.config.worktrees()).or_else(invalid)?;
        let folder = root.join(rustycrew_git::slug(&project.name));
        if let Err(error) = tokio::fs::create_dir_all(&folder).await {
            let folder = folder.display();
            return invalid(format!("Cannot create the folder {folder}: {error}"));
        }
        // Two clicks must not choose the same free name.
        let lock = self.worktrees.get(&project.path);
        let _alone = lock.lock().await;
        let path = workspace::free_folder(&folder, &format!("pr-{number}"));
        let Some(path) = path else {
            return invalid("Too many worktrees of this pull request. Remove some and try again.");
        };
        repo.pull_request_worktree(&path, number)
            .await
            .or_else(git_failed)
    }
}
