//! Runs threads: one actor per active thread, reached through [`Engine`].

use crate::Shared;
use rustycrew_proto::{rpc::*, *};

pub type Reply<T> = Result<T, RpcError>;

pub struct Engine {}

/// Options of a thread started by the server itself (MCP, schedules).
#[derive(Clone, Debug)]
pub struct NewThread {
    pub project_id: ProjectId,
    pub config: RunConfig,
    pub workspace: WorkspaceKind,
    pub base_branch: Option<String>,
    pub title: Option<String>,
    pub origin: Option<ThreadOrigin>,
    pub message: Option<MessageInput>,
}

#[allow(unused_variables, clippy::todo)]
impl Engine {
    pub fn new() -> Self {
        todo!()
    }
    /// Recovers from the previous run, then starts housekeeping (idle sessions, auto-settle, uploads).
    pub async fn start(app: &Shared) -> anyhow::Result<()> {
        todo!()
    }
    /// Interrupts turns and ends every agent process. Used on Ctrl+C and SIGTERM.
    pub async fn shutdown(&self, app: &Shared) {
        todo!()
    }

    pub async fn create(&self, app: &Shared, new: NewThread) -> Reply<Thread> {
        todo!()
    }
    pub async fn update(&self, app: &Shared, id: &ThreadId, patch: ThreadPatch) -> Reply<Thread> {
        todo!()
    }
    pub async fn delete(&self, app: &Shared, id: &ThreadId, delete_worktree: bool) -> Reply<()> {
        todo!()
    }
    pub async fn fork(&self, app: &Shared, id: &ThreadId, turn: &TurnId) -> Reply<Thread> {
        todo!()
    }
    /// Snapshot taken under the thread's gate.
    pub async fn view(
        &self,
        app: &Shared,
        id: &ThreadId,
        subscriber: Option<crate::hub::ClientId>,
    ) -> Reply<ThreadView> {
        todo!()
    }

    pub async fn send(
        &self,
        app: &Shared,
        id: &ThreadId,
        client_key: &str,
        message: MessageInput,
        delivery: Delivery,
    ) -> Reply<()> {
        todo!()
    }
    pub async fn interrupt(&self, app: &Shared, id: &ThreadId) -> Reply<()> {
        todo!()
    }
    pub async fn respond(
        &self,
        app: &Shared,
        id: &ThreadId,
        request: &RequestId,
        answer: RequestAnswer,
    ) -> Reply<()> {
        todo!()
    }
    pub async fn queue_edit(
        &self,
        app: &Shared,
        id: &ThreadId,
        queued: &QueuedId,
        text: String,
    ) -> Reply<()> {
        todo!()
    }
    pub async fn queue_remove(&self, app: &Shared, id: &ThreadId, queued: &QueuedId) -> Reply<()> {
        todo!()
    }
    pub async fn queue_send_now(
        &self,
        app: &Shared,
        id: &ThreadId,
        queued: &QueuedId,
    ) -> Reply<()> {
        todo!()
    }
    pub async fn queue_resume(&self, app: &Shared, id: &ThreadId) -> Reply<()> {
        todo!()
    }
    pub async fn revert(
        &self,
        app: &Shared,
        id: &ThreadId,
        turn: &TurnId,
        restore_files: bool,
    ) -> Reply<()> {
        todo!()
    }
    pub async fn restart_session(&self, app: &Shared, id: &ThreadId) -> Reply<()> {
        todo!()
    }

    /// Saves and publishes a change made to a thread outside a turn (branch switched, pull request found).
    pub async fn touch(
        &self,
        app: &Shared,
        id: &ThreadId,
        change: impl FnOnce(&mut Thread) + Send,
    ) -> Reply<Thread> {
        todo!()
    }
    /// Resolves once the thread is idle, failed or waiting for the user.
    pub async fn wait_settled(
        &self,
        app: &Shared,
        id: &ThreadId,
        timeout: std::time::Duration,
    ) -> Reply<Thread> {
        todo!()
    }

    /// Asks the configured writer agent for a short text, outside any thread. `Ok(None)` when no writer is set.
    pub async fn write_text(
        &self,
        app: &Shared,
        cwd: &std::path::Path,
        prompt: &str,
    ) -> Reply<Option<String>> {
        todo!()
    }

    /// The two checkpoints around a turn: `(before, after)`.
    pub fn checkpoint_names(turn: &TurnId) -> (String, String) {
        todo!()
    }
}
