//! The way to a machine through the core of the app, which holds the keys and the sockets. It
//! connects again by itself: this side only follows.

use super::frames::{self, FromCore, Part, State};
use crate::net::http::{self, Purpose};
use crate::net::link::{Channel, Content, Link, Outbox, Refusal, Task};
use futures_channel::{mpsc, oneshot};
use futures_util::{FutureExt, StreamExt};
use rustycrew_proto::*;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, BlobPropertyBag};

/// Bytes of one upload that may wait in the core.
const ROOM: usize = 256 * 1024;
const CHUNK: usize = 64 * 1024;
/// Failed tries that a file sits through. The first may have begun in the background, where
/// Android lets no app reach the network.
const TRIES: u8 = 2;

/// What this side last heard of the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Core {
    /// It does nothing for this page until it is asked.
    Idle,
    Busy,
    Open,
}

type Settled = Result<Channel, Refusal>;

struct Inner {
    /// Sends a binary message to the core.
    post: Box<dyn Fn(Vec<u8>)>,
    /// Asks for a connection, or for a try right now.
    ask: Box<dyn Fn()>,
    core: Cell<Core>,
    /// Counts connections, so that an old one cannot speak on a new one.
    epoch: Cell<u32>,
    frames: RefCell<Option<mpsc::UnboundedSender<ServerFrame>>>,
    /// Opened before anyone asked for it.
    ready: RefCell<Option<Channel>>,
    waiting: RefCell<Option<oneshot::Sender<Settled>>>,
    requests: RefCell<HashMap<u32, mpsc::UnboundedSender<Part>>>,
    last_id: Cell<u32>,
    /// Files that wait for a connection, with the tries they have left.
    held: RefCell<Vec<(u8, oneshot::Sender<()>)>>,
}

#[derive(Clone)]
pub struct Native(Rc<Inner>);

impl Native {
    pub fn new(post: impl Fn(Vec<u8>) + 'static, ask: impl Fn() + 'static) -> Self {
        Self(Rc::new(Inner {
            post: Box::new(post),
            ask: Box::new(ask),
            core: Cell::new(Core::Idle),
            epoch: Cell::new(0),
            frames: RefCell::default(),
            ready: RefCell::default(),
            waiting: RefCell::default(),
            requests: RefCell::default(),
            last_id: Cell::new(0),
            held: RefCell::default(),
        }))
    }

    /// Takes one message of the core, and gives back the state it tells, if it does.
    pub fn receive(&self, frame: &[u8]) -> Option<State> {
        match FromCore::read(frame)? {
            FromCore::Message(bytes) => self.message(bytes),
            // A call was too large to leave. Which one is not said, so all of them fail.
            FromCore::About(0, _) => self.0.end(Core::Idle),
            FromCore::About(id, part) => {
                let requests = self.0.requests.borrow();
                if let Some(request) = requests.get(&id) {
                    let _ = request.unbounded_send(part);
                }
            }
            FromCore::State(state) => {
                self.follow(&state);
                return Some(state);
            }
        }
        None
    }

    fn message(&self, bytes: &[u8]) {
        let frames = self.0.frames.borrow().clone();
        let Some(frames) = frames else {
            return;
        };
        match serde_json::from_slice(bytes) {
            Ok(frame) => {
                let _ = frames.unbounded_send(frame);
            }
            // Carrying on would leave the screen silently out of date.
            Err(error) => {
                leptos::logging::error!("unreadable frame: {error}");
                self.0.end(Core::Idle);
            }
        }
    }

