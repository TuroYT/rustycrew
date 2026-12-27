//! What one connected client asks and hears, whatever carries it: a WebSocket of its own or a
//! circuit of an encrypted link.
//!
//! Calls run concurrently, except those of one [`Lane`], which keep the order they were sent
//! in.
//!
//! A subscription starts delivering changes before the reply holding its snapshot is
//! written. Those changes are held back until then, so a client never sees change
//! N+1 before the snapshot at N.

use super::{READ_ONLY, Web};
use crate::{
    Shared,
    auth::Session,
    hub::ClientId,
    util::{internal, now},
};
use futures_util::FutureExt;
use rustycrew_proto::{
    rpc::{Call, RequestRespond},
    *,
};
use serde::Deserialize;
use std::{
    collections::{HashMap, VecDeque},
    convert::Infallible,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    time::{Instant, Interval, MissedTickBehavior, interval},
};

/// Calls one client may have running, waiting or answered without having read the answer.
/// Reading pauses beyond.
const MAX_CALLS: usize = 256;
/// Changes held back for one snapshot. Beyond, the client sees a gap and subscribes again.
const MAX_HELD: usize = 1024;

const TOO_LATE: &str = "It took too long to reach the machine, so the answer was not used.";

/// Why the server ends a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// The client left or the network failed: nobody to tell.
    Gone,
    Stopping,
    Silent,
    /// The device was revoked.
    Revoked,
    /// This machine takes no browsers through Connect.
    Barred,
    /// What the device may do has changed. It connects again to learn it.
    Changed,
    TooLarge,
    Garbled,
    /// The server could not read or send its data.
    Failed,
}

/// Undoes everything a connection registered.
pub(super) struct Registration {
    app: Shared,
    pub client: ClientId,
}

impl Registration {
    pub fn new(app: &Shared) -> (Self, mpsc::Receiver<ServerFrame>) {
        let (client, frames) = app.hub.connect();
        let app = app.clone();
        (Self { app, client }, frames)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        // In this order: terminals check that a client is connected before they add it.
        self.app.hub.disconnect(self.client);
        self.app.terminals.detach_all(self.client);
        self.app.browser.detach_all(self.client);
        self.app.dictation.detach_all(self.client);
    }
}

/// A call this version does not know still gets an answer when it carries an id.
fn parse(text: &[u8]) -> Result<ClientFrame, Option<(u64, RpcError)>> {
    #[derive(Deserialize)]
    struct Id {
        id: u64,
    }
    serde_json::from_slice(text).map_err(|error| {
        let Id { id } = serde_json::from_slice(text).ok()?;
        let message = format!(
            "The server does not understand this call: {error}. If the app is newer, update RustyCrew on the server's machine."
        );
        Some((id, RpcError::new(ErrorCode::Invalid, message)))
    })
}

/// When a client was let in. The first clock stops while the computer sleeps, the second one can be
/// set: the longer time counts.
struct Opened {
    steady: Instant,
    wall: Millis,
}

impl Opened {
    fn now() -> Self {
        Self {
            steady: Instant::now(),
            wall: now(),
        }
    }

    /// Whether the client has given this call up meanwhile.
    fn is_too_long_ago(&self, call: &Call) -> bool {
        let Call::RequestRespond(RequestRespond {
            within_ms: Some(within),
            ..
        }) = call
        else {
            return false;
        };
        let wall = u64::try_from(now() - self.wall).unwrap_or_default();
        self.steady.elapsed() > Duration::from_millis(*within) || wall > *within
    }
}

/// Calls that act on the same thing, in the order the user made them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Lane {
    Thread(ThreadId),
    Subscription(ThreadId),
    Terminal(TerminalId),
    /// What a person does on a page.
    Page(BrowserTabId),
    /// Whether they look at it. Must not wait for the page.
    View(BrowserTabId),
    Settings,
    /// The sound of a dictation, and what surrounds it.
    Dictation,
}

