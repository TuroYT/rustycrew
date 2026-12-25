//! One client's WebSocket.
//!
//! Reading and writing run side by side, so a slow network never delays a keystroke.
//! Calls run concurrently, except those of one [`Lane`], which keep the order they
//! were sent in.
//!
//! A subscription starts delivering changes before the reply holding its snapshot is
//! written. Those changes are held back until then, so a client never sees change
//! N+1 before the snapshot at N.

use super::{Failure, READ_ONLY, Web, origin, same_origin};
use crate::{
    Shared,
    auth::{Auth, Session},
    hub::ClientId,
    util::internal,
};
use axum::{
    extract::{
        ConnectInfo, State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::HeaderMap,
    response::Response,
};
use futures_util::{
    FutureExt, SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use rustycrew_proto::{rpc::Call, *};
use serde::Deserialize;
use std::{
    collections::{HashMap, VecDeque},
    net::SocketAddr,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    time::{MissedTickBehavior, interval, timeout},
};

/// Large enough for the longest message and for files edited in the browser.
const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
/// Calls one client may have running, waiting or answered without having read the answer.
/// Reading pauses beyond.
const MAX_CALLS: usize = 256;
/// Changes held back for one snapshot. Beyond, the client sees a gap and subscribes again.
const MAX_HELD: usize = 1024;

#[derive(Clone, Copy, Debug)]
pub(super) struct Timing {
    ping: Duration,
    /// A client that sends nothing for this long, not even a pong, is gone.
    silence: Duration,
    /// How often an open socket checks that its session is still valid, and keeps it so.
    renew: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            ping: Duration::from_secs(20),
            silence: Duration::from_secs(60),
            renew: Duration::from_secs(10 * 60),
        }
    }
}

#[cfg(test)]
impl Timing {
    pub(super) fn quick(ping: Duration, silence: Duration) -> Self {
        Self {
            ping,
            silence,
            ..Self::default()
        }
    }
}

/// Why the server ends a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// The client left or the network failed: nobody to tell.
    Gone,
    Stopping,
    Silent,
    /// The device was revoked.
    Revoked,
    TooLarge,
    Garbled,
    /// The first snapshot could not be read.
    Failed,
}

impl End {
    fn close_frame(self) -> Option<CloseFrame> {
        let (code, reason) = match self {
            Self::Gone => return None,
            Self::Stopping => (1001, "The server is stopping."),
            Self::Garbled => (1002, "Every message must be a JSON call."),
            Self::TooLarge => (1009, "This message is too large."),
            Self::Failed => (1011, "The server could not read its data."),
            Self::Revoked => (4401, "This device is no longer paired."),
            Self::Silent => (4408, "No sign of life from the client."),
        };
        Some(CloseFrame {
            code,
            reason: reason.into(),
        })
    }
}

pub(super) async fn upgrade(
    State(web): State<Web>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, Failure> {
    // Browsers do not apply the same-origin policy to WebSockets.
    if !same_origin(&headers) {
        tracing::debug!(origin = ?origin(&headers), "WebSocket refused");
        return Err(Failure::wrong_origin());
    }
    let device = Auth::device(&web.app, &headers)
        .await
        .ok_or_else(Failure::unpaired)?;
    Ok(upgrade
        .max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| {
            let local = super::locality::on_this_machine(peer.ip(), &headers);
            serve(web, device, headers, local, socket)
        }))
}

/// Undoes everything a connection registered.
struct Registration {
    app: Shared,
    client: ClientId,
}

impl Drop for Registration {
    fn drop(&mut self) {
        // In this order: terminals check that a client is connected before they add it.
        self.app.hub.disconnect(self.client);
        self.app.terminals.detach_all(self.client);
    }
}

async fn serve(web: Web, device: Device, headers: HeaderMap, local: bool, socket: WebSocket) {
    let (client, frames) = web.app.hub.connect();
    if local {
        web.app.hub.mark_local(client);
    }
    let _registration = Registration {
        app: web.app.clone(),
        client,
    };
    let session = Auth::socket_opened(&web.app, &device.id, client);
    let (mut sink, stream) = socket.split();

    let end = match Auth::device(&web.app, &headers).await {
        // Revoked between the check of the upgrade and its registration
        None => End::Revoked,
        Some(_) => {
            let calls = Calls::new(&web, client, device, session);
            talk(calls, &headers, frames, &mut sink, stream).await
        }
    };
    tracing::debug!(client = client.0, ?end, "client disconnected");
    if let Some(frame) = end.close_frame() {
        let closing = sink.send(Message::Close(Some(frame)));
        let _ = timeout(Duration::from_secs(1), closing).await;
    }
}

