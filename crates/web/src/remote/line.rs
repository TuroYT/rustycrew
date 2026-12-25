//! One encrypted connection to a machine: messages and requests on a circuit of a Connect
//! server. There is no socket and no clock in here but those it is given, so that tests can be
//! the other end.

use crate::net::http;
use crate::net::link::{Outbox, Running};
use crate::net::request::{self, Answer, AnswerHead};
use futures_channel::{mpsc, oneshot};
use futures_util::future::{Either, select};
use futures_util::stream::LocalBoxStream;
use futures_util::{Stream, StreamExt};
use rustycrew_peer::{
    Challenge, CloseCode, Event, Fault, Goal, Greeting, Lane, Link, LinkError, LinkEvent,
    MachineKey, Misuse, PING_EVERY, Proof, Refusal, ResetCode, SILENCE, Side, Versions,
};
use rustycrew_proto::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

/// Bytes that may wait in the socket. More would put a keystroke behind an upload.
const BACKLOG: u32 = 64 * 1024;
/// How soon a full socket is looked at again, in milliseconds. No event tells when it empties.
const AGAIN: u32 = 15;
const CHUNK: u64 = 32 * 1024;

/// The sending half of a socket. Dropping it closes the socket.
pub trait Wire {
    fn send(&self, bytes: &[u8]) -> bool;
    /// Bytes given to it that have not left.
    fn backlog(&self) -> u32;
}

/// An open socket to a relay.
pub struct Socket {
    pub wire: Box<dyn Wire>,
    /// Ends with the socket.
    pub incoming: LocalBoxStream<'static, Vec<u8>>,
}

/// Why there is no connection to the machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lost {
    /// The socket broke, or what came through it made no sense.
    Dropped,
    /// This page and the Connect server share no version.
    Relay,
    /// This page and the machine share no version, and this one is too old.
    Machine(rustycrew_proto::Side),
    /// The machine itself said no.
    Refused(Refusal),
    /// Neither the code nor the key that was used fits the machine.
    WrongKey,
    /// The Connect server ended it.
    Closed(CloseCode),
    /// This browser could not do its part.
    Here(String),
}

impl From<LinkError> for Lost {
    fn from(error: LinkError) -> Self {
        match error {
            LinkError::Versions { .. } => Self::Relay,
            LinkError::Frame(_) | LinkError::Protocol(_) => Self::Dropped,
        }
    }
}

/// How the circuit ended, if this event says that it did.
fn ending(event: &Event) -> Option<Lost> {
    Some(match event {
        Event::Refused(refusal) => Lost::Refused(*refusal),
        Event::Closed(CloseCode::Handshake) | Event::Failed(Fault::Handshake) => Lost::WrongKey,
        Event::Closed(code) => Lost::Closed(*code),
        Event::Failed(Fault::Versions { ours, theirs }) => {
            let old = if theirs.newest < ours.oldest {
                rustycrew_proto::Side::Server
            } else {
                rustycrew_proto::Side::Client
            };
            Lost::Machine(old)
        }
        Event::Failed(_) => Lost::Dropped,
        _ => return None,
    })
}

/// A part of the answer to a request.
enum Part {
    Head(Vec<u8>),
    Body(Vec<u8>),
    End,
    Reset(ResetCode),
}

struct Inner {
    link: RefCell<Link>,
    circuit: u32,
    /// Gone once the line has ended.
    wire: RefCell<Option<Box<dyn Wire>>>,
    frames: RefCell<Option<mpsc::UnboundedSender<ServerFrame>>>,
    requests: RefCell<HashMap<u32, mpsc::UnboundedSender<Part>>>,
    /// Requests that wait to send more.
    room: RefCell<Vec<oneshot::Sender<()>>>,
    ping_every: Cell<u16>,
    /// Tells the driver that frames wait for a full socket.
    kick: mpsc::UnboundedSender<()>,
}

/// An open circuit. Clones share it.
#[derive(Clone)]
pub struct Line(Rc<Inner>);