fn lane(call: &Call) -> Option<Lane> {
    Some(match call {
        Call::MessageSend(call) => Lane::Thread(call.thread_id.clone()),
        // Changing the model and then sending must not send with the old model.
        Call::ThreadUpdate(call) => Lane::Thread(call.id.clone()),
        Call::ThreadVisit(call) => Lane::Thread(call.id.clone()),
        Call::QueueMove(call) => Lane::Thread(call.thread_id.clone()),
        Call::QueueEdit(call) => Lane::Thread(call.thread_id.clone()),
        Call::ThreadSubscribe(call) => Lane::Subscription(call.id.clone()),
        Call::ThreadUnsubscribe(call) => Lane::Subscription(call.id.clone()),
        Call::TerminalAttach(call) => Lane::Terminal(call.id.clone()),
        Call::TerminalDetach(call) => Lane::Terminal(call.id.clone()),
        Call::TerminalInput(call) => Lane::Terminal(call.id.clone()),
        Call::TerminalResize(call) => Lane::Terminal(call.id.clone()),
        Call::TerminalClose(call) => Lane::Terminal(call.id.clone()),
        Call::BrowserInput(call) => Lane::Page(call.id.clone()),
        Call::BrowserLookSet(call) => Lane::Page(call.id.clone()),
        Call::BrowserCopy(call) => Lane::Page(call.id.clone()),
        Call::BrowserWatch(call) => Lane::View(call.id.clone()),
        Call::BrowserUnwatch(call) => Lane::View(call.id.clone()),
        Call::SettingsSave(_)
        | Call::ImportApply(_)
        | Call::ProjectUpdate(_)
        | Call::ProjectReorder(_)
        | Call::ScheduleSave(_) => Lane::Settings,
        Call::DictationStart(_)
        | Call::DictationAudio(_)
        | Call::DictationStop(_)
        | Call::DictationCancel(_) => Lane::Dictation,
        _ => return None,
    })
}

/// What a reply starts, and therefore what must not be sent before it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Source {
    Thread(ThreadId),
    Terminal(TerminalId),
}

impl Source {
    fn started_by(call: &Call) -> Option<Self> {
        match call {
            Call::ThreadSubscribe(call) => Some(Self::Thread(call.id.clone())),
            Call::TerminalAttach(call) => Some(Self::Terminal(call.id.clone())),
            _ => None,
        }
    }

    fn of(frame: &ServerFrame) -> Option<Self> {
        match frame {
            ServerFrame::Thread { thread_id, .. } => Some(Self::Thread(thread_id.clone())),
            ServerFrame::Terminal { terminal_id, .. } => Some(Self::Terminal(terminal_id.clone())),
            _ => None,
        }
    }
}

pub(super) struct Reply {
    frame: ServerFrame,
    started: Option<Source>,
    /// Given back once the frame is written, so that answers nobody reads do not pile up.
    slot: OwnedSemaphorePermit,
}

struct Job {
    frame: ClientFrame,
    slot: OwnedSemaphorePermit,
}

/// The calls of one client. They run to their end even if it disconnects, but none
/// starts once its device is revoked.
pub(super) struct Calls {
    pub web: Web,
    pub client: ClientId,
    device: Device,
    replies: mpsc::UnboundedSender<Reply>,
    slots: Arc<Semaphore>,
    opened: Opened,
    /// Calls waiting in each busy lane.
    lanes: Mutex<HashMap<Lane, VecDeque<Job>>>,
    /// Frames of subscriptions whose reply was not written yet.
    held: Mutex<HashMap<Source, Vec<ServerFrame>>>,
    pub session: Session,
}

impl Calls {
    pub fn new(
        web: &Web,
        client: ClientId,
        device: Device,
        session: Session,
    ) -> (Arc<Self>, mpsc::UnboundedReceiver<Reply>) {
        let (replies, waiting_replies) = mpsc::unbounded_channel();
        let calls = Self {
            web: web.clone(),
            client,
            device,
            replies,
            slots: Arc::new(Semaphore::new(MAX_CALLS)),
            opened: Opened::now(),
            lanes: Mutex::default(),
            held: Mutex::default(),
            session,
        };
        (Arc::new(calls), waiting_replies)
    }

