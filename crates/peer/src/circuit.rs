//! One client and one machine: the handshake, then the streams inside the session.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
};

use crate::{
    credit::{Allowance, Side},
    event::{Event, Fault, Misuse},
    frame::{CloseCode, Frame, OpenRequest, Purpose, Versions, data_header},
    keys::{MachineSecret, Proof},
    limits::{
        BODY_BUFFER, CIRCUIT_CREDIT, LANE_FRAMES_PER_REQUEST_FRAME, MAX_ABOUT, MAX_BODY, MAX_HEAD,
        MAX_MESSAGE, MAX_STREAMS, REQUEST_WINDOW, TAG_BYTES,
    },
    noise::{Candidate, Context, Goal, Initiator, Refused, Responder, Session},
    stream::{
        self, Assembler, Body, FIRST_REQUEST, INNER_HEADER, Inner, Lane, Outbox, Refusal, ResetCode,
    },
};

/// Taken bytes are granted again by steps, since a grant for each frame would double their
/// number. The smaller window has the smaller step: what waits for a step is lost to a download.
const CREDIT_STEP: u32 = CIRCUIT_CREDIT / 4;
const WINDOW_STEP: u32 = REQUEST_WINDOW / 8;
const MAX_REQUESTS: usize = MAX_STREAMS - Lane::ALL.len();
/// Resets and grants kept for a peer that stopped granting credit.
const MAX_CONTROL: usize = 256;

enum State {
    /// Client: `OPEN` is sent.
    Dialing(Goal),
    /// Client: the first message is sent.
    Greeting(Initiator),
    /// Client: the device has to sign.
    Signing(Session),
    /// Client: the machine has to decide.
    Proved(Session),
    /// Machine: the first message has to come.
    Answering(Responder),
    /// Machine: the signature has to come.
    Doubting(Session, Option<String>),
    /// Machine: its driver has to decide.
    Judging(Session),
    Open(Session),
    Closed,
}

impl State {
    fn session(&mut self) -> Option<&mut Session> {
        match self {
            Self::Signing(session)
            | Self::Proved(session)
            | Self::Doubting(session, _)
            | Self::Judging(session)
            | Self::Open(session) => Some(session),
            Self::Dialing(_) | Self::Greeting(_) | Self::Answering(_) | Self::Closed => None,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Dialing(_) => "dialing",
            Self::Greeting(_) => "greeting",
            Self::Signing(_) => "signing",
            Self::Proved(_) => "proved",
            Self::Answering(_) => "answering",
            Self::Doubting(..) => "doubting",
            Self::Judging(_) => "judging",
            Self::Open(_) => "open",
            Self::Closed => "closed",
        }
    }
}

struct Request {
    /// Until the head has come.
    head: Option<Assembler>,
    received: usize,
    /// Bytes given to the driver that it has not taken yet.
    untaken: u32,
    all_received: bool,
    /// This side may send a body: always for a client, after its head for a machine.
    answered: bool,
    /// The other end knows this stream.
    known: bool,
    queued: usize,
    body: Body,
}

impl Request {
    fn new(side: Side) -> Self {
        Self {
            head: Some(Assembler::new(MAX_HEAD)),
            received: 0,
            untaken: 0,
            all_received: false,
            answered: side == Side::Client,
            known: side == Side::Machine,
            queued: 0,
            body: Body::default(),
        }
    }
}

/// One end of a circuit. It lives in a [`crate::Link`], which feeds it frames and takes them.
pub struct Circuit {
    number: u32,
    side: Side,
    versions: Versions,
    version: u32,
    state: State,
    closing: Option<CloseCode>,
    events: VecDeque<Event>,
    /// `OPEN` and handshake messages, whole.
    ready: VecDeque<Vec<u8>>,
    /// Inner frames that go before any stream.
    control: VecDeque<Vec<u8>>,
    credit_out: Allowance,
    credit_in: Allowance,
    /// Bytes received and not granted again.
    held: u32,
    window_out: Allowance,
    window_in: Allowance,
    window_held: u32,
    outboxes: [Outbox; 3],
    assemblers: [Assembler; 3],
    requests: BTreeMap<u32, Request>,
    /// Requests, from the one whose turn is next.
    turn: VecDeque<u32>,
    /// Highest number of a request so far.
    last_request: u32,
    /// Frames of lanes since the last one of a request.
    streak: u32,
}

