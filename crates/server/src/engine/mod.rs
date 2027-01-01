//! Runs threads: one actor per active thread, reached through [`Engine`].

mod actor;
mod alarm;
mod checkpoint;
mod crew;
mod events;
mod fork;
mod housekeeping;
pub(crate) mod import;
pub(crate) mod limits;
mod message;
mod moving;
mod organize;
mod queue;
mod recovery;
mod resume;
mod review;
mod secrets;
mod session;
mod setup;
mod side;
mod timeline;
mod transcript;
mod turn;
mod unsaved;
mod workspace;
mod writer;

#[cfg(test)]
mod tests;

use crate::api::{NO_THREAD, existing_project, existing_thread};
use crate::util::lock;
use crate::{
    Shared,
    config::Running,
    hub::ClientId,
    util::{internal, new_id, now},
};
use actor::Actor;
use checkpoint::Revert;
use futures_util::future::{BoxFuture, join_all};
use queue::Sender;
use rustycrew_agents::capabilities;
use rustycrew_git::GitError;
use rustycrew_platform::group::Group;
use rustycrew_proto::{rpc::*, *};
pub use secrets::Outcome as SecretOutcome;
use session::ForkPoint;
use std::{
    collections::HashMap,
    fmt::Display,
    path::Path,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    sync::{Mutex as AsyncMutex, Notify, OwnedRwLockWriteGuard, RwLock, mpsc, oneshot},
    time::{Instant, timeout, timeout_at},
};

/// After this many refusals in a row, a conversation is given up for a new one.
const REFUSALS: u32 = 2;
/// Items in the first page of a thread.
const PAGE: u32 = 200;

pub type Reply<T> = Result<T, RpcError>;

/// Work for an actor. It runs alone: nothing else changes the thread meanwhile.
type Op = Box<dyn for<'a> FnOnce(&'a mut Actor) -> BoxFuture<'a, ()> + Send>;

pub struct Engine {
    actors: Mutex<Actors>,
    timing: Timing,
    /// Woken whenever a thread was saved.
    changed: Notify,
    /// Rung when a thread was snoozed, or waits for a usage limit.
    alarm: Arc<Notify>,
    /// Held while threads are put in order.
    ordering: AsyncMutex<()>,
    /// Turns share their folder, a restore needs it alone. By path.
    folders: Keyed<RwLock<()>>,
    /// Process groups of setup commands, which may leave servers running. By folder.
    leftovers: Mutex<HashMap<String, Vec<Group>>>,
    /// Held while a name is chosen and its worktree created. By project path.
    worktrees: Keyed<AsyncMutex<()>>,
    /// Forked threads that may still branch the native conversation of their source.
    forks: Mutex<HashMap<ThreadId, ForkPoint>>,
    /// How many times in a row an agent refused to continue the conversation of a thread.
    refusals: Mutex<HashMap<ThreadId, u32>>,
}

#[derive(Default)]
struct Actors {
    mailboxes: HashMap<ThreadId, mpsc::UnboundedSender<Op>>,
    stopped: bool,
}

/// A folder no turn works in.
pub type FolderAlone = OwnedRwLockWriteGuard<()>;

/// Shorter in tests.
#[derive(Clone, Copy, Debug)]
struct Timing {
    /// How long an agent may take to stop before its process is killed.
    stop_grace: Duration,
    /// How long a silent thread keeps its agent.
    idle: Duration,
    /// The same while something it started still runs in the background.
    background: Duration,
    /// How long a command left running counts as work before anybody looks whether it is a
    /// server.
    command_working: Duration,
    /// How long until the next look at one that is not.
    look_again: Duration,
    /// Whether what prints to a file waits for connections, if that can be told.
    listens: fn(&std::path::Path) -> Option<bool>,
    /// How long a thread still counts as at work once the last background task ended: the
    /// agent starts a turn about it.
    handover: Duration,
    /// How long streamed text may be missing from the store.
    flush: Duration,
    /// How long git may take to finish its last work when the server stops.
    last_job: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            stop_grace: Duration::from_secs(10),
            idle: Duration::from_secs(15 * 60),
            background: Duration::from_secs(4 * 60 * 60),
            command_working: Duration::from_secs(10 * 60),
            look_again: Duration::from_secs(60),
            listens: rustycrew_platform::ports::listens_behind,
            handover: Duration::from_secs(8),
            flush: Duration::from_millis(500),
            last_job: Duration::from_secs(5),
        }
    }
}