    /// Whether the device is still approved, for what it was let in for.
    async fn look_again(&self) -> Result<(), End> {
        let device = self.session.check().await?;
        if device.access == self.device.access {
            Ok(())
        } else {
            Err(End::Changed)
        }
    }

    /// Waits until the client may make one more call.
    pub async fn slot(&self) -> Result<OwnedSemaphorePermit, End> {
        let slot = self.slots.clone().acquire_owned().await;
        slot.map_err(|_| End::Gone)
    }

    /// Takes one message of the client, a [`ClientFrame`].
    pub fn hear(self: &Arc<Self>, text: &[u8], slot: OwnedSemaphorePermit) -> Result<(), End> {
        match parse(text) {
            Ok(frame) => self.accept(frame, slot),
            Err(Some((id, error))) => self.reply(id, Outcome::Err(error), None, slot),
            Err(None) => return Err(End::Garbled),
        }
        Ok(())
    }

    fn accept(self: &Arc<Self>, frame: ClientFrame, slot: OwnedSemaphorePermit) {
        let lane = lane(&frame.call);
        let job = Job { frame, slot };
        let Some(lane) = lane else {
            let calls = self.clone();
            tokio::spawn(async move { calls.run(job).await });
            return;
        };
        let mut lanes = lock(&self.lanes);
        if let Some(waiting) = lanes.get_mut(&lane) {
            waiting.push_back(job);
            return;
        }
        lanes.insert(lane.clone(), VecDeque::new());
        drop(lanes);
        let calls = self.clone();
        tokio::spawn(async move {
            let mut next = Some(job);
            while let Some(job) = next {
                calls.run(job).await;
                next = calls.next_in(&lane);
            }
        });
    }

    /// Frees the lane when nothing waits in it.
    fn next_in(&self, lane: &Lane) -> Option<Job> {
        let mut lanes = lock(&self.lanes);
        let next = lanes.get_mut(lane).and_then(VecDeque::pop_front);
        if next.is_none() {
            lanes.remove(lane);
        }
        next
    }

    async fn run(&self, job: Job) {
        if self.session.is_cut() {
            return;
        }
        let ClientFrame { id, call } = job.frame;
        let started = Source::started_by(&call);
        if let Some(source) = &started {
            lock(&self.held).insert(source.clone(), Vec::new());
        }
        let outcome = if self.opened.is_too_long_ago(&call) {
            Outcome::Err(RpcError::new(ErrorCode::TooLate, TOO_LATE))
        } else {
            execute(&self.web, self.client, &self.device, call).await
        };
        self.reply(id, outcome, started, job.slot);
    }

    fn reply(
        &self,
        id: u64,
        outcome: Outcome,
        started: Option<Source>,
        slot: OwnedSemaphorePermit,
    ) {
        // Fails only when the client is gone.
        let _ = self.replies.send(Reply {
            frame: ServerFrame::Reply { id, outcome },
            started,
            slot,
        });
    }

    /// Keeps a frame for later if its subscription was not answered yet.
    fn hold(&self, frame: ServerFrame) -> Option<ServerFrame> {
        let mut held = lock(&self.held);
        if held.is_empty() {
            return Some(frame);
        }
        let waiting = Source::of(&frame).and_then(|source| held.get_mut(&source));
        let Some(waiting) = waiting else {
            return Some(frame);
        };
        if waiting.len() < MAX_HELD {
            waiting.push(frame);
        }
        None
    }