/// Only the state: no key, code or content.
impl fmt::Debug for Circuit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Circuit")
            .field("number", &self.number)
            .field("side", &self.side)
            .field("state", &self.state.name())
            .field("requests", &self.requests.len())
            .finish_non_exhaustive()
    }
}

impl Circuit {
    fn new(number: u32, side: Side, versions: Versions, state: State) -> Self {
        Self {
            number,
            side,
            versions,
            version: 0,
            state,
            closing: None,
            events: VecDeque::new(),
            ready: VecDeque::new(),
            control: VecDeque::new(),
            credit_out: Allowance::circuit(),
            credit_in: Allowance::circuit(),
            held: 0,
            window_out: Allowance::new(REQUEST_WINDOW),
            window_in: Allowance::new(REQUEST_WINDOW),
            window_held: 0,
            outboxes: Default::default(),
            assemblers: [(); 3].map(|()| Assembler::new(MAX_MESSAGE)),
            requests: BTreeMap::new(),
            turn: VecDeque::new(),
            last_request: FIRST_REQUEST - 1,
            streak: 0,
        }
    }

    pub(crate) fn dial(number: u32, versions: Versions, goal: Goal, target: String) -> Self {
        let request = OpenRequest {
            versions,
            purpose: goal.purpose(),
            target,
        };
        let mut circuit = Self::new(number, Side::Client, versions, State::Dialing(goal));
        circuit.send_open(&request.encode());
        circuit
    }

    pub(crate) fn answer(
        number: u32,
        versions: Versions,
        request: &OpenRequest,
        secret: &MachineSecret,
        codes: Vec<Candidate>,
    ) -> Self {
        let mut circuit = Self::new(number, Side::Machine, versions, State::Closed);
        // Also when nothing fits, so that the client can say which side is too old.
        circuit.send_open(&versions.encode());
        let begun = circuit.agree(request.versions).and_then(|()| {
            let context = Context {
                purpose: request.purpose,
                client: request.versions,
                machine: versions,
            };
            Responder::new(secret, codes, &context).map_err(|Refused| Fault::Internal)
        });
        match begun {
            Ok(responder) => circuit.state = State::Answering(responder),
            Err(fault) => circuit.fail(fault),
        }
        circuit
    }

    fn agree(&mut self, theirs: Versions) -> Result<(), Fault> {
        let ours = self.versions;
        self.version = ours.agree(theirs).ok_or(Fault::Versions { ours, theirs })?;
        Ok(())
    }

    fn send_open(&mut self, payload: &[u8]) {
        let circuit = self.number;
        self.ready
            .push_back(Frame::Open { circuit, payload }.encode());
    }

    fn send_handshake(&mut self, message: &[u8]) -> Result<(), Fault> {
        self.credit_out.spend(message.len())?;
        let mut frame = data_header(self.number, message.len());
        frame.extend_from_slice(message);
        self.ready.push_back(frame);
        Ok(())
    }

    // What the driver asks.

    /// Client: answers [`Event::Sign`].
    pub fn prove(&mut self, proof: &Proof) -> Result<(), Misuse> {
        if proof.about.len() > MAX_ABOUT {
            return Err(Misuse::Size);
        }
        match std::mem::replace(&mut self.state, State::Closed) {
            State::Signing(session) => {
                self.state = State::Proved(session);
                self.control.push_back(stream::prove(proof));
                Ok(())
            }
            other => {
                self.state = other;
                Err(Misuse::NotNow)
            }
        }
    }