/// Connects to the machine `target` of the Connect server. `prove` signs for this browser.
pub async fn enter(
    mut socket: Socket,
    goal: Goal,
    target: &str,
    instance: [u8; 16],
    prove: impl AsyncFnOnce(Challenge, MachineKey) -> Result<Proof, String>,
) -> Result<(Line, Frames), Lost> {
    let greeting = Greeting {
        versions: Versions::CURRENT,
        instance,
        ping_every: PING_EVERY.as_secs() as u16,
    };
    let mut link = Link::dial(Side::Client, greeting);
    let unusable = |error: Misuse| Lost::Here(error.to_string());
    let circuit = link.open(goal, target).map_err(unusable)?;
    let mut prove = Some(prove);
    let mut ping_every = greeting.ping_every;
    loop {
        while let Some(frame) = link.poll_frame() {
            if !socket.wire.send(&frame) {
                return Err(Lost::Dropped);
            }
        }
        let bytes = socket.incoming.next().await.ok_or(Lost::Dropped)?;
        link.receive(&bytes)?;
        while let Some(event) = link.poll_event() {
            let event = match event {
                LinkEvent::Greeted(greeting) => {
                    ping_every = greeting.ping_every;
                    continue;
                }
                LinkEvent::PingEvery(every) => {
                    ping_every = every;
                    continue;
                }
                LinkEvent::Circuit { event, .. } => event,
                LinkEvent::Asked { .. } => continue,
            };
            match event {
                Event::Open { .. } => {
                    let (kick, kicked) = mpsc::unbounded();
                    let (sender, frames) = mpsc::unbounded();
                    let line = Line(Rc::new(Inner {
                        link: RefCell::new(link),
                        circuit,
                        wire: RefCell::new(Some(socket.wire)),
                        frames: RefCell::new(Some(sender)),
                        requests: RefCell::default(),
                        room: RefCell::default(),
                        ping_every: Cell::new(ping_every),
                        kick,
                    }));
                    // What the machine said right after it opened.
                    line.0.take_events();
                    let frames = Frames {
                        inner: line.0.clone(),
                        frames,
                        driven_by: Some((socket.incoming, kicked)),
                        driver: None,
                    };
                    return Ok((line, frames));
                }
                Event::Sign { challenge, machine } => {
                    let Some(prove) = prove.take() else {
                        return Err(Lost::Dropped);
                    };
                    let proof = prove(challenge, machine).await.map_err(Lost::Here)?;
                    let circuit = link.circuit(circuit).map_err(unusable)?;
                    circuit.prove(&proof).map_err(unusable)?;
                }
                event => {
                    if let Some(lost) = ending(&event) {
                        return Err(lost);
                    }
                }
            }
        }
    }
}

type Driven = (
    LocalBoxStream<'static, Vec<u8>>,
    mpsc::UnboundedReceiver<()>,
);

/// What the machine says. The line works from the first look at it, and ends with it.
pub struct Frames {
    inner: Rc<Inner>,
    frames: mpsc::UnboundedReceiver<ServerFrame>,
    driven_by: Option<Driven>,
    driver: Option<Running>,
}

impl Stream for Frames {
    type Item = ServerFrame;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<ServerFrame>> {
        if let Some((incoming, kicked)) = self.driven_by.take() {
            let work = drive(self.inner.clone(), incoming, kicked);
            self.driver = Some(Running::start(work));
        }
        self.frames.poll_next_unpin(context)
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.inner.end();
    }
}

/// Moves bytes between the socket and the link until one of them ends.
async fn drive(
    inner: Rc<Inner>,
    mut incoming: LocalBoxStream<'static, Vec<u8>>,
    mut kicked: mpsc::UnboundedReceiver<()>,
) {
    use crate::clock::now;
    let mut last_ping = now();
    let mut heard = now();
    while !inner.is_over() {
        let congested = inner.flush();
        let ping_in = last_ping + 1000 * Millis::from(inner.ping_every.get()) - now();
        let wait = if congested {
            AGAIN
        } else {
            ping_in.max(0) as u32
        };
        let pause = select(gloo_timers::future::TimeoutFuture::new(wait), kicked.next());
        match select(incoming.next(), pause).await {
            Either::Left((Some(bytes), _)) => {
                heard = now();
                inner.receive(&bytes);
            }
            Either::Left((None, _)) => inner.end(),
            Either::Right(_) => {}
        }
        let silence = 1000 * Millis::from(inner.ping_every.get()) * 2;
        if now() - heard > silence.max(SILENCE.as_millis() as Millis) {
            inner.end();
        }
        if now() - last_ping >= 1000 * Millis::from(inner.ping_every.get()) {
            last_ping = now();
            inner.link.borrow_mut().ping(None);
        }
    }
}

impl Inner {
    fn is_over(&self) -> bool {
        self.wire.borrow().is_none()
    }