    /// The frames a reply lets go, without those its snapshot already includes.
    fn release(&self, reply: &Reply) -> Vec<ServerFrame> {
        let Some(source) = &reply.started else {
            return Vec::new();
        };
        let mut frames = lock(&self.held).remove(source).unwrap_or_default();
        let snapshot = match &reply.frame {
            ServerFrame::Reply {
                outcome: Outcome::Ok(value),
                ..
            } => value.get("seq").and_then(serde_json::Value::as_u64),
            _ => None,
        };
        if let Some(snapshot) = snapshot {
            frames.retain(
                |frame| !matches!(frame, ServerFrame::Thread { seq, .. } if *seq <= snapshot),
            );
        }
        frames
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs one call if the device may make it. A bug in one call never ends the others.
pub(super) async fn execute(web: &Web, client: ClientId, device: &Device, call: Call) -> Outcome {
    if device.access == Access::ReadOnly && call.needs_full_access() {
        return Outcome::Err(RpcError::new(ErrorCode::Forbidden, READ_ONLY));
    }
    if let Err(error) = call.check() {
        return Outcome::Err(error);
    }
    let name = call.name();
    let running = (web.dispatch)(web.app.clone(), client, device.clone(), call);
    match AssertUnwindSafe(running).catch_unwind().await {
        Ok(Ok(value)) => Outcome::Ok(value),
        Ok(Err(error)) => Outcome::Err(error),
        Err(_) => Outcome::Err(internal(format!("{name} panicked"))),
    }
}

/// One frame on its way to a client.
pub(super) struct Outgoing {
    pub text: String,
    /// Output of a terminal, or the snapshot it follows, or a picture of a page: what may not
    /// hold up the rest.
    pub is_terminal: bool,
    /// Given back when the frame leaves.
    pub slot: Option<OwnedSemaphorePermit>,
}

/// What carries frames to a client.
pub(super) trait Outlet {
    /// Largest frame it can carry.
    const MAX_FRAME: usize;

    async fn send(&mut self, frame: Outgoing) -> Result<(), End>;

    /// Whether it takes more changes now. Replies are bounded by their slots and always go.
    fn has_room(&self) -> bool;

    /// Resolves when [`Self::attend`] has something to do. Loses nothing when dropped.
    async fn due(&mut self);

    async fn attend(&mut self) -> Result<(), End>;
}

/// Sends one client its first snapshot, then its replies and changes.
pub(super) struct Writer<'a, O> {
    pub calls: &'a Calls,
    pub outlet: O,
}

impl<O: Outlet> Writer<'_, O> {
    pub async fn run(
        &mut self,
        mut frames: mpsc::Receiver<ServerFrame>,
        mut replies: mpsc::UnboundedReceiver<Reply>,
    ) -> End {
        match self.greet_and_send(&mut frames, &mut replies).await {
            Ok(never) => match never {},
            Err(end) => end,
        }
    }

    async fn greet_and_send(
        &mut self,
        frames: &mut mpsc::Receiver<ServerFrame>,
        replies: &mut mpsc::UnboundedReceiver<Reply>,
    ) -> Result<Infallible, End> {
        self.send_hello().await?;
        let mut renew = every(self.calls.web.timing.renew);
        loop {
            tokio::select! {
                // The outlet first: a constant stream of frames must not starve its pings.
                biased;
                () = self.outlet.due() => self.outlet.attend().await?,
                _ = renew.tick() => self.calls.look_again().await?,
                Some(reply) = replies.recv() => {
                    let released = self.calls.release(&reply);
                    let is_terminal = matches!(reply.started, Some(Source::Terminal(_)));
                    self.send_as(reply.frame, is_terminal, Some(reply.slot)).await?;
                    for frame in released {
                        self.send(frame).await?;
                    }
                }
                frame = frames.recv(), if self.outlet.has_room() => {
                    // The hub drops a client that is still here only when it is revoked.
                    let frame = frame.ok_or(End::Revoked)?;
                    let lagged = frame == ServerFrame::Lagged;
                    if let Some(frame) = self.calls.hold(frame) {
                        self.send(frame).await?;
                    }
                    if lagged {
                        // It also missed changes of the shell, which it cannot ask for.
                        self.send_hello().await?;
                    }
                }
            }
        }
    }