/// One lock per name, for as long as somebody uses it.
#[derive(Default)]
struct Keyed<T>(Mutex<HashMap<String, Weak<T>>>);

impl<T: Default> Keyed<T> {
    fn get(&self, name: &str) -> Arc<T> {
        let mut locks = lock(&self.0);
        if let Some(lock) = locks.get(name).and_then(Weak::upgrade) {
            return lock;
        }
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::default();
        locks.insert(name.to_owned(), Arc::downgrade(&lock));
        lock
    }
}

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

/// A thread that is not saved yet.
struct Draft {
    thread: Thread,
    message: Option<QueuedMessage>,
    /// Its folder was made for it.
    own_folder: bool,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

/// Life of the engine.
impl Engine {
    pub fn new() -> Self {
        Self::with_timing(Timing::default())
    }

    fn with_timing(timing: Timing) -> Self {
        Self {
            actors: Mutex::default(),
            timing,
            changed: Notify::new(),
            alarm: Arc::default(),
            ordering: AsyncMutex::default(),
            folders: Keyed::default(),
            leftovers: Mutex::default(),
            worktrees: Keyed::default(),
            forks: Mutex::default(),
            refusals: Mutex::default(),
        }
    }

    /// Keeps turns out of a folder until the guard is dropped. `None` when one still holds
    /// it after `patience`.
    pub async fn folder_alone(&self, path: &str, patience: Duration) -> Option<FolderAlone> {
        let folder = self.folders.get(path).write_owned();
        timeout(patience, folder).await.ok()
    }

    /// Recovers from the previous run, then starts housekeeping (idle sessions, auto-settle, uploads).
    pub async fn start(app: &Shared) -> anyhow::Result<()> {
        // Before any thread goes on: two agents must not write the same conversation.
        // A server that stopped by itself ended its own.
        if Running::was_left(&app.config.home) {
            let orphans = rustycrew_agents::end_orphans(&app.config.owner());
            if orphans > 0 {
                tracing::info!("ended {orphans} processes left by a server that was killed");
            }
        }
        let recovery = app.store.recover(now()).await?;
        if !recovery.interrupted.is_empty() {
            tracing::info!(
                "{} threads were interrupted by the last stop",
                recovery.interrupted.len()
            );
        }
        resume::arm_restarts(app).await?;
        alarm::start(app).await;
        housekeeping::start(app);
        Ok(())
    }

    /// Interrupts turns and ends every agent process. Used on Ctrl+C and SIGTERM.
    pub async fn shutdown(&self, _app: &Shared) {
        let ended: Vec<_> = {
            let mut actors = lock(&self.actors);
            actors.stopped = true;
            let mailboxes = std::mem::take(&mut actors.mailboxes);
            mailboxes
                .into_values()
                .map(|mailbox| {
                    let (done, ended) = oneshot::channel::<()>();
                    // Fails when the actor is gone, which drops `done` too.
                    let _ = mailbox.send(Box::new(move |actor| {
                        Box::pin(async move {
                            actor.shut_down().await;
                            drop(done);
                        })
                    }));
                    ended
                })
                .collect()
        };
        join_all(ended).await;
    }

    /// Hands work to the thread's actor, which is started if needed.
    fn post(&self, app: &Shared, id: &ThreadId, op: Op) -> Reply<()> {
        let mut actors = lock(&self.actors);
        if actors.stopped {
            return conflict("The server is stopping.");
        }
        let op = match actors.mailboxes.get(id) {
            Some(mailbox) => match mailbox.send(op) {
                Ok(()) => return Ok(()),
                // It panicked. A new one starts from what is stored.
                Err(returned) => returned.0,
            },
            None => op,
        };
        let (sender, mailbox) = mpsc::unbounded_channel();
        let _ = sender.send(op);
        actors.mailboxes.insert(id.clone(), sender);
        tokio::spawn(Actor::run(app.clone(), id.clone(), mailbox));
        Ok(())
    }

    /// Runs `work` in the thread's actor and returns its result.
    async fn ask<T, F>(&self, app: &Shared, id: &ThreadId, work: F) -> Reply<T>
    where
        T: Send + 'static,
        F: for<'a> FnOnce(&'a mut Actor) -> BoxFuture<'a, Reply<T>> + Send + 'static,
    {
        let (reply, answer) = oneshot::channel();
        self.post(
            app,
            id,
            Box::new(move |actor| {
                Box::pin(async move {
                    let _ = reply.send(work(actor).await);
                })
            }),
        )?;
        self.answer(app, id, answer).await
    }

