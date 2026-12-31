//! What a browser does: one WebSocket, a copy of the state kept up to date by the frames
//! that arrive, and calls.
//!
//! It is stricter than a browser. A gap, a change for something unknown or bytes that come
//! twice are kept in [`State::faults`], and every wait fails on them.

use super::PATIENCE;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{
    SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use rustycrew_proto::{
    rpc::{Call, FoldersUntrusted, ProjectAdd, Rpc, ThreadSubscribe},
    *,
};
use serde_json::Value;
use std::collections::HashMap;
use tokio::{
    net::TcpStream,
    sync::{Mutex, oneshot, watch},
    task::JoinHandle,
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error, Message, client::IntoClientRequest},
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The HTTP status a connection was refused with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused(pub u16);

pub struct State {
    pub hello: Hello,
    pub threads: HashMap<ThreadId, ThreadView>,
    /// Everything a watched terminal printed.
    pub terminals: HashMap<TerminalId, Vec<u8>>,
    /// The last picture of each page that is watched, and how many came.
    pub pictures: HashMap<BrowserTabId, (u64, BrowserFrame)>,
    /// Where the bytes of a terminal start.
    offsets: HashMap<TerminalId, u64>,
    pub lagged: u32,
    pub faults: Vec<String>,
    /// Code and reason, once the connection is over. Zero when it broke.
    pub closed: Option<(u16, String)>,
}

/// A call under way, and what its reply starts.
struct Waiting {
    call: Call,
    reply: oneshot::Sender<Outcome>,
}

type Calls = std::sync::Arc<std::sync::Mutex<HashMap<u64, Waiting>>>;

pub struct Client {
    pub token: String,
    sink: Mutex<(u64, SplitSink<Socket, Message>)>,
    calls: Calls,
    state: watch::Receiver<State>,
    reader: JoinHandle<()>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl Client {
    pub async fn connect(address: &str, token: &str) -> Result<Self, Refused> {
        let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
        let headers = request.headers_mut();
        headers.insert("Origin", format!("http://{address}").parse().unwrap());
        headers.insert("Authorization", format!("Bearer {token}").parse().unwrap());
        let connected = timeout(PATIENCE, connect_async(request)).await;
        let socket = match connected.expect("the server answers") {
            Ok((socket, _)) => socket,
            Err(Error::Http(response)) => return Err(Refused(response.status().as_u16())),
            Err(error) => panic!("{error}"),
        };
        let (sink, mut stream) = socket.split();
        let hello = match next(&mut stream).await {
            Ok(ServerFrame::Hello(hello)) => *hello,
            other => panic!("the first frame is not the state: {other:?}"),
        };
        let (writer, state) = watch::channel(State::new(hello));
        let calls = Calls::default();
        let reader = tokio::spawn(read(stream, writer, calls.clone()));
        Ok(Self {
            token: token.to_owned(),
            sink: Mutex::new((0, sink)),
            calls,
            state,
            reader,
        })
    }

    pub async fn call<R: Rpc>(&self, call: R) -> R::Output {
        let call = call.into_call();
        let name = call.name();
        match self.raw(call).await {
            Outcome::Ok(value) => serde_json::from_value(value).unwrap(),
            Outcome::Err(error) => panic!("{name} failed: {error:?}"),
        }
    }

    /// Adds a folder as a person does who trusts it.
    pub async fn trust(&self, path: &str) -> Project {
        let paths = vec![path.to_owned()];
        let mut asked = self.call(FoldersUntrusted { paths }).await;
        let (path, trust) = (path.to_owned(), asked.remove(0));
        self.call(ProjectAdd { path, trust }).await
    }

    /// For calls that must be refused.
    pub async fn refused<R: Rpc>(&self, call: R) -> RpcError {
        self.raw_error(call.into_call()).await
    }

    pub async fn raw_error(&self, call: Call) -> RpcError {
        let name = call.name();
        match self.raw(call).await {
            Outcome::Ok(value) => panic!("{name} was not refused: {value}"),
            Outcome::Err(error) => error,
        }
    }

    pub async fn raw(&self, call: Call) -> Outcome {
        let name = call.name();
        let reply = self.send(call).await;
        match timeout(PATIENCE, reply).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) => panic!("{name}: the connection ended before the answer"),
            Err(_) => panic!("{name} was not answered"),
        }
    }

    /// Sends a call without waiting for its answer.
    pub async fn send(&self, call: Call) -> oneshot::Receiver<Outcome> {
        let (reply, answer) = oneshot::channel();
        let mut sink = self.sink.lock().await;
        sink.0 += 1;
        let id = sink.0;
        let frame = ClientFrame { id, call };
        let text = serde_json::to_string(&frame).unwrap();
        let call = frame.call;
        self.calls
            .lock()
            .unwrap()
            .insert(id, Waiting { call, reply });
        sink.1.send(Message::text(text)).await.unwrap();
        answer
    }

    /// Text that may not be a call at all.
    pub async fn send_text(&self, text: String) {
        // The server may close while it is still being written.
        let _ = self.sink.lock().await.1.send(Message::text(text)).await;
    }

    pub fn read<T>(&self, look: impl FnOnce(&State) -> T) -> T {
        look(&self.state.borrow())
    }

    /// Waits until `look` finds something. Fails on any fault of the stream.
    pub async fn until<T>(&self, what: &str, look: impl Fn(&State) -> Option<T>) -> T {
        let mut state = self.state.clone();
        let found = async {
            loop {
                {
                    let state = state.borrow_and_update();
                    assert!(state.faults.is_empty(), "{:?}", state.faults);
                    if let Some(found) = look(&state) {
                        return found;
                    }
                    if let Some(closed) = &state.closed {
                        panic!("the connection ended while waiting for {what}: {closed:?}");
                    }
                }
                let _ = state.changed().await;
            }
        };
        match timeout(PATIENCE, found).await {
            Ok(found) => found,
            Err(_) => panic!("waited too long for {what}\n{}", self.describe()),
        }
    }

    pub async fn until_closed(&self) -> (u16, String) {
        self.until("the server to close the connection", |state| {
            state.closed.clone()
        })
        .await
    }

    fn describe(&self) -> String {
        self.read(|state| {
            let threads = state.threads.values().map(|view| {
                let last = view.items.iter().rev().take(5).collect::<Vec<_>>();
                format!(
                    "{:?}\n  turns {:?}\n  requests {:?}\n  queue {:?}\n  last items {last:?}",
                    view.thread,
                    view.turns.last(),
                    view.requests,
                    view.queue
                )
            });
            let pages = state.hello.browser_tabs.iter().map(|tab| {
                let last = state.pictures.get(&tab.id).map(|(_, frame)| frame.number);
                format!("{tab:?}\n  last picture {last:?}")
            });
            threads.chain(pages).collect::<Vec<_>>().join("\n")
        })
    }
}