    /// Sends what waits, as far as the socket has room. Returns whether some is left.
    fn flush(&self) -> bool {
        let sent = {
            let wire = self.wire.borrow();
            let Some(wire) = &*wire else {
                return false;
            };
            loop {
                if wire.backlog() >= BACKLOG {
                    break Ok(true);
                }
                let Some(frame) = self.link.borrow_mut().poll_frame() else {
                    break Ok(false);
                };
                if !wire.send(&frame) {
                    break Err(());
                }
            }
        };
        self.make_room();
        sent.unwrap_or_else(|()| {
            self.end();
            false
        })
    }

    /// Same as [`Self::flush`], for a caller that does not come back to it.
    fn push(&self) {
        if self.flush() {
            let _ = self.kick.unbounded_send(());
        }
    }

    fn make_room(&self) {
        for waiting in self.room.take() {
            let _ = waiting.send(());
        }
    }

    fn receive(&self, bytes: &[u8]) {
        let received = self.link.borrow_mut().receive(bytes);
        self.take_events();
        if received.is_err() {
            self.push();
            self.end();
        }
    }

    fn take_events(&self) {
        loop {
            let event = self.link.borrow_mut().poll_event();
            match event {
                None => break,
                Some(LinkEvent::PingEvery(every)) => self.ping_every.set(every),
                Some(LinkEvent::Circuit { event, .. }) => self.on_event(event),
                Some(LinkEvent::Greeted(_) | LinkEvent::Asked { .. }) => {}
            }
        }
        self.make_room();
    }

    fn on_event(&self, event: Event) {
        if ending(&event).is_some() {
            return self.end();
        }
        match event {
            Event::Message { bytes, .. } => self.on_message(&bytes),
            Event::Head { stream, bytes } => self.about(stream, Part::Head(bytes)),
            Event::Body { stream, bytes } => self.about(stream, Part::Body(bytes)),
            Event::End { stream } => {
                self.about(stream, Part::End);
                self.requests.borrow_mut().remove(&stream);
            }
            Event::Reset { stream, code } => {
                self.about(stream, Part::Reset(code));
                self.requests.borrow_mut().remove(&stream);
            }
            _ => {}
        }
    }

    fn on_message(&self, bytes: &[u8]) {
        match serde_json::from_slice(bytes) {
            Ok(frame) => {
                if let Some(frames) = &*self.frames.borrow() {
                    let _ = frames.unbounded_send(frame);
                }
            }
            // Carrying on would leave the screen silently out of date.
            Err(error) => {
                leptos::logging::error!("unreadable frame: {error}");
                self.end();
            }
        }
    }

    fn about(&self, stream: u32, part: Part) {
        if let Some(request) = self.requests.borrow().get(&stream) {
            let _ = request.unbounded_send(part);
        }
    }

    /// Says goodbye if anyone is there, closes the socket and fails what still waits.
    fn end(&self) {
        let Some(wire) = self.wire.take() else {
            return;
        };
        let mut link = self.link.borrow_mut();
        link.close(self.circuit, CloseCode::Done);
        while let Some(frame) = link.poll_frame() {
            if !wire.send(&frame) {
                break;
            }
        }
        drop(link);
        drop(wire);
        self.frames.take();
        self.requests.take();
        self.room.take();
    }
}

impl Outbox for Line {
    fn send(&self, frame: &str) -> bool {
        let queued = {
            let mut link = self.0.link.borrow_mut();
            let circuit = link.circuit(self.0.circuit);
            circuit.and_then(|circuit| circuit.send(Lane::Main, frame.as_bytes().to_vec()))
        };
        if queued.is_ok() {
            self.0.push();
        }
        queued.is_ok() && !self.0.is_over()
    }

    fn close(&self) {
        self.0.end();
    }
}

impl Line {
    /// Asks the machine for something, with a body of `size` bytes that is read piece by piece.
    /// `sent` is told how many bytes have left. Dropping this gives the request up.
    pub async fn request(
        &self,
        (method, path): (&str, &str),
        size: u64,
        read: impl AsyncFn(u64, u64) -> Result<Vec<u8>, RpcError>,
        sent: impl Fn(u64),
    ) -> Result<Answer, RpcError> {
        if size > MAX_ATTACHMENT_BYTES as u64 {
            return Err(request::too_large());
        }
        let head = request::head(method, path)?;
        let request = loop {
            match Request::start(self.0.clone(), head.as_bytes()) {
                Ok(request) => break request,
                // One of the others ends sooner or later.
                Err(Misuse::TooMany) => self.0.next_room().await?,
                Err(_) => return Err(http::unreachable()),
            }
        };
        request.run(size, read, sent).await
    }
}