async fn talk(
    (calls, replies): (Arc<Calls>, mpsc::UnboundedReceiver<Reply>),
    headers: &HeaderMap,
    frames: mpsc::Receiver<ServerFrame>,
    sink: &mut SplitSink<WebSocket, Message>,
    stream: SplitStream<WebSocket>,
) -> End {
    let web = &calls.web;
    let mut writer = Writer {
        web,
        headers,
        calls: &calls,
        sink,
    };
    let mut stopping = web.stopping.clone();
    tokio::select! {
        // Revocation first: neither a blocked write nor waiting messages may delay it.
        biased;
        () = calls.session.revoked() => End::Revoked,
        _ = stopping.wait_for(|stopping| *stopping) => End::Stopping,
        end = writer.run(frames, replies) => end,
        end = read(&calls, stream, web.timing.silence) => end,
    }
}

async fn read(calls: &Arc<Calls>, mut stream: SplitStream<WebSocket>, silence: Duration) -> End {
    loop {
        let Ok(slot) = calls.slots.clone().acquire_owned().await else {
            return End::Gone;
        };
        let text = loop {
            match timeout(silence, stream.next()).await {
                Err(_) => return End::Silent,
                Ok(None | Some(Ok(Message::Close(_)))) => return End::Gone,
                Ok(Some(Ok(Message::Text(text)))) => break text,
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
                Ok(Some(Ok(Message::Binary(_)))) => return End::Garbled,
                Ok(Some(Err(error))) => return read_error(&error),
            }
        };
        match parse(&text) {
            Ok(frame) => calls.accept(frame, slot),
            Err(Some((id, error))) => calls.reply(id, Outcome::Err(error), None, slot),
            Err(None) => return End::Garbled,
        }
    }
}

fn read_error(error: &axum::Error) -> End {
    // axum hides the kind of the error, but not its text.
    let source = std::error::Error::source(error).map(ToString::to_string);
    if source.is_some_and(|text| text.contains("too long") || text.contains("too large")) {
        End::TooLarge
    } else {
        End::Gone
    }
}

/// A call this version does not know still gets an answer when it carries an id.
fn parse(text: &str) -> Result<ClientFrame, Option<(u64, RpcError)>> {
    #[derive(Deserialize)]
    struct Id {
        id: u64,
    }
    serde_json::from_str(text).map_err(|error| {
        let Id { id } = serde_json::from_str(text).ok()?;
        let message = format!(
            "The server does not understand this call: {error}. If the app is newer, update RustyCrew on the server's machine."
        );
        Some((id, RpcError::new(ErrorCode::Invalid, message)))
    })
}

/// Calls that act on the same thing, in the order the user made them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Lane {
    Thread(ThreadId),
    Subscription(ThreadId),
    Terminal(TerminalId),
    Settings,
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
        Call::SettingsSave(_)
        | Call::ProjectUpdate(_)
        | Call::ProjectReorder(_)
        | Call::ScheduleSave(_) => Lane::Settings,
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