/// Following a thread.
impl Client {
    pub async fn follow(&self, thread: &ThreadId) -> ThreadView {
        let id = thread.clone();
        self.call(ThreadSubscribe { id }).await
    }

    pub fn view(&self, thread: &ThreadId) -> ThreadView {
        self.read(|state| state.threads[thread].clone())
    }

    /// Waits for something in a thread this client follows.
    pub async fn until_in<T>(
        &self,
        thread: &ThreadId,
        what: &str,
        look: impl Fn(&ThreadView) -> Option<T>,
    ) -> T {
        self.until(what, |state| look(state.threads.get(thread)?))
            .await
    }

    /// Waits until turn number `ordinal` is over, its files are compared and the thread is
    /// at rest.
    pub async fn turn_end(&self, thread: &ThreadId, ordinal: u32) -> Turn {
        let what = format!("the end of turn {ordinal}");
        self.until_in(thread, &what, |view| {
            let turn = view.turns.iter().find(|turn| turn.ordinal == ordinal)?;
            let over = turn.status != TurnStatus::Running && turn.checkpoint != Checkpoint::Pending;
            over.then(|| turn.clone())
        })
        .await
    }

    pub async fn request(&self, thread: &ThreadId) -> Request {
        self.until_in(thread, "a request of the agent", |view| {
            view.requests.first().cloned()
        })
        .await
    }

    /// The copy built from changes is what the server would tell a new client: nothing was
    /// lost, doubled or put elsewhere.
    pub async fn check_copy(&self, other: &Client, thread: &ThreadId) {
        let fresh = other.follow(thread).await;
        let what = "both copies to be at the same point";
        let copy = self
            .until_in(thread, what, |view| {
                (view.seq >= fresh.seq).then(|| view.clone())
            })
            .await;
        assert_eq!(copy.seq, fresh.seq, "the thread is at rest");
        assert_eq!(copy.turns, fresh.turns);
        assert_eq!(copy.requests, fresh.requests);
        assert_eq!(copy.queue, fresh.queue);
        let skipped = copy.items.len() - fresh.items.len();
        assert_eq!(copy.items[skipped..], fresh.items);
    }
}