impl Inner {
    /// Waits until something moved on the line. Fails when it has ended.
    async fn next_room(&self) -> Result<(), RpcError> {
        if self.is_over() {
            return Err(http::unreachable());
        }
        let (room, waiting) = oneshot::channel();
        self.room.borrow_mut().push(room);
        waiting.await.map_err(|_| http::unreachable())
    }
}

/// A request under way. Dropping it before its end gives it up.
struct Request {
    inner: Rc<Inner>,
    stream: u32,
    parts: mpsc::UnboundedReceiver<Part>,
}

impl Drop for Request {
    fn drop(&mut self) {
        let unfinished = self.inner.requests.borrow_mut().remove(&self.stream);
        if unfinished.is_some() {
            self.with(|circuit| circuit.reset(self.stream, ResetCode::Cancelled));
            self.inner.push();
        }
    }
}

impl Request {
    fn start(inner: Rc<Inner>, head: &[u8]) -> Result<Self, Misuse> {
        if inner.is_over() {
            return Err(Misuse::NoCircuit);
        }
        let stream = inner
            .link
            .borrow_mut()
            .circuit(inner.circuit)?
            .request(head)?;
        let (sender, parts) = mpsc::unbounded();
        inner.requests.borrow_mut().insert(stream, sender);
        Ok(Self {
            inner,
            stream,
            parts,
        })
    }

    /// Does something with the circuit, which may be gone.
    fn with<T>(&self, act: impl FnOnce(&mut rustycrew_peer::Circuit) -> T) -> Option<T> {
        let mut link = self.inner.link.borrow_mut();
        link.circuit(self.inner.circuit).ok().map(act)
    }

    async fn run(
        mut self,
        size: u64,
        read: impl AsyncFn(u64, u64) -> Result<Vec<u8>, RpcError>,
        sent: impl Fn(u64),
    ) -> Result<Answer, RpcError> {
        let mut read_to = 0;
        let mut whole = false;
        let mut head = None::<AnswerHead>;
        let mut body = Vec::new();
        loop {
            // An answer before the end means that the rest is not wanted.
            while !whole && head.is_none() {
                let room = self.with(|circuit| circuit.body_room(self.stream));
                let room = room.unwrap_or_default() as u64;
                let to = size.min(read_to + CHUNK);
                if room < to - read_to {
                    break;
                }
                if read_to < to {
                    let bytes = read(read_to, to).await?;
                    match self.with(|circuit| circuit.body(self.stream, &bytes)) {
                        Some(Err(Misuse::Size)) => return Err(request::too_large()),
                        Some(Ok(_)) => {}
                        // It was answered meanwhile. The parts say how.
                        _ => whole = true,
                    }
                    read_to = to;
                }
                if read_to == size && !whole {
                    let _ = self.with(|circuit| circuit.end(self.stream));
                    whole = true;
                }
                self.inner.push();
                sent(read_to);
            }
            let part = if whole || head.is_some() {
                self.parts.next().await
            } else {
                let inner = self.inner.clone();
                match select(self.parts.next(), std::pin::pin!(inner.next_room())).await {
                    Either::Left((part, _)) => part,
                    Either::Right((moved, _)) => {
                        moved?;
                        continue;
                    }
                }
            };
            match part {
                None => return Err(http::unreachable()),
                Some(Part::Head(json)) => head = Some(AnswerHead::read(&json)?),
                Some(Part::Body(bytes)) => {
                    if body.len() + bytes.len() > MAX_ATTACHMENT_BYTES {
                        return Err(request::too_large());
                    }
                    let _ = self.with(|circuit| circuit.take(self.stream, bytes.len()));
                    self.inner.push();
                    body.extend(bytes);
                }
                Some(Part::End) => {
                    let head = head.ok_or_else(http::unreadable)?;
                    return Ok(Answer { head, body });
                }
                Some(Part::Reset(ResetCode::TooLarge)) => return Err(request::too_large()),
                Some(Part::Reset(ResetCode::Busy)) => return Err(request::too_many()),
                Some(Part::Reset(_)) => return Err(http::unreachable()),
            }
        }
    }
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