    /// Machine: accepts the device of [`Event::Proven`] and opens the streams. `about` is what
    /// the machine says of itself, such as its name.
    pub fn admit(&mut self, about: &[u8]) -> Result<(), Misuse> {
        if about.len() > MAX_ABOUT {
            return Err(Misuse::Size);
        }
        match std::mem::replace(&mut self.state, State::Closed) {
            State::Judging(session) => {
                self.state = State::Open(session);
                self.control.push_back(stream::admit(about));
                Ok(())
            }
            other => {
                self.state = other;
                Err(Misuse::NotNow)
            }
        }
    }

    /// Machine: turns the device away, at the handshake or at any time after it. Whatever was
    /// waiting to be sent is dropped.
    pub fn refuse(&mut self, refusal: Refusal) -> Result<(), Misuse> {
        if self.side != Side::Machine {
            return Err(Misuse::WrongSide);
        }
        if !matches!(self.state, State::Judging(_) | State::Open(_)) || self.closing.is_some() {
            return Err(Misuse::NotNow);
        }
        self.drop_streams();
        self.control.push_back(stream::refuse(refusal));
        self.closing = Some(CloseCode::Done);
        Ok(())
    }

    /// Ends the circuit at once. Nothing that waits is sent.
    pub fn close(&mut self, code: CloseCode) {
        if !matches!(self.state, State::Closed) {
            self.drop_streams();
            self.state = State::Closed;
            self.closing = Some(code);
        }
    }