/// Everything the agent answered in a turn, in order.
pub fn assistant_text(view: &ThreadView, turn: &TurnId) -> String {
    let of_turn = view
        .items
        .iter()
        .filter(|item| item.turn_id.as_ref() == Some(turn));
    let texts = of_turn.filter_map(|item| match &item.body {
        ItemBody::Assistant { text, .. } => Some(text.as_str()),
        _ => None,
    });
    texts.collect::<Vec<_>>().join("\n")
}

/// The next frame, or why there is none.
async fn next(stream: &mut SplitStream<Socket>) -> Result<ServerFrame, (u16, String)> {
    loop {
        match stream.next().await {
            Some(Ok(Message::Text(text))) => return Ok(serde_json::from_str(&text).unwrap()),
            Some(Ok(Message::Close(Some(frame)))) => {
                return Err((frame.code.into(), frame.reason.to_string()));
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(other)) => return Err((0, format!("unexpected {other:?}"))),
            Some(Err(error)) => return Err((0, error.to_string())),
            None => return Err((0, "ended".into())),
        }
    }
}

async fn read(mut stream: SplitStream<Socket>, state: watch::Sender<State>, calls: Calls) {
    loop {
        match next(&mut stream).await {
            Ok(ServerFrame::Reply { id, outcome }) => {
                let waiting = calls.lock().unwrap().remove(&id);
                let Some(Waiting { call, reply }) = waiting else {
                    state.send_modify(|state| state.fault(format!("a second answer to {id}")));
                    continue;
                };
                if let Outcome::Ok(value) = &outcome {
                    state.send_modify(|state| state.answered(&call, value));
                }
                // The test may not care about the answer.
                let _ = reply.send(outcome);
            }
            Ok(frame) => state.send_modify(|state| state.apply(frame)),
            Err(end) => {
                state.send_modify(|state| state.closed = Some(end));
                // Whoever waits for an answer learns that none comes.
                calls.lock().unwrap().clear();
                return;
            }
        }
    }
}

impl State {
    fn new(hello: Hello) -> Self {
        Self {
            hello,
            threads: HashMap::new(),
            terminals: HashMap::new(),
            pictures: HashMap::new(),
            offsets: HashMap::new(),
            lagged: 0,
            faults: Vec::new(),
            closed: None,
        }
    }

    fn fault(&mut self, what: String) {
        self.faults.push(what);
    }

    pub fn thread(&self, id: &ThreadId) -> Option<&Thread> {
        self.hello.threads.iter().find(|thread| thread.id == *id)
    }

    pub fn terminal(&self, id: &TerminalId) -> Option<&TerminalInfo> {
        let mut terminals = self.hello.terminals.iter();
        terminals.find(|terminal| terminal.id == *id)
    }

    pub fn page(&self, id: &BrowserTabId) -> Option<&BrowserTab> {
        self.hello.browser_tabs.iter().find(|tab| tab.id == *id)
    }

