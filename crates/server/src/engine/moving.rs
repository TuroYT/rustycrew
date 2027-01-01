//! Taking a thread to another project, or making one of the folder it works in.

use super::{Engine, Reply, actor::Actor, conflict, invalid, workspace};
use crate::api::existing_project;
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
        let project = existing_project(app, project).await?;
        if project.scratch {
            return invalid("Choose a project to move this thread to.");
        }
        let workspace = workspace::plan(&project, WorkspaceKind::Local, None).await?;
        self.refuse_if_side_works(app, id).await?;
        let moved = self
            .ask(app, id, move |actor| {
                Box::pin(actor.move_to(project.id, workspace))
            })
            .await?;
        self.move_sides(app, &moved).await;
        Ok(moved)
    }

    /// Fails while the thread is at work.
    pub(crate) async fn may_move(&self, app: &Shared, id: &ThreadId) -> Reply<()> {
        self.refuse_if_side_works(app, id).await?;
        self.ask(app, id, |actor| {
            Box::pin(async { actor.refuse_if_immovable() })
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
        let adopted = self
            .ask(app, id, move |actor| Box::pin(actor.adopt(project)))
            .await?;
        self.move_sides(app, &adopted).await;
        Ok(adopted)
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

    fn refuse_if_immovable(&self) -> Reply<()> {
        if self.thread.is_side() {
            return invalid("A side conversation stays with its main thread. Move that one.");
        }
        self.refuse_if_working()
    }

    /// Goes where the main thread of this side conversation went.
    pub(super) async fn follow(&mut self, project: ProjectId, place: Workspace) -> Reply<Thread> {
        self.refuse_if_deleting()?;
        if self.thread.workspace.path == place.path {
            self.thread.project_id = project;
            self.thread.workspace = place;
            self.save_alone().await?;
            return Ok(self.thread.clone());
        }
        self.go_to(project, place).await
    }

    async fn move_to(&mut self, project: ProjectId, workspace: Workspace) -> Reply<Thread> {
        self.refuse_if_immovable()?;
        let thread = &self.thread;
        if thread.project_id == project && thread.workspace.path == workspace.path {
            return conflict("This thread already works in this project.");
        }
        self.go_to(project, workspace).await
    }

    async fn go_to(&mut self, project: ProjectId, workspace: Workspace) -> Reply<Thread> {
        // Agents keep their conversations by folder: the next turn tells them this one again.
        self.retire().await;
        let forgotten = self.app.store.session_set(&self.id, None).await;
        forgotten.map_err(internal)?;
        self.app.engine.forget_fork(&self.id);
        self.thread.project_id = project;
        self.thread.workspace = workspace;
        self.save_alone().await?;
        Ok(self.thread.clone())
    }

    async fn adopt(&mut self, project: ProjectId) -> Reply<Thread> {
        self.refuse_if_immovable()?;
        self.thread.project_id = project;
        self.save_alone().await?;
        Ok(self.thread.clone())
    }
}