    async fn answer<T>(
        &self,
        app: &Shared,
        id: &ThreadId,
        answer: oneshot::Receiver<Reply<T>>,
    ) -> Reply<T> {
        if let Ok(answer) = answer.await {
            return answer;
        }
        match app.store.thread(id).await.map_err(internal)? {
            None => not_found(NO_THREAD),
            Some(_) if lock(&self.actors).stopped => conflict("The server is stopping."),
            Some(_) => Err(internal(format!("the actor of {id} ended during a call"))),
        }
    }

    fn remove(&self, id: &ThreadId) {
        lock(&self.actors).mailboxes.remove(id);
    }

    /// Lets go of an actor, unless a call is waiting for it.
    fn remove_if_unused(&self, id: &ThreadId, mailbox: &mpsc::UnboundedReceiver<Op>) -> bool {
        // Calls are posted under the same lock, so none can come in between.
        let mut actors = lock(&self.actors);
        let unused = mailbox.is_empty();
        if unused {
            actors.mailboxes.remove(id);
        }
        unused
    }

    fn fork_point(&self, thread: &ThreadId) -> Option<ForkPoint> {
        lock(&self.forks).get(thread).cloned()
    }

    fn forget_fork(&self, thread: &ThreadId) {
        lock(&self.forks).remove(thread);
    }

    /// Whether the conversation of the thread is to be given up after one more refusal.
    fn refused_too_often(&self, thread: &ThreadId) -> bool {
        let mut refusals = lock(&self.refusals);
        let count = refusals.entry(thread.clone()).or_default();
        *count += 1;
        *count >= REFUSALS
    }

    fn forget_refusals(&self, thread: &ThreadId) {
        lock(&self.refusals).remove(thread);
    }
}

/// Threads.
impl Engine {
    pub async fn create(&self, app: &Shared, new: NewThread) -> Reply<Thread> {
        let draft = self.draft(app, new, None).await?;
        app.store
            .thread_save(&draft.thread)
            .await
            .map_err(internal)?;
        self.begin(app, draft).await
    }

    /// Starts a thread in the worktree that `other` works in.
    pub async fn create_beside(
        &self,
        app: &Shared,
        other: &ThreadId,
        config: RunConfig,
        message: Option<MessageInput>,
    ) -> Reply<Thread> {
        let known = existing_thread(app, other).await?;
        let new = NewThread {
            project_id: known.project_id,
            config,
            workspace: known.workspace.kind,
            base_branch: None,
            title: None,
            origin: None,
            message,
        };
        let mut draft = self.draft(app, new, Some(known.workspace)).await?;
        let thread = draft.thread;
        draft.thread = self
            .ask(app, other, |actor| Box::pin(actor.share_worktree(thread)))
            .await?;
        self.begin(app, draft).await
    }

    /// `place` is where another thread already works, else it is planned.
    async fn draft(&self, app: &Shared, new: NewThread, place: Option<Workspace>) -> Reply<Draft> {
        let project = existing_project(app, &new.project_id).await?;
        let by_agent = new.origin.as_ref().filter(|o| o.thread_id.is_some());
        if by_agent.is_some_and(|origin| origin.kind != OriginKind::Fork) {
            self.check_plan(app, &new.config).await?;
        }
        let mut config = self.supported(app, new.config).await?;
        if let Some(limit) = self.parent_mode(app, new.origin.as_ref()).await? {
            config.mode = lower(config.mode, limit);
        }
        let title = match &new.title {
            Some(title) => actor::clean_title(title)?,
            None => writer::UNTITLED.into(),
        };
        let message = match new.message {
            Some(message) => Some(message::check(app, message).await?),
            None => None,
        };
        let id = new_id("thr").into();
        let own_folder = project.scratch && new.origin.is_none();
        let workspace = match place {
            Some(place) => place,
            None if project.scratch => {
                let handed = new.origin.as_ref();
                let handed = handed.filter(|origin| origin.kind != OriginKind::Schedule);
                let parent = handed.and_then(|origin| origin.thread_id.as_ref());
                let words = message.as_ref().map(|message| message.text.as_str());
                let about = words.filter(|_| new.title.is_none()).unwrap_or(&title);
                workspace::scratch(app, &project, parent, about, new.workspace).await?
            }
            None => workspace::plan(&project, new.workspace, new.base_branch).await?,
        };
        let mut thread = Thread::new(id, project.id, title, config, workspace, now());
        if new.origin.is_none() {
            thread.last_user_message_at = message.as_ref().map(|message| message.created_at);
        }
        thread.origin = new.origin;
        Ok(Draft {
            thread,
            message,
            own_folder,
        })
    }