    pub fn terminal_text(&self, id: &TerminalId) -> String {
        let bytes = self.terminals.get(id).map_or(&[][..], Vec::as_slice);
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// Before the next frame is read, as the changes that follow build on it.
    fn answered(&mut self, call: &Call, value: &Value) {
        match call {
            Call::ThreadSubscribe(call) => {
                let view = serde_json::from_value(value.clone()).unwrap();
                self.threads.insert(call.id.clone(), view);
            }
            Call::ThreadUnsubscribe(call) => {
                self.threads.remove(&call.id);
            }
            Call::TerminalAttach(call) => {
                let replay: rpc::TerminalReplay = serde_json::from_value(value.clone()).unwrap();
                let bytes = STANDARD.decode(replay.data).unwrap();
                self.terminals.insert(call.id.clone(), bytes);
                self.offsets.insert(call.id.clone(), replay.offset);
            }
            _ => {}
        }
    }

    fn apply(&mut self, frame: ServerFrame) {
        match frame {
            ServerFrame::Hello(hello) => self.hello = *hello,
            ServerFrame::Shell { change } => self.shell(change),
            ServerFrame::Thread {
                thread_id,
                seq,
                change,
            } => self.thread_change(&thread_id, seq, change),
            ServerFrame::Terminal {
                terminal_id,
                event: TerminalEvent::Output { offset, data },
            } => self.output(&terminal_id, offset, &data),
            ServerFrame::Browser { tab_id, frame } => {
                let count = self.pictures.get(&tab_id).map_or(0, |(count, _)| *count);
                self.pictures.insert(tab_id, (count + 1, frame));
            }
            ServerFrame::Lagged => {
                self.lagged += 1;
                // As the contract says: everything has to be asked for again.
                self.threads.clear();
            }
            ServerFrame::Reply { .. }
            | ServerFrame::Terminal { .. }
            | ServerFrame::Dictation { .. }
            | ServerFrame::GitProgress { .. } => {}
            ServerFrame::Unknown => panic!("the server sent a frame it does not know"),
        }
    }

    fn shell(&mut self, change: ShellChange) {
        let hello = &mut self.hello;
        match change {
            ShellChange::Project { project } => put(&mut hello.projects, project, |p| &p.id),
            ShellChange::ProjectRemoved { id } => hello.projects.retain(|p| p.id != id),
            ShellChange::Thread { thread } => {
                if let Some(view) = self.threads.get_mut(&thread.id) {
                    view.thread = thread.clone();
                }
                put(&mut hello.threads, thread, |t| &t.id);
            }
            ShellChange::ThreadRemoved { id } => hello.threads.retain(|t| t.id != id),
            ShellChange::Agents { agents } => hello.agents = agents,
            ShellChange::Settings { settings } => hello.settings = settings,
            ShellChange::Schedules { schedules } => hello.schedules = schedules,
            ShellChange::Terminal { terminal } => put(&mut hello.terminals, terminal, |t| &t.id),
            ShellChange::TerminalRemoved { id } => hello.terminals.retain(|t| t.id != id),
            ShellChange::BrowserTab { tab } => put(&mut hello.browser_tabs, tab, |t| &t.id),
            ShellChange::BrowserTabRemoved { id } => hello.browser_tabs.retain(|t| t.id != id),
            ShellChange::DictationKey { set } => hello.dictation_key = set,
            ShellChange::Unknown => panic!("the server sent a change it does not know"),
        }
    }

    fn thread_change(&mut self, id: &ThreadId, seq: u64, change: ThreadChange) {
        let lagged = self.lagged > 0;
        let Some(view) = self.threads.get_mut(id) else {
            if !lagged {
                self.fault(format!("a change of {id}, which is not followed"));
            }
            return;
        };
        if seq != view.seq + 1 {
            let last = view.seq;
            return self.fault(format!("change {seq} of {id} came after {last}"));
        }
        view.seq = seq;
        if let Err(fault) = change_view(view, change) {
            self.fault(fault);
        }
    }

    fn output(&mut self, id: &TerminalId, offset: u64, data: &str) {
        let (Some(bytes), Some(start)) = (self.terminals.get_mut(id), self.offsets.get(id)) else {
            return self.fault(format!("output of {id}, which is not watched"));
        };
        let end = start + bytes.len() as u64;
        if offset != end {
            return self.fault(format!("output of {id} at {offset} came after {end}"));
        }
        bytes.extend(STANDARD.decode(data).unwrap());
    }
}

fn put<T, K: PartialEq>(all: &mut Vec<T>, new: T, key: impl Fn(&T) -> &K) {
    match all.iter_mut().find(|known| key(known) == key(&new)) {
        Some(known) => *known = new,
        None => all.push(new),
    }
}

fn change_view(view: &mut ThreadView, change: ThreadChange) -> Result<(), String> {
    match change {
        ThreadChange::Turn { turn } => put(&mut view.turns, turn, |turn| &turn.id),
        ThreadChange::Item { item } => {
            put(&mut view.items, item, |item| &item.id);
            view.items.sort_by_key(|item| item.ordinal);
        }
        ThreadChange::Append { item_id, text } => {
            // Rows of a long thread that this client was never given may still change.
            let Some(item) = view.items.iter_mut().find(|item| item.id == item_id) else {
                return Err(format!("text for the unknown row {item_id}"));
            };
            let known = item.body.text_mut();
            known.ok_or("text for a row without any")?.push_str(&text);
        }
        ThreadChange::ItemsRemoved { ids } => {
            view.items.retain(|item| !ids.contains(&item.id));
            view.crew.forget(&ids);
        }
        ThreadChange::TurnsRemoved { ids } => view.turns.retain(|turn| !ids.contains(&turn.id)),
        ThreadChange::Request { request } => {
            put(&mut view.requests, request, |request| &request.id);
        }
        ThreadChange::RequestClosed { id } => view.requests.retain(|request| request.id != id),
        ThreadChange::Queue { queue } => view.queue = queue,
        ThreadChange::Crew { crew } => view.crew.apply(crew),
        ThreadChange::Unknown => return Err("a change this version does not know".into()),
    }
    Ok(())
}
