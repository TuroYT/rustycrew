//! Taking a thread to another project, or making one of the folder it works in.

use super::{Engine, Reply, actor::Actor, conflict, invalid, not_found, workspace};
use crate::{Shared, util::internal};
use rustycrew_proto::*;

impl Engine {
    /// The thread goes on in the folder of the project. Its files stay where they are.
    pub async fn move_thread(
        &self,
        app: &Shared,
        id: &ThreadId,
        project: &ProjectId,
    ) -> Reply<Thread> {
        let found = app.store.project(project).await.map_err(internal)?;
        let Some(project) = found else {
            return not_found("This project no longer exists.");
        };
        if project.scratch {
            return invalid("Choose a project to move this thread to.");
        }
        let workspace = workspace::plan(&project, WorkspaceKind::Local, None).await?;
        self.ask(app, id, move |actor| {
            Box::pin(actor.move_to(project.id, workspace))
        })
        .await
    }

    /// Fails while the thread is at work.
    pub(crate) async fn may_move(&self, app: &Shared, id: &ThreadId) -> Reply<()> {
        self.ask(app, id, |actor| {
            Box::pin(async { actor.refuse_if_working() })
        })
        .await
    }

    /// The thread belongs to `project` from now on, which has the folder it works in.
    pub(crate) async fn adopt(
        &self,
        app: &Shared,
        id: &ThreadId,
        project: ProjectId,
    ) -> Reply<Thread> {
        self.ask(app, id, move |actor| Box::pin(actor.adopt(project)))
            .await
    }
}

impl Actor {
    fn refuse_if_working(&self) -> Reply<()> {
        self.available()?;
        if self.open.is_some() || self.job.is_some() {
            return conflict("Stop the current turn to move this thread.");
        }
        Ok(())
    }

    async fn move_to(&mut self, project: ProjectId, workspace: Workspace) -> Reply<Thread> {
        self.refuse_if_working()?;
        let thread = &self.thread;
        if thread.project_id == project && thread.workspace.path == workspace.path {
            return conflict("This thread already works in this project.");
        }
        // Agents keep their conversations by folder: the next turn tells them this one again.
        self.retire().await?;
        let forgotten = self.app.store.session_set(&self.id, None).await;
        forgotten.map_err(internal)?;
        self.app.engine.forget_fork(&self.id);
        self.thread.project_id = project;
        self.thread.workspace = workspace;
        self.save_alone().await?;
        Ok(self.thread.clone())
    }

    async fn adopt(&mut self, project: ProjectId) -> Reply<Thread> {
        self.refuse_if_working()?;
        self.thread.project_id = project;
        self.save_alone().await?;
        Ok(self.thread.clone())
    }
}