    fn follow(&self, state: &State) {
        match state {
            State::Connecting => self.0.end(Core::Busy),
            State::Open { .. } => {
                self.0.end(Core::Open);
                let channel = self.channel();
                self.0.settle(Ok(channel));
                for (_, held) in self.0.held.take() {
                    let _ = held.send(());
                }
            }
            State::Waiting {
                retry_in_ms,
                problem,
            } => {
                self.0.end(Core::Idle);
                self.0.held.borrow_mut().retain_mut(|(tries, _)| {
                    *tries -= 1;
                    *tries > 0
                });
                self.0.settle(Err(Refusal::Later {
                    wait_ms: *retry_in_ms,
                    problem: problem.clone(),
                }));
            }
            State::Ended { .. } => {
                self.0.end(Core::Idle);
                self.0.held.take();
                self.0.settle(Err(Refusal::Unpaired));
            }
        }
    }

    fn channel(&self) -> Channel {
        let (sender, frames) = mpsc::unbounded();
        self.0.frames.replace(Some(sender));
        Channel {
            outbox: Rc::new(Open {
                inner: self.0.clone(),
                epoch: self.0.epoch.get(),
            }),
            frames: frames.boxed_local(),
        }
    }
}

impl Inner {
    /// Ends the open connection, if any, and what waits for it.
    fn end(&self, next: Core) {
        self.core.set(next);
        self.epoch.set(self.epoch.get().wrapping_add(1));
        self.frames.take();
        self.ready.take();
        self.requests.take();
    }

    /// Waits for a connection. Choosing a file puts the app in the background, which cuts it:
    /// the file is there a moment before the machine is again.
    async fn opened(&self) -> Result<(), RpcError> {
        if self.core.get() == Core::Open {
            return Ok(());
        }
        let (open, opened) = oneshot::channel();
        self.held.borrow_mut().push((TRIES, open));
        opened.await.map_err(|_| http::unreachable())
    }

    fn settle(&self, settled: Settled) {
        let unheard = match self.waiting.take() {
            Some(waiting) => waiting.send(settled).err(),
            None => Some(settled),
        };
        if let Some(Ok(channel)) = unheard {
            self.ready.replace(Some(channel));
        }
    }
}

/// One connection.
struct Open {
    inner: Rc<Inner>,
    epoch: u32,
}

impl Open {
    fn is_current(&self) -> bool {
        self.inner.core.get() == Core::Open && self.inner.epoch.get() == self.epoch
    }
}

impl Outbox for Open {
    fn send(&self, frame: &str) -> bool {
        if self.is_current() {
            (self.inner.post)(frames::message(frame));
        }
        self.is_current()
    }

    fn close(&self) {
        if self.is_current() {
            self.inner.end(Core::Idle);
        }
    }
}

#[derive(Serialize)]
struct RequestHead<'a> {
    method: &'a str,
    path: &'a str,
}

#[derive(Debug, Deserialize)]
struct AnswerHead {
    status: u16,
    #[serde(default)]
    content_type: Option<String>,
}

struct Answer {
    head: AnswerHead,
    body: Vec<u8>,
}

impl Answer {
    fn text(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.body)
    }
}

/// A request under way. Dropping it before its end gives it up.
struct Request {
    inner: Rc<Inner>,
    id: u32,
    parts: mpsc::UnboundedReceiver<Part>,
    over: bool,
}

impl Drop for Request {
    fn drop(&mut self) {
        let known = self.inner.requests.borrow_mut().remove(&self.id).is_some();
        if known && !self.over {
            (self.inner.post)(frames::reset(self.id));
        }
    }
}

impl Request {
    fn start(inner: Rc<Inner>, method: &str, path: &str) -> Result<Self, RpcError> {
        if inner.core.get() != Core::Open {
            return Err(http::unreachable());
        }
        let head = serde_json::to_string(&RequestHead { method, path })
            .map_err(|error| RpcError::new(ErrorCode::Internal, error.to_string()))?;
        let id = inner.last_id.get().wrapping_add(1).max(1);
        inner.last_id.set(id);
        let (sender, parts) = mpsc::unbounded();
        inner.requests.borrow_mut().insert(id, sender);
        (inner.post)(frames::head(id, &head));
        Ok(Self {
            inner,
            id,
            parts,
            over: false,
        })
    }