    /// Whether the streams are open.
    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Open(_)) && self.closing.is_none()
    }

    /// Whether the handshake is still going on, which [`crate::HANDSHAKE_TIME`] limits.
    pub fn is_unfinished(&self) -> bool {
        !matches!(self.state, State::Open(_) | State::Closed)
    }

    /// Queues a message of 1 to [`MAX_MESSAGE`] bytes. There is no other limit here: a driver
    /// looks at [`Self::waiting`] and stops adding when the other end stopped reading.
    pub fn send(&mut self, lane: Lane, message: Vec<u8>) -> Result<(), Misuse> {
        self.check_open()?;
        if message.is_empty() || message.len() > MAX_MESSAGE {
            return Err(Misuse::Size);
        }
        self.outboxes[lane as usize].push(message);
        Ok(())
    }

    /// Bytes of a lane that no frame has carried yet.
    pub fn waiting(&self, lane: Lane) -> usize {
        self.outboxes[lane as usize].waiting()
    }

    /// Client: starts a request and returns its stream. Its body follows, then
    /// [`Self::end`], which a request without body needs too.
    pub fn request(&mut self, head: &[u8]) -> Result<u32, Misuse> {
        self.check_open()?;
        if self.side != Side::Client {
            return Err(Misuse::WrongSide);
        }
        check_head(head)?;
        if self.requests.len() >= MAX_REQUESTS {
            return Err(Misuse::TooMany);
        }
        let stream = self.last_request.checked_add(1).ok_or(Misuse::TooMany)?;
        self.last_request = stream;
        let mut request = Request::new(Side::Client);
        request.body.push_head(head);
        self.requests.insert(stream, request);
        self.turn.push_back(stream);
        Ok(stream)
    }

    /// Machine: starts the answer to a request. Its body follows, then [`Self::end`].
    pub fn respond(&mut self, stream: u32, head: &[u8]) -> Result<(), Misuse> {
        self.check_open()?;
        check_head(head)?;
        let request = self.requests.get_mut(&stream).ok_or(Misuse::NoStream)?;
        if request.answered {
            return Err(Misuse::NotNow);
        }
        request.answered = true;
        request.body.push_head(head);
        Ok(())
    }

    /// Bytes that [`Self::body`] would accept now. It grows again as frames leave.
    pub fn body_room(&self, stream: u32) -> usize {
        self.requests
            .get(&stream)
            .filter(|request| request.answered && !request.body.is_ending())
            .map_or(0, |request| {
                BODY_BUFFER.saturating_sub(request.body.waiting())
            })
    }

    /// Queues the start of `bytes` and returns how many were accepted.
    pub fn body(&mut self, stream: u32, bytes: &[u8]) -> Result<usize, Misuse> {
        let room = self.body_room(stream);
        let request = self.sending(stream)?;
        let accepted = room.min(bytes.len());
        if request.queued + accepted > MAX_BODY {
            return Err(Misuse::Size);
        }
        request.queued += accepted;
        request.body.push(&bytes[..accepted]);
        Ok(accepted)
    }

    /// Says that the body is whole.
    pub fn end(&mut self, stream: u32) -> Result<(), Misuse> {
        self.sending(stream)?.body.end();
        Ok(())
    }

    /// Gives back to the sender the room of `bytes` of [`Event::Body`]. All requests share one
    /// window, so one that is never taken nor reset ends up stopping the others.
    pub fn take(&mut self, stream: u32, bytes: usize) {
        if let Some(request) = self.requests.get_mut(&stream) {
            let taken = u32::try_from(bytes)
                .unwrap_or(u32::MAX)
                .min(request.untaken);
            request.untaken -= taken;
            self.window_held += taken;
            self.settle(stream);
        }
    }

    /// Gives up a request, in both directions. Unknown and finished ones are left alone.
    pub fn reset(&mut self, stream: u32, code: ResetCode) {
        if self.drop_request(stream) {
            self.control.push_back(stream::reset(stream, code));
        }
    }

    fn check_open(&self) -> Result<(), Misuse> {
        self.is_open().then_some(()).ok_or(Misuse::NotNow)
    }

    fn sending(&mut self, stream: u32) -> Result<&mut Request, Misuse> {
        self.check_open()?;
        let request = self.requests.get_mut(&stream).ok_or(Misuse::NoStream)?;
        if !request.answered || request.body.is_ending() {
            return Err(Misuse::NotNow);
        }
        Ok(request)
    }

    // What the other end sends.

    pub(crate) fn receive(&mut self, frame: &Frame<'_>) {
        if matches!(self.state, State::Closed) || self.closing.is_some() {
            return;
        }
        let outcome = match *frame {
            Frame::Open { payload, .. } => self.on_open(payload),
            Frame::Data { payload, .. } => self.on_data(payload),
            Frame::Credit { bytes, .. } => self.credit_out.grant(bytes).map_err(Fault::from),
            Frame::Close { code, .. } => {
                self.drop_streams();
                self.state = State::Closed;
                self.events.push_back(Event::Closed(code));
                Ok(())
            }
            Frame::Hello(_) | Frame::Welcome(_) | Frame::Ping { .. } | Frame::Pong => Ok(()),
        };
        if let Err(fault) = outcome {
            self.fail(fault);
        }
    }

    fn fail(&mut self, fault: Fault) {
        self.close(fault.code());
        // A state that was being left counts as closed already.
        self.closing = Some(fault.code());
        self.drop_streams();
        self.events.push_back(Event::Failed(fault));
    }

    fn on_open(&mut self, payload: &[u8]) -> Result<(), Fault> {
        let State::Dialing(goal) = std::mem::replace(&mut self.state, State::Closed) else {
            return Err(Fault::Protocol("a circuit is opened twice"));
        };
        let (theirs, _) =
            Versions::decode(payload).ok_or(Fault::Protocol("the versions make no sense"))?;
        self.agree(theirs)?;
        let context = Context {
            purpose: goal.purpose(),
            client: self.versions,
            machine: theirs,
        };
        let (initiator, hello) =
            Initiator::start(&goal, &context).map_err(|Refused| Fault::Handshake)?;
        self.send_handshake(&hello)?;
        self.state = State::Greeting(initiator);
        Ok(())
    }

    fn on_data(&mut self, payload: &[u8]) -> Result<(), Fault> {
        self.credit_in.spend(payload.len())?;
        self.held += payload.len() as u32;
        if let State::Open(session) = &mut self.state {
            let clear = session.open(payload).map_err(|Refused| Fault::Altered)?;
            return self.on_inner(&clear);
        }
        // Any early return below leaves the circuit closed.
        match std::mem::replace(&mut self.state, State::Closed) {
            State::Greeting(initiator) => {
                let (session, machine) = initiator
                    .finish(payload)
                    .map_err(|Refused| Fault::Handshake)?;
                self.events.push_back(Event::Sign {
                    challenge: session.challenge().clone(),
                    machine,
                });
                self.state = State::Signing(session);
            }
            State::Answering(responder) => {
                let (session, answer, code) = responder
                    .answer(payload)
                    .map_err(|Refused| Fault::Handshake)?;
                self.send_handshake(&answer)?;
                self.state = State::Doubting(session, code);
            }
            State::Doubting(mut session, code) => {
                let clear = session.open(payload).map_err(|Refused| Fault::Altered)?;
                let Some(Inner::Prove(proof)) = Inner::decode(&clear) else {
                    return Err(Fault::Proof);
                };
                if !proof.device.verifies(session.challenge(), &proof.signature) {
                    return Err(Fault::Proof);
                }
                self.events.push_back(Event::Proven {
                    device: proof.device,
                    about: proof.about,
                    code,
                });
                self.state = State::Judging(session);
            }
            State::Proved(mut session) => {
                let clear = session.open(payload).map_err(|Refused| Fault::Altered)?;
                match Inner::decode(&clear) {
                    Some(Inner::Admit(about)) => {
                        self.events.push_back(Event::Open {
                            version: self.version,
                            about: about.to_vec(),
                        });
                        self.state = State::Open(session);
                    }
                    Some(Inner::Refuse(refusal)) => self.events.push_back(Event::Refused(refusal)),
                    _ => return Err(Fault::Protocol("no answer to the proof")),
                }
            }
            State::Dialing(_) | State::Signing(_) | State::Judging(_) => {
                return Err(Fault::Protocol("a message out of turn"));
            }
            State::Open(_) | State::Closed => {}
        }
        Ok(())
    }

    fn on_inner(&mut self, clear: &[u8]) -> Result<(), Fault> {
        let frame = Inner::decode(clear).ok_or(Fault::Protocol("an unknown inner frame"))?;
        match frame {
            Inner::Lane(lane, mut bytes) => {
                while !bytes.is_empty() {
                    let message = self.assemblers[lane as usize].push(&mut bytes)?;
                    self.events
                        .extend(message.map(|bytes| Event::Message { lane, bytes }));
                }
                Ok(())
            }
            Inner::Request {
                stream,
                bytes,
                last,
            } => self.on_request(stream, bytes, last),
            Inner::Reset { stream, code } => {
                if stream > self.last_request {
                    return Err(Fault::Protocol("a reset of nothing"));
                }
                match self.requests.get(&stream) {
                    Some(request) if !request.known => Err(Fault::Protocol("a reset of nothing")),
                    Some(_) => {
                        self.drop_request(stream);
                        self.events.push_back(Event::Reset { stream, code });
                        Ok(())
                    }
                    None => Ok(()),
                }
            }
            Inner::Window(bytes) => Ok(self.window_out.grant(bytes)?),
            Inner::Refuse(refusal) if self.side == Side::Client => {
                self.drop_streams();
                self.state = State::Closed;
                self.events.push_back(Event::Refused(refusal));
                Ok(())
            }
            Inner::Prove(_) | Inner::Admit(_) | Inner::Refuse(_) => {
                Err(Fault::Protocol("a handshake frame after the handshake"))
            }
        }
    }

    fn on_request(&mut self, stream: u32, bytes: &[u8], last: bool) -> Result<(), Fault> {
        self.window_in.spend(bytes.len())?;
        if stream > self.last_request {
            if self.side == Side::Client {
                return Err(Fault::Protocol("an answer to nothing"));
            }
            self.last_request = stream;
            if self.requests.len() < MAX_REQUESTS {
                self.requests.insert(stream, Request::new(Side::Machine));
                self.turn.push_back(stream);
            } else if self.control.len() < MAX_CONTROL {
                self.control
                    .push_back(stream::reset(stream, ResetCode::Busy));
            } else {
                return Err(Fault::Protocol("too many requests without reading"));
            }
        }
        let Some(request) = self.requests.get_mut(&stream) else {
            // Still on its way when the request ended here.
            self.window_held += bytes.len() as u32;
            return Ok(());
        };
        if !request.known {
            return Err(Fault::Protocol("an answer to nothing"));
        }
        if request.all_received {
            return Err(Fault::Protocol("bytes after the end"));
        }
        let mut body = bytes;
        if let Some(assembler) = &mut request.head {
            match assembler.push(&mut body)? {
                Some(bytes) => {
                    request.head = None;
                    self.events.push_back(Event::Head { stream, bytes });
                }
                None if last => return Err(Fault::Protocol("a request without head")),
                None => {}
            }
        }
        self.window_held += (bytes.len() - body.len()) as u32;
        if !body.is_empty() {
            request.received += body.len();
            request.untaken += body.len() as u32;
            if request.received > MAX_BODY {
                self.reset(stream, ResetCode::TooLarge);
                self.events.push_back(Event::Reset {
                    stream,
                    code: ResetCode::TooLarge,
                });
                return Ok(());
            }
            self.events.push_back(Event::Body {
                stream,
                bytes: body.to_vec(),
            });
        }
        if last {
            request.all_received = true;
            self.events.push_back(Event::End { stream });
            self.settle(stream);
        }
        Ok(())
    }

    /// Forgets a request once both bodies are whole and everything was taken. Until then it
    /// counts, so that short requests cannot pile up in a slow driver.
    fn settle(&mut self, stream: u32) {
        if self.requests.get(&stream).is_some_and(|request| {
            request.all_received && request.untaken == 0 && request.body.is_sent()
        }) {
            self.drop_request(stream);
        }
    }

    /// Returns whether the other end has to hear about it.
    fn drop_request(&mut self, stream: u32) -> bool {
        let Some(request) = self.requests.remove(&stream) else {
            return false;
        };
        self.turn.retain(|other| *other != stream);
        self.window_held += request.untaken;
        request.known
    }

    fn drop_streams(&mut self) {
        self.requests.clear();
        self.turn.clear();
        self.control.clear();
        self.outboxes = Default::default();
        self.assemblers = [(); 3].map(|()| Assembler::new(MAX_MESSAGE));
    }

    // What goes out.

    pub(crate) fn poll_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// Nothing will ever come out of this circuit again.
    pub(crate) fn is_over(&self) -> bool {
        matches!(self.state, State::Closed)
            && self.closing.is_none()
            && self.events.is_empty()
            && self.ready.is_empty()
    }

    /// The next frame, encrypted now: what is urgent when the socket has room goes first,
    /// whatever was queued before it.
    pub(crate) fn poll_frame(&mut self) -> Option<Vec<u8>> {
        if let Some(frame) = self.ready.pop_front() {
            return Some(frame);
        }
        if let Some(code) = self.closing {
            // A refusal goes first, unless the other end left no credit for it.
            if self.state.session().is_some()
                && let Some(frame) = self.poll_control()
            {
                return Some(frame);
            }
            self.closing = None;
            self.state = State::Closed;
            let circuit = self.number;
            return Some(Frame::Close { circuit, code }.encode());
        }
        if matches!(self.state, State::Closed) {
            return None;
        }
        // Only once the driver has read everything, so a driver that stops reading stops the
        // sender after one window.
        if self.events.is_empty() && self.held >= CREDIT_STEP {
            let bytes = std::mem::take(&mut self.held);
            // It was spent before, so it always fits.
            let _ = self.credit_in.grant(bytes);
            let circuit = self.number;
            return Some(Frame::Credit { circuit, bytes }.encode());
        }
        if self.window_held >= WINDOW_STEP {
            let bytes = std::mem::take(&mut self.window_held);
            let _ = self.window_in.grant(bytes);
            self.control.push_back(stream::window(bytes));
        }
        if !self.control.is_empty() {
            return self.poll_control();
        }
        self.poll_stream()
    }

    fn poll_control(&mut self) -> Option<Vec<u8>> {
        let size = self.control.front()?.len();
        if !self.credit_out.fits(size) {
            return None;
        }
        let clear = self.control.pop_front()?;
        self.seal(&clear)
    }

    fn poll_stream(&mut self) -> Option<Vec<u8>> {
        let lane = Lane::ALL.into_iter().find_map(|lane| {
            let size = self.outboxes[lane as usize].next_frame()?;
            Some((lane, size))
        });
        let window = self.window_out.left() as usize;
        let request = self.turn.iter().find_map(|stream| {
            let size = self.requests.get(stream)?.body.next_frame()?;
            (size <= window).then_some((*stream, size))
        });
        let request_due = self.streak >= LANE_FRAMES_PER_REQUEST_FRAME;
        match (lane, request) {
            (Some((lane, size)), None) => self.poll_lane(lane, size),
            (Some((lane, size)), Some(_)) if !request_due => self.poll_lane(lane, size),
            (_, Some((stream, size))) => self.poll_request(stream, size),
            (None, None) => None,
        }
    }

    fn poll_lane(&mut self, lane: Lane, size: usize) -> Option<Vec<u8>> {
        if !self.credit_out.fits(size) {
            return None;
        }
        self.streak = self.streak.saturating_add(1);
        let clear = self.outboxes[lane as usize].take_frame(lane);
        self.seal(&clear)
    }

    fn poll_request(&mut self, stream: u32, size: usize) -> Option<Vec<u8>> {
        if !self.credit_out.fits(INNER_HEADER + size) {
            return None;
        }
        self.window_out.spend(size).ok()?;
        let request = self.requests.get_mut(&stream)?;
        request.known = true;
        let clear = request.body.take_frame(stream);
        self.streak = 0;
        self.turn.retain(|other| *other != stream);
        self.turn.push_back(stream);
        self.settle(stream);
        self.seal(&clear)
    }

    fn seal(&mut self, clear: &[u8]) -> Option<Vec<u8>> {
        let mut frame = data_header(self.number, clear.len() + TAG_BYTES);
        let sealed = self
            .credit_out
            .spend(clear.len() + TAG_BYTES)
            .map_err(Fault::from)
            .and_then(|()| {
                let session = self.state.session().ok_or(Fault::Internal)?;
                session
                    .seal(clear, &mut frame)
                    .map_err(|Refused| Fault::Internal)
            });
        match sealed {
            Ok(()) => Some(frame),
            Err(fault) => {
                self.fail(fault);
                self.poll_frame()
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn seal_for_test(&mut self, clear: &[u8]) -> Vec<u8> {
        self.seal(clear).expect("an open circuit")
    }

    /// Hears a frame that has already been opened. After a fault, which it returns, everything
    /// starts again with the same session: a handshake is too slow to repeat for each input.
    #[cfg(test)]
    pub(crate) fn hear_for_test(&mut self, clear: &[u8]) -> Option<Fault> {
        let fault = self.on_inner(clear).err()?;
        let state = std::mem::replace(&mut self.state, State::Closed);
        *self = Self::new(self.number, self.side, self.versions, state);
        Some(fault)
    }

    #[cfg(test)]
    pub(crate) fn held_for_test(&self) -> (usize, usize) {
        (self.control.len(), self.requests.len())
    }
}

fn check_head(head: &[u8]) -> Result<(), Misuse> {
    (1..=MAX_HEAD)
        .contains(&head.len())
        .then_some(())
        .ok_or(Misuse::Size)
}

/// The purpose is what a machine checks before it looks for codes.
impl OpenRequest {
    /// Whether the machine has to give its codes to [`crate::Link::answer`].
    pub fn needs_codes(&self) -> bool {
        self.purpose == Purpose::Pair
    }
}