    /// Sends the first message of a thread that was just saved, which goes if that fails.
    async fn begin(&self, app: &Shared, draft: Draft) -> Reply<Thread> {
        let Draft {
            thread,
            message,
            own_folder,
        } = draft;
        let Some(message) = message else {
            app.hub.shell(ShellChange::Thread {
                thread: thread.clone(),
            });
            return Ok(thread);
        };
        // Clients first hear about the thread when its turn starts.
        let sent = self
            .ask(app, &thread.id, move |actor| {
                Box::pin(async move {
                    actor.begin_turn(message).await?;
                    Ok(actor.thread.clone())
                })
            })
            .await;
        if sent.is_err() {
            let _ = app.store.thread_delete(&thread.id).await;
            self.remove(&thread.id);
            if own_folder {
                workspace::drop_scratch(Path::new(&thread.workspace.path));
            }
            app.hub.shell(ShellChange::ThreadRemoved { id: thread.id });
        }
        sent
    }

    /// The branch of the remote to start a worktree from, instead of the local `branch`.
    pub async fn remote_base(
        &self,
        app: &Shared,
        project: &ProjectId,
        branch: Option<String>,
    ) -> Reply<String> {
        let project = existing_project(app, project).await?;
        workspace::remote_base(&project, branch).await
    }

    /// Refuses a plan from an agent that cannot make one, for what another agent starts: it
    /// would act at once, where a person expects to be asked first.
    pub async fn check_plan(&self, app: &Shared, config: &RunConfig) -> Reply<()> {
        if config.plan && !self.supported(app, config.clone()).await?.plan {
            return conflict(format!(
                "The agent {} cannot plan, and this work has to be planned first. Choose another agent.",
                config.agent
            ));
        }
        Ok(())
    }

    /// The configuration, limited to what the agent can do.
    async fn supported(&self, app: &Shared, mut config: RunConfig) -> Reply<RunConfig> {
        let settings = app.store.settings().await.map_err(internal)?;
        let launch = app.catalog.launch(&config.agent, &settings);
        let known = launch.map(|launch| capabilities(launch.driver));
        // An agent that is turned off keeps its place in a thread, until it has to run.
        let known = known.or_else(|| Some(app.catalog.get(&config.agent)?.capabilities));
        let Some(capabilities) = known else {
            return invalid(format!(
                "There is no agent called {}. Choose another one.",
                config.agent
            ));
        };
        let modes = &capabilities.modes;
        if !modes.is_empty() && !modes.contains(&config.mode) {
            let wanted = rank(config.mode);
            let safer = modes.iter().filter(|mode| rank(**mode) < wanted);
            let lowest = modes.iter().min_by_key(|mode| rank(**mode));
            let mode = safer.max_by_key(|mode| rank(**mode)).or(lowest);
            config.mode = mode.copied().unwrap_or(config.mode);
        }
        config.plan &= capabilities.plan;
        config.model.take_if(|model| model.trim().is_empty());
        config.effort.take_if(|effort| effort.trim().is_empty());
        Ok(config)
    }

    /// The most a thread may do when the agent of another one started it.
    async fn parent_mode(
        &self,
        app: &Shared,
        origin: Option<&ThreadOrigin>,
    ) -> Reply<Option<PermissionMode>> {
        // Delegated by it, or a run of a task that it scheduled.
        let parent = origin
            .filter(|origin| matches!(origin.kind, OriginKind::Delegate | OriginKind::Schedule))
            .and_then(|origin| origin.thread_id.as_ref());
        let Some(parent) = parent else {
            return Ok(None);
        };
        let parent = app.store.thread(parent).await.map_err(internal)?;
        Ok(parent.map(|parent| parent.config.mode))
    }

    pub async fn update(&self, app: &Shared, id: &ThreadId, patch: ThreadPatch) -> Reply<Thread> {
        let archived = patch.archived;
        if archived == Some(true) {
            self.refuse_if_side_works(app, id).await?;
        }
        let thread = self
            .ask(app, id, |actor| Box::pin(actor.update(patch)))
            .await?;
        if let Some(archived) = archived {
            self.archive_sides(app, id, archived).await;
        }
        Ok(thread)
    }