    async fn send_hello(&mut self) -> Result<(), End> {
        let hello = hello(&self.calls.web.app, self.calls.device.access)
            .await
            .map_err(|error| {
                tracing::error!("could not read the first snapshot: {error}");
                End::Failed
            })?;
        self.send(ServerFrame::Hello(Box::new(hello))).await
    }

    async fn send(&mut self, frame: ServerFrame) -> Result<(), End> {
        let is_terminal = matches!(
            frame,
            ServerFrame::Terminal { .. } | ServerFrame::Browser { .. }
        );
        self.send_as(frame, is_terminal, None).await
    }

    async fn send_as(
        &mut self,
        frame: ServerFrame,
        is_terminal: bool,
        slot: Option<OwnedSemaphorePermit>,
    ) -> Result<(), End> {
        let Some(frame) = visible_to(self.calls.device.access, frame) else {
            return Ok(());
        };
        let text = encode_within(&frame, O::MAX_FRAME)?;
        let frame = Outgoing {
            text,
            is_terminal,
            slot,
        };
        self.outlet.send(frame).await
    }
}

/// A reply that is too large becomes an error, so that its caller does not wait for ever.
fn encode_within(frame: &ServerFrame, limit: usize) -> Result<String, End> {
    let text = encode(frame)?;
    if text.len() <= limit {
        return Ok(text);
    }
    tracing::warn!(
        size = text.len(),
        "a frame is too large for this connection"
    );
    match frame {
        ServerFrame::Reply { id, outcome } => encode(&ServerFrame::Reply {
            id: *id,
            outcome: without_picture(outcome).unwrap_or_else(|| {
                Outcome::Err(RpcError::new(
                    ErrorCode::Internal,
                    "This answer is too large to be sent over an encrypted connection.",
                ))
            }),
        }),
        _ => Err(End::Failed),
    }
}

/// The answer to `FileRead` for a picture that is too large to show on this connection.
fn without_picture(outcome: &Outcome) -> Option<Outcome> {
    let Outcome::Ok(value) = outcome else {
        return None;
    };
    let Ok(FileContent::Image { data, .. }) = FileContent::deserialize(value) else {
        return None;
    };
    // Four letters of base64 for each three bytes.
    let size = data.trim_end_matches('=').len() as u64 * 3 / 4;
    serde_json::to_value(FileContent::Binary { size })
        .ok()
        .map(Outcome::Ok)
}

fn encode(frame: &ServerFrame) -> Result<String, End> {
    serde_json::to_string(frame).map_err(|error| {
        tracing::error!("could not encode a frame: {error}");
        End::Failed
    })
}

/// Ticks after each full period, not at once.
pub(super) fn every(period: Duration) -> Interval {
    let mut interval = interval(period);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    interval.reset();
    interval
}

async fn hello(app: &Shared, access: Access) -> Result<Hello, rustycrew_store::StoreError> {
    let home = std::env::home_dir().unwrap_or_default();
    Ok(Hello {
        protocol: PROTOCOL_VERSION,
        oldest_client: OLDEST_CLIENT,
        server_name: app.config.server_name.clone(),
        server_version: env!("CARGO_PKG_VERSION").into(),
        boot_id: app.boot_id.clone(),
        home: home.to_string_lossy().into_owned(),
        access,
        projects: app.store.projects().await?,
        threads: app.store.threads(false).await?,
        agents: app.catalog.list(),
        settings: app.store.settings().await?,
        schedules: app.store.schedules().await?,
        terminals: app.terminals.list(),
        browser_tabs: app.browser.list(),
        dictation_key: app.dictation.has_key(),
    })
}