    /// Sends `size` bytes, read piece by piece, and waits for the whole answer. `sent` is told
    /// how many bytes have left.
    async fn run(
        mut self,
        size: u64,
        read: impl AsyncFn(u64, u64) -> Result<Vec<u8>, RpcError>,
        sent: impl Fn(u64),
    ) -> Result<Answer, RpcError> {
        let (mut read_to, mut gone) = (0, 0);
        let mut whole = false;
        let mut head = None::<AnswerHead>;
        let mut body = Vec::new();
        loop {
            // An answer before the end means that the rest is not wanted.
            while !whole && head.is_none() && (read_to - gone) as usize + CHUNK <= ROOM {
                let to = size.min(read_to + CHUNK as u64);
                if read_to < to {
                    let bytes = read(read_to, to).await?;
                    (self.inner.post)(frames::body(self.id, &bytes));
                }
                read_to = to;
                if read_to == size {
                    whole = true;
                    (self.inner.post)(frames::end(self.id));
                }
            }
            match self.parts.next().await {
                None => return Err(http::unreachable()),
                Some(Part::Taken(bytes)) => {
                    gone = (gone + u64::from(bytes)).min(read_to);
                    sent(gone);
                }
                Some(Part::Head(json)) => {
                    let read = serde_json::from_slice(&json);
                    head = Some(read.map_err(|_| http::unreadable())?);
                }
                Some(Part::Body(bytes)) => {
                    if body.len() + bytes.len() > MAX_ATTACHMENT_BYTES {
                        return Err(http::failure(413, "", Purpose::Other));
                    }
                    (self.inner.post)(frames::taken(self.id, bytes.len() as u32));
                    body.extend(bytes);
                }
                Some(Part::End) => {
                    self.over = true;
                    let head = head.ok_or_else(http::unreadable)?;
                    return Ok(Answer { head, body });
                }
                Some(Part::Reset(code)) => {
                    self.over = true;
                    return Err(refused(code));
                }
            }
        }
    }
}

fn refused(code: u8) -> RpcError {
    match code {
        1 => http::failure(413, "", Purpose::Other),
        2 => RpcError::new(
            ErrorCode::Conflict,
            "Too many files are on their way. Try again in a moment.",
        ),
        _ => http::unreachable(),
    }
}

async fn nothing(_: u64, _: u64) -> Result<Vec<u8>, RpcError> {
    Ok(Vec::new())
}

async fn part_of(file: &Blob, from: u64, to: u64) -> Result<Vec<u8>, RpcError> {
    let unreadable = |_| {
        RpcError::new(
            ErrorCode::Invalid,
            "The file could not be read. Attach it again.",
        )
    };
    let part = file.slice_with_f64_and_f64(from as f64, to as f64);
    let bytes = JsFuture::from(part.map_err(unreadable)?.array_buffer()).await;
    Ok(js_sys::Uint8Array::new(&bytes.map_err(unreadable)?).to_vec())
}

impl Link for Native {
    fn connect(&self) -> Task<Settled> {
        let inner = self.0.clone();
        async move {
            if let Some(channel) = inner.ready.take() {
                return Ok(channel);
            }
            let (waiting, settled) = oneshot::channel();
            inner.waiting.replace(Some(waiting));
            if inner.core.replace(Core::Busy) != Core::Busy {
                (inner.ask)();
            }
            settled.await.unwrap_or(Err(Refusal::Unreachable))
        }
        .boxed_local()
    }

    /// The core connects again on its own, at once.
    fn returns_by_itself(&self) -> bool {
        true
    }

    /// The screens of the app do it, which also know the address.
    fn pair(&self, _: &str) -> Task<Result<(), RpcError>> {
        let message = "Pair this phone in the list of machines.";
        std::future::ready(Err(RpcError::new(ErrorCode::Invalid, message))).boxed_local()
    }