    /// Deletes the conversation. The worktree goes only if asked, with its uncommitted
    /// changes. Its branch always stays.
    pub async fn delete(&self, app: &Shared, id: &ThreadId, delete_worktree: bool) -> Reply<()> {
        let (reply, answer) = oneshot::channel();
        let op: Op = Box::new(move |actor| Box::pin(actor.delete(delete_worktree, reply)));
        self.post(app, id, op)?;
        self.answer(app, id, answer).await
    }

    pub async fn fork(&self, app: &Shared, id: &ThreadId, turn: &TurnId) -> Reply<Thread> {
        let turn = turn.clone();
        self.ask(app, id, |actor| {
            Box::pin(async move { actor.fork(&turn).await })
        })
        .await
    }

    /// Snapshot taken under the thread's gate.
    pub async fn view(
        &self,
        app: &Shared,
        id: &ThreadId,
        subscriber: Option<ClientId>,
    ) -> Reply<ThreadView> {
        let store = &app.store;
        let mut gate = app.hub.gate(id).await;
        let thread = existing_thread(app, id).await?;
        let turns = store.turns(id).await.map_err(internal)?;
        let page = store.items_before(id, None, PAGE).await;
        let (mut items, mut has_older) = page.map_err(internal)?;
        for live in gate.live() {
            if let Some(item) = items.iter_mut().find(|item| item.id == live.id) {
                *item = live;
            }
        }
        has_older |= limits::page(&mut items);
        let requests = store.requests(id).await.map_err(internal)?;
        let queue = store.queue(id).await.map_err(internal)?;
        let mut crew = store.crew(id).await.map_err(internal)?;
        limits::crew(&mut crew);
        if let Some(client) = subscriber {
            gate.subscribe(client);
        }
        Ok(ThreadView {
            thread,
            seq: gate.seq(),
            turns,
            items,
            has_older,
            requests,
            queue,
            crew,
        })
    }

    /// Saves and publishes a change made to a thread outside a turn (branch switched, pull request found).
    /// The status and the queue belong to the engine: changes to them are ignored.
    pub async fn touch(
        &self,
        app: &Shared,
        id: &ThreadId,
        change: impl FnOnce(&mut Thread) + Send,
    ) -> Reply<Thread> {
        let (lend, lent) = oneshot::channel();
        let (give_back, edited) = oneshot::channel();
        let touched = self.ask(app, id, |actor| Box::pin(actor.touch(lend, edited)));
        let edit = async {
            if let Ok(mut thread) = lent.await {
                change(&mut thread);
                let _ = give_back.send(thread);
            }
        };
        tokio::join!(touched, edit).0
    }

    /// Resolves once the thread is idle, failed or waiting for the user. After `timeout`
    /// it returns the thread as it is: its status tells the two apart.
    pub async fn wait_settled(
        &self,
        app: &Shared,
        id: &ThreadId,
        timeout: Duration,
    ) -> Reply<Thread> {
        let deadline = Instant::now() + timeout;
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            // From here on no change is missed.
            changed.as_mut().enable();
            let thread = existing_thread(app, id).await?;
            if thread.status.needs_user() {
                return Ok(thread);
            }
            if !thread.is_at_work() {
                // Between two turns, the next message is about to start.
                let queue = app.store.queue(id).await.map_err(internal)?;
                if queue.is_empty() || thread.queue_paused {
                    return Ok(thread);
                }
            }
            if timeout_at(deadline, changed).await.is_err() {
                return Ok(thread);
            }
        }
    }
}

/// Turns.
impl Engine {
    pub async fn send(
        &self,
        app: &Shared,
        id: &ThreadId,
        client_key: &str,
        message: MessageInput,
        delivery: Delivery,
    ) -> Reply<()> {
        self.deliver(app, id, client_key, message, delivery, Sender::User)
            .await
    }

    /// Sends what a schedule or another agent says. A snoozed thread stays snoozed.
    pub async fn relay(
        &self,
        app: &Shared,
        id: &ThreadId,
        client_key: &str,
        message: MessageInput,
        delivery: Delivery,
    ) -> Reply<()> {
        self.deliver(app, id, client_key, message, delivery, Sender::Machine)
            .await
    }