/// Settings leave the server without the agents' secrets, whoever receives them. A device
/// that only watches is not told about terminals, whose titles are commands, nor about pages,
/// nor what the commands of a project are.
fn visible_to(access: Access, mut frame: ServerFrame) -> Option<ServerFrame> {
    let watches = access == Access::ReadOnly;
    match &mut frame {
        ServerFrame::Hello(hello) => {
            hello.settings = hello.settings.for_client(access);
            if watches {
                hello.terminals.clear();
                hello.browser_tabs.clear();
                hello.projects.iter_mut().for_each(hide_commands);
            }
        }
        ServerFrame::Shell { change } => match change {
            ShellChange::Settings { settings } => *settings = settings.for_client(access),
            ShellChange::Project { project } if watches => hide_commands(project),
            ShellChange::Terminal { .. }
            | ShellChange::TerminalRemoved { .. }
            | ShellChange::BrowserTab { .. }
            | ShellChange::BrowserTabRemoved { .. }
                if watches =>
            {
                return None;
            }
            _ => {}
        },
        ServerFrame::Browser { .. } if watches => return None,
        _ => {}
    }
    Some(frame)
}

fn hide_commands(project: &mut Project) {
    for action in &mut project.actions {
        action.command = HIDDEN.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use rustycrew_proto::rpc::*;

    #[test]
    fn unknown_calls_are_answered_and_noise_is_not() {
        assert!(parse(br#"{"id":1,"call":{"method":"ping","params":{}}}"#).is_ok());
        let unknown = parse(br#"{"id":2,"call":{"method":"fly","params":{}}}"#);
        let Err(Some((2, error))) = unknown else {
            panic!("{unknown:?}")
        };
        assert_eq!(error.code, ErrorCode::Invalid);
        for noise in ["", "{}", "[]", "null", r#"{"id":-1}"#, "{\"id\":1"] {
            assert_eq!(parse(noise.as_bytes()), Err(None), "{noise}");
        }
    }

    #[test]
    fn a_picture_too_large_for_the_connection_is_only_named() {
        let answer = |bytes: usize| ServerFrame::Reply {
            id: 7,
            outcome: Outcome::Ok(
                serde_json::to_value(FileContent::Image {
                    mime: "image/png".into(),
                    data: STANDARD.encode(vec![0; bytes]),
                })
                .unwrap(),
            ),
        };
        for size in [998, 999, 1000] {
            let sent = encode_within(&answer(size), 1000).unwrap();
            let ServerFrame::Reply { id: 7, outcome } = serde_json::from_str(&sent).unwrap() else {
                panic!("another answer")
            };
            let left = FileContent::Binary { size: size as u64 };
            assert_eq!(outcome, Outcome::Ok(serde_json::to_value(left).unwrap()));
        }
        let small = answer(10);
        assert_eq!(encode_within(&small, 1000), encode(&small));
        let other = ServerFrame::Reply {
            id: 7,
            outcome: Outcome::Ok("x".repeat(1000).into()),
        };
        let sent = encode_within(&other, 1000).unwrap();
        assert!(sent.contains("too large"));
    }

    #[test]
    fn calls_on_one_thing_share_a_lane() {
        let send = |thread: &str| {
            lane(
                &MessageSend {
                    thread_id: thread.into(),
                    client_key: "k".into(),
                    message: MessageInput::default(),
                    delivery: Delivery::Queue,
                }
                .into_call(),
            )
        };
        assert_eq!(send("a"), send("a"));
        assert_ne!(send("a"), send("b"));
        let id = TerminalId::new("t");
        let input = TerminalInput {
            id: id.clone(),
            data: String::new(),
        };
        let resize = TerminalResize {
            id,
            cols: 1,
            rows: 1,
        };
        assert_eq!(lane(&input.into_call()), lane(&resize.into_call()));
        // Stop must never wait behind a message that is slow to be recorded.
        let stop = TurnInterrupt {
            thread_id: "a".into(),
        };
        assert_eq!(lane(&stop.into_call()), None);
    }

    #[test]
    fn no_device_receives_secrets() {
        let mut settings = Settings::default();
        let agent = AgentSettings {
            env: [("KEY".to_owned(), "secret".to_owned())].into(),
            ..AgentSettings::default()
        };
        settings.agents.insert("claude".into(), agent);
        let frame = ServerFrame::Shell {
            change: ShellChange::Settings { settings },
        };
        for access in [Access::Full, Access::ReadOnly] {
            let sent = text(access, &frame).unwrap();
            assert!(sent.contains("KEY") && !sent.contains("secret"), "{sent}");
        }
    }

    fn text(access: Access, frame: &ServerFrame) -> Option<String> {
        let frame = visible_to(access, frame.clone())?;
        Some(serde_json::to_string(&frame).unwrap())
    }

    #[test]
    fn a_device_that_watches_sees_no_command() {
        let project = Project {
            id: "p".into(),
            name: "Shop".into(),
            path: "/shop".into(),
            is_git: true,
            default_branch: None,
            missing: false,
            position: 0,
            pinned: false,
            created_at: 0,
            default_config: None,
            default_workspace: None,
            scratch: false,
            agent_browser: None,
            actions: vec![ProjectAction {
                name: "Deploy".into(),
                command: "TOKEN=secret deploy".into(),
                on_worktree: false,
            }],
        };
        let terminal = TerminalInfo {
            id: "t".into(),
            project_id: "p".into(),
            thread_id: None,
            title: "TOKEN=secret deploy".into(),
            busy: true,
            cwd: "/shop".into(),
            cols: 80,
            rows: 24,
            exit_code: None,
            created_at: 0,
        };
        let tab = BrowserTab {
            url: "https://shop.test/?token=secret".into(),
            ..BrowserTab::new("b1".into(), "thr".into(), 0)
        };
        let shell = |change| ServerFrame::Shell { change };
        let hello = ServerFrame::Hello(Box::new(Hello {
            protocol: PROTOCOL_VERSION,
            oldest_client: OLDEST_CLIENT,
            server_name: "s".into(),
            server_version: "1".into(),
            boot_id: "b".into(),
            home: "/home".into(),
            access: Access::ReadOnly,
            projects: vec![project.clone()],
            threads: Vec::new(),
            agents: Vec::new(),
            settings: Settings::default(),
            schedules: Vec::new(),
            terminals: vec![terminal.clone()],
            browser_tabs: vec![tab.clone()],
            dictation_key: true,
        }));
        for frame in [hello, shell(ShellChange::Project { project })] {
            let sent = text(Access::ReadOnly, &frame).unwrap();
            assert!(sent.contains("Deploy"), "{sent}");
            assert!(!sent.contains("secret"), "{sent}");
            assert_eq!(visible_to(Access::Full, frame.clone()), Some(frame));
        }
        let id = terminal.id.clone();
        for change in [
            ShellChange::Terminal { terminal },
            ShellChange::TerminalRemoved { id },
            ShellChange::BrowserTab { tab },
            ShellChange::BrowserTabRemoved { id: "b1".into() },
        ] {
            let frame = shell(change);
            assert_eq!(visible_to(Access::ReadOnly, frame.clone()), None);
            assert_eq!(visible_to(Access::Full, frame.clone()), Some(frame));
        }
    }

    #[test]
    fn an_answer_that_does_not_fit_becomes_an_error() {
        let reply = |outcome| ServerFrame::Reply { id: 7, outcome };
        let frame = reply(Outcome::Ok("é".repeat(100).into()));
        let size = encode(&frame).unwrap().len();
        assert_eq!(encode_within(&frame, size), encode(&frame));
        let error = encode_within(&frame, size - 1).unwrap();
        let ServerFrame::Reply { id: 7, outcome } = serde_json::from_str(&error).unwrap() else {
            panic!("{error}")
        };
        assert!(matches!(outcome, Outcome::Err(_)));
        // Nobody waits for the others by name.
        assert_eq!(encode_within(&ServerFrame::Lagged, 1), Err(End::Failed));
    }
}