    fn log_out(&self) -> Task<Result<(), RpcError>> {
        let request = Request::start(self.0.clone(), "POST", "/api/logout");
        async move {
            let answer = request?.run(0, nothing, |_| {}).await?;
            match answer.head.status {
                200..300 => Ok(()),
                status => Err(http::failure(status, &answer.text(), Purpose::Other)),
            }
        }
        .boxed_local()
    }

    fn upload(
        &self,
        name: &str,
        file: &Blob,
        sent: Box<dyn Fn(u64)>,
    ) -> Task<Result<Attachment, RpcError>> {
        let (inner, path, file) = (self.0.clone(), http::upload_path(name), file.clone());
        async move {
            let size = file.size() as u64;
            let read = async |from, to| part_of(&file, from, to).await;
            inner.opened().await?;
            let request = Request::start(inner, "POST", &path)?;
            let answer = request.run(size, read, sent).await?;
            http::answer(answer.head.status, &answer.text(), Purpose::Upload)
        }
        .boxed_local()
    }

    fn fetch(&self, content: &Content) -> Task<Result<Blob, RpcError>> {
        let (inner, path) = (self.0.clone(), content.path());
        async move {
            inner.opened().await?;
            let request = Request::start(inner, "GET", &path)?;
            let answer = request.run(0, nothing, |_| {}).await?;
            if !(200..300).contains(&answer.head.status) {
                let status = answer.head.status;
                return Err(http::failure(status, &answer.text(), Purpose::Other));
            }
            let bytes = js_sys::Uint8Array::from(answer.body.as_slice());
            let options = BlobPropertyBag::new();
            options.set_type(answer.head.content_type.as_deref().unwrap_or_default());
            let parts = js_sys::Array::of1(&bytes);
            Blob::new_with_u8_array_sequence_and_options(&parts, &options)
                .map_err(|_| http::unreadable())
        }
        .boxed_local()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::rpc::{Ping, Rpc};

    /// The core and the shell, by hand.
    #[derive(Default)]
    struct Fake {
        posted: Rc<RefCell<Vec<Vec<u8>>>>,
        asked: Rc<Cell<u32>>,
    }

    impl Fake {
        fn link(&self) -> Native {
            let (posted, asked) = (self.posted.clone(), self.asked.clone());
            Native::new(
                move |frame| posted.borrow_mut().push(frame),
                move || asked.set(asked.get() + 1),
            )
        }

        fn kinds(&self) -> Vec<u8> {
            self.posted.borrow().iter().map(|frame| frame[0]).collect()
        }
    }

    fn say(link: &Native, state: &str) {
        link.receive(&[&[7], state.as_bytes()].concat());
    }

    const CONNECTING: &str = r#"{"state":"connecting"}"#;
    const OPEN: &str = r#"{"state":"open","name":"desk","address":"http://desk:4577"}"#;
    const WAITING: &str = r#"{"state":"waiting","retry_in_ms":500,"problem":"no answer"}"#;

    fn opened(fake: &Fake) -> (Native, Channel) {
        let link = fake.link();
        let mut connecting = link.connect();
        assert!((&mut connecting).now_or_never().is_none());
        say(&link, CONNECTING);
        say(&link, OPEN);
        let channel = connecting.now_or_never().unwrap().ok().unwrap();
        (link, channel)
    }

    fn frame() -> Vec<u8> {
        let text = serde_json::to_string(&ServerFrame::Lagged).unwrap();
        frames::message(&text)
    }

    #[test]
    fn a_page_asks_once_and_gets_the_messages_that_follow() {
        let fake = Fake::default();
        let (link, mut channel) = opened(&fake);
        assert_eq!(fake.asked.get(), 1);
        link.receive(&frame());
        let got = channel.frames.next().now_or_never().flatten();
        assert!(matches!(got, Some(ServerFrame::Lagged)));
        let call = serde_json::to_string(&ClientFrame {
            id: 1,
            call: Ping {}.into_call(),
        });
        assert!(channel.outbox.send(&call.unwrap()));
        assert_eq!(fake.kinds(), [1]);
    }

    #[test]
    fn messages_for_an_older_page_are_dropped() {
        let fake = Fake::default();
        let link = fake.link();
        link.receive(&frame());
        assert!(link.0.ready.borrow().is_none());
    }

    #[test]
    fn a_connection_that_came_back_alone_is_taken_without_asking() {
        let fake = Fake::default();
        let (link, mut channel) = opened(&fake);
        say(&link, CONNECTING);
        assert!(matches!(channel.frames.next().now_or_never(), Some(None)));
        assert!(!channel.outbox.send("{}"));
        say(&link, OPEN);
        // What the old connection says comes too late.
        channel.outbox.close();
        assert!(matches!(link.connect().now_or_never(), Some(Ok(_))));
        assert_eq!(fake.asked.get(), 1);
    }

    #[test]
    fn the_reason_of_a_failure_and_the_wait_are_passed_on() {
        let fake = Fake::default();
        let link = fake.link();
        let connecting = link.connect();
        say(&link, WAITING);
        // It had not been awaited yet, so it asks now.
        let mut connecting = connecting;
        assert!((&mut connecting).now_or_never().is_none());
        say(&link, WAITING);
        let refusal = connecting.now_or_never().unwrap().err().unwrap();
        assert_eq!(
            refusal,
            Refusal::Later {
                wait_ms: 500,
                problem: "no answer".into()
            }
        );
        // The next one asks for a try right now.
        assert!(link.connect().now_or_never().is_none());
        assert_eq!(fake.asked.get(), 2);
        let mut ended = link.connect();
        assert!((&mut ended).now_or_never().is_none());
        say(&link, r#"{"state":"ended","problem":"revoked"}"#);
        let refusal = ended.now_or_never().unwrap().err();
        assert_eq!(refusal, Some(Refusal::Unpaired));
    }

    #[test]
    fn a_connection_that_the_page_closed_is_asked_for_again() {
        let fake = Fake::default();
        let (link, channel) = opened(&fake);
        channel.outbox.close();
        assert!(link.connect().now_or_never().is_none());
        assert_eq!(fake.asked.get(), 2);
    }

    async fn upload(link: &Native, size: u64) -> Result<Answer, RpcError> {
        let read = async |from: u64, to: u64| Ok(vec![0; (to - from) as usize]);
        let request = Request::start(link.0.clone(), "POST", "/api/attachments?name=a")?;
        request.run(size, read, |_| {}).await
    }

    #[test]
    fn an_upload_stays_within_the_room_of_the_core() {
        let fake = Fake::default();
        let (link, _channel) = opened(&fake);
        let mut sending = Box::pin(upload(&link, ROOM as u64 + 1));
        assert!((&mut sending).now_or_never().is_none());
        assert_eq!(fake.kinds(), [2, 3, 3, 3, 3]);
        link.receive(&frames::taken(1, CHUNK as u32));
        assert!((&mut sending).now_or_never().is_none());
        assert_eq!(fake.kinds(), [2, 3, 3, 3, 3, 3, 4]);
        assert_eq!(fake.posted.borrow()[5].len(), 5 + 1);
        link.receive(&frames::head(1, r#"{"status":200}"#));
        link.receive(&frames::body(1, b"ok"));
        link.receive(&frames::end(1));
        let answer = sending.now_or_never().unwrap().unwrap();
        assert_eq!((answer.head.status, &*answer.text()), (200, "ok"));
        // Read bytes are given back, and nothing is given up.
        assert_eq!(fake.kinds().last(), Some(&6));
    }

    #[test]
    fn an_empty_body_ends_at_once_and_a_full_room_exactly() {
        let fake = Fake::default();
        let (link, _channel) = opened(&fake);
        let mut empty = Box::pin(upload(&link, 0));
        assert!((&mut empty).now_or_never().is_none());
        assert_eq!(fake.kinds(), [2, 4]);
        fake.posted.borrow_mut().clear();
        let mut full = Box::pin(upload(&link, ROOM as u64));
        assert!((&mut full).now_or_never().is_none());
        assert_eq!(fake.kinds(), [2, 3, 3, 3, 3, 4]);
    }

    #[test]
    fn an_answer_before_the_end_stops_the_upload() {
        let fake = Fake::default();
        let (link, _channel) = opened(&fake);
        let mut sending = Box::pin(upload(&link, 10 * ROOM as u64));
        assert!((&mut sending).now_or_never().is_none());
        link.receive(&frames::head(1, r#"{"status":413}"#));
        link.receive(&frames::taken(1, ROOM as u32));
        assert!((&mut sending).now_or_never().is_none());
        assert_eq!(fake.kinds(), [2, 3, 3, 3, 3]);
        link.receive(&frames::end(1));
        assert_eq!(sending.now_or_never().unwrap().unwrap().head.status, 413);
    }

    #[test]
    fn requests_end_with_the_connection_and_are_given_up_when_dropped() {
        let fake = Fake::default();
        let (link, _channel) = opened(&fake);
        let mut lost = Box::pin(upload(&link, 0));
        let mut dropped = Box::pin(upload(&link, 0));
        assert!((&mut lost).now_or_never().is_none());
        assert!((&mut dropped).now_or_never().is_none());
        drop(dropped);
        assert_eq!(fake.posted.borrow().last(), Some(&frames::reset(2)));
        let before = fake.posted.borrow().len();
        say(&link, CONNECTING);
        assert!(lost.now_or_never().unwrap().is_err());
        assert!(upload(&link, 0).now_or_never().unwrap().is_err());
        assert_eq!(fake.posted.borrow().len(), before);
    }

    #[test]
    fn a_file_waits_for_the_connection_but_not_for_ever() {
        let fake = Fake::default();
        let link = fake.link();
        let mut lucky = Box::pin(link.0.opened());
        assert!((&mut lucky).now_or_never().is_none());
        say(&link, WAITING);
        say(&link, CONNECTING);
        assert!((&mut lucky).now_or_never().is_none());
        say(&link, OPEN);
        assert_eq!(lucky.now_or_never(), Some(Ok(())));
        assert_eq!(link.0.opened().now_or_never(), Some(Ok(())));
        say(&link, CONNECTING);
        let mut unlucky = Box::pin(link.0.opened());
        assert!((&mut unlucky).now_or_never().is_none());
        say(&link, WAITING);
        assert!((&mut unlucky).now_or_never().is_none());
        say(&link, WAITING);
        assert!(matches!(unlucky.now_or_never(), Some(Err(_))));
        let mut revoked = Box::pin(link.0.opened());
        assert!((&mut revoked).now_or_never().is_none());
        say(&link, r#"{"state":"ended","problem":"revoked"}"#);
        assert!(matches!(revoked.now_or_never(), Some(Err(_))));
    }

    #[test]
    fn an_answer_over_the_limit_is_given_up() {
        let fake = Fake::default();
        let (link, _channel) = opened(&fake);
        let mut reading = Box::pin(upload(&link, 0));
        assert!((&mut reading).now_or_never().is_none());
        link.receive(&frames::head(1, r#"{"status":200}"#));
        link.receive(&frames::body(1, &vec![0; MAX_ATTACHMENT_BYTES]));
        assert!((&mut reading).now_or_never().is_none());
        link.receive(&frames::body(1, b"x"));
        assert!(reading.now_or_never().unwrap().is_err());
        assert_eq!(fake.posted.borrow().last(), Some(&frames::reset(1)));
    }

    #[test]
    fn a_call_too_large_to_leave_fails_the_calls_that_wait() {
        let fake = Fake::default();
        let (link, mut channel) = opened(&fake);
        link.receive(&[5, 0, 0, 0, 0, 1]);
        assert!(matches!(channel.frames.next().now_or_never(), Some(None)));
    }
}