    async fn deliver(
        &self,
        app: &Shared,
        id: &ThreadId,
        client_key: &str,
        message: MessageInput,
        delivery: Delivery,
        sender: Sender,
    ) -> Reply<()> {
        let message = message::check(app, message).await?;
        let key = client_key.to_owned();
        self.ask(app, id, move |actor| {
            Box::pin(async move { actor.send(&key, message, delivery, sender).await })
        })
        .await
    }

    pub async fn interrupt(&self, app: &Shared, id: &ThreadId) -> Reply<()> {
        self.ask(app, id, |actor| Box::pin(actor.interrupt())).await
    }

    pub async fn respond(
        &self,
        app: &Shared,
        id: &ThreadId,
        request: &RequestId,
        answer: RequestAnswer,
    ) -> Reply<()> {
        let request = request.clone();
        self.ask(app, id, move |actor| {
            Box::pin(async move { actor.respond(&request, answer).await })
        })
        .await
    }

    pub async fn queue_edit(
        &self,
        app: &Shared,
        id: &ThreadId,
        queued: &QueuedId,
        message: MessageInput,
    ) -> Reply<()> {
        let message = message::check(app, message).await?;
        let queued = queued.clone();
        self.ask(app, id, move |actor| {
            Box::pin(async move { actor.queue_edit(&queued, message).await })
        })
        .await
    }

    /// Puts a queued message right before another one, or last.
    pub async fn queue_move(
        &self,
        app: &Shared,
        id: &ThreadId,
        queued: &QueuedId,
        before: Option<QueuedId>,
    ) -> Reply<()> {
        let queued = queued.clone();
        self.ask(app, id, move |actor| {
            Box::pin(async move { actor.queue_move(&queued, before.as_ref()).await })
        })
        .await
    }

    pub async fn queue_remove(&self, app: &Shared, id: &ThreadId, queued: &QueuedId) -> Reply<()> {
        let queued = queued.clone();
        self.ask(app, id, move |actor| {
            Box::pin(async move { actor.queue_remove(&queued).await })
        })
        .await
    }

    pub async fn queue_send_now(
        &self,
        app: &Shared,
        id: &ThreadId,
        queued: &QueuedId,
    ) -> Reply<()> {
        let queued = queued.clone();
        self.ask(app, id, move |actor| {
            Box::pin(async move { actor.queue_send_now(&queued).await })
        })
        .await
    }

    pub async fn queue_resume(&self, app: &Shared, id: &ThreadId) -> Reply<()> {
        self.ask(app, id, |actor| Box::pin(actor.queue_resume()))
            .await
    }

    pub async fn revert(
        &self,
        app: &Shared,
        id: &ThreadId,
        turn: &TurnId,
        restore_files: bool,
    ) -> Reply<()> {
        let (reply, answer) = oneshot::channel();
        let revert = Revert {
            turn: turn.clone(),
            restore_files,
            reply,
        };
        self.post(
            app,
            id,
            Box::new(move |actor| Box::pin(actor.revert(revert))),
        )?;
        self.answer(app, id, answer).await
    }

    pub async fn restart_session(&self, app: &Shared, id: &ThreadId) -> Reply<()> {
        self.ask(app, id, |actor| Box::pin(actor.restart_session()))
            .await
    }
}

/// Position from the most careful mode to the freest.
fn rank(mode: PermissionMode) -> usize {
    let mut modes = PermissionMode::ALL.iter();
    modes.position(|known| *known == mode).unwrap_or(0)
}

/// The more careful of two modes.
pub(crate) fn lower(a: PermissionMode, b: PermissionMode) -> PermissionMode {
    if rank(a) <= rank(b) { a } else { b }
}

fn invalid<T>(message: impl Into<String>) -> Reply<T> {
    Err(RpcError::new(ErrorCode::Invalid, message))
}

fn conflict<T>(message: impl Into<String>) -> Reply<T> {
    Err(RpcError::new(ErrorCode::Conflict, message))
}

fn not_found<T>(message: impl Into<String>) -> Reply<T> {
    Err(RpcError::new(ErrorCode::NotFound, message))
}

/// Another program did not do its part.
fn failed(error: impl Display) -> RpcError {
    RpcError::new(ErrorCode::External, error.to_string())
}

fn git_failed<T>(error: GitError) -> Reply<T> {
    match error {
        GitError::Invalid(message) => conflict(message),
        error => Err(failed(error)),
    }
}