struct Reply {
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
struct Calls {
    web: Web,
    client: ClientId,
    device: Device,
    replies: mpsc::UnboundedSender<Reply>,
    slots: Arc<Semaphore>,
    /// Calls waiting in each busy lane.
    lanes: Mutex<HashMap<Lane, VecDeque<Job>>>,
    /// Frames of subscriptions whose reply was not written yet.
    held: Mutex<HashMap<Source, Vec<ServerFrame>>>,
    session: Session,
}

impl Calls {
    fn new(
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
            lanes: Mutex::default(),
            held: Mutex::default(),
            session,
        };
        (Arc::new(calls), waiting_replies)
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
        if self.session.is_revoked() {
            return;
        }
        let ClientFrame { id, call } = job.frame;
        let started = Source::started_by(&call);
        if let Some(source) = &started {
            lock(&self.held).insert(source.clone(), Vec::new());
        }
        let outcome = execute(&self.web, self.client, &self.device, call).await;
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

struct Writer<'a> {
    web: &'a Web,
    headers: &'a HeaderMap,
    calls: &'a Calls,
    sink: &'a mut SplitSink<WebSocket, Message>,
}

impl Writer<'_> {
    async fn run(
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
    ) -> Result<std::convert::Infallible, End> {
        self.send_hello().await?;
        let mut ping = every(self.web.timing.ping);
        let mut renew = every(self.web.timing.renew);
        loop {
            tokio::select! {
                // Pings first: a constant stream of frames must not starve them.
                biased;
                _ = ping.tick() => self.send_message(Message::Ping(Default::default())).await?,
                _ = renew.tick() => self.renew().await?,
                Some(reply) = replies.recv() => {
                    let released = self.calls.release(&reply);
                    self.send(reply.frame).await?;
                    drop(reply.slot);
                    for frame in released {
                        self.send(frame).await?;
                    }
                }
                frame = frames.recv() => {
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

    async fn renew(&mut self) -> Result<(), End> {
        let device = Auth::device(&self.web.app, self.headers).await;
        device.map(|_| ()).ok_or(End::Revoked)
    }

    async fn send_hello(&mut self) -> Result<(), End> {
        let hello = hello(&self.web.app, self.calls.device.access)
            .await
            .map_err(|error| {
                tracing::error!("could not read the first snapshot: {error}");
                End::Failed
            })?;
        self.send(ServerFrame::Hello(Box::new(hello))).await
    }

    async fn send(&mut self, frame: ServerFrame) -> Result<(), End> {
        let Some(frame) = visible_to(self.calls.device.access, frame) else {
            return Ok(());
        };
        let text = serde_json::to_string(&frame).map_err(|error| {
            tracing::error!("could not encode a frame: {error}");
            End::Failed
        })?;
        self.send_message(Message::text(text)).await
    }

    async fn send_message(&mut self, message: Message) -> Result<(), End> {
        match timeout(self.web.timing.silence, self.sink.send(message)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(End::Gone),
            Err(_) => Err(End::Silent),
        }
    }
}

/// Ticks after each full period, not at once.
fn every(period: Duration) -> tokio::time::Interval {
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
    })
}

/// Settings leave the server without the agents' secrets, whoever receives them. A device
/// that only watches is not told about terminals, whose titles are commands, nor what the
/// commands of a project are.
fn visible_to(access: Access, mut frame: ServerFrame) -> Option<ServerFrame> {
    let watches = access == Access::ReadOnly;
    match &mut frame {
        ServerFrame::Hello(hello) => {
            hello.settings = hello.settings.for_client(access);
            if watches {
                hello.terminals.clear();
                hello.projects.iter_mut().for_each(hide_commands);
            }
        }
        ServerFrame::Shell { change } => match change {
            ShellChange::Settings { settings } => *settings = settings.for_client(access),
            ShellChange::Project { project } if watches => hide_commands(project),
            ShellChange::Terminal { .. } | ShellChange::TerminalRemoved { .. } if watches => {
                return None;
            }
            _ => {}
        },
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
    use rustycrew_proto::rpc::*;

    #[test]
    fn unknown_calls_are_answered_and_noise_is_not() {
        assert!(parse(r#"{"id":1,"call":{"method":"ping","params":{}}}"#).is_ok());
        let unknown = parse(r#"{"id":2,"call":{"method":"fly","params":{}}}"#);
        let Err(Some((2, error))) = unknown else {
            panic!("{unknown:?}")
        };
        assert_eq!(error.code, ErrorCode::Invalid);
        for noise in ["", "{}", "[]", "null", r#"{"id":-1}"#, "{\"id\":1"] {
            assert_eq!(parse(noise), Err(None), "{noise}");
        }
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
        ] {
            let frame = shell(change);
            assert_eq!(visible_to(Access::ReadOnly, frame.clone()), None);
            assert_eq!(visible_to(Access::Full, frame.clone()), Some(frame));
        }
    }
}
