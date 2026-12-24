//! One socket: the greeting, the pings and the circuits it carries.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
};

use crate::{
    circuit::Circuit,
    credit::Side,
    event::{Event, Misuse},
    frame::{CloseCode, Frame, FrameError, Greeting, OpenRequest, Versions},
    keys::MachineSecret,
    limits::{MAX_CIRCUITS, MAX_TARGET, MAX_UNFINISHED},
    noise::{Candidate, Goal},
};

/// Answers kept for a socket that is not read.
const MAX_WAITING: usize = 1024;

/// The socket has to be closed, after sending what [`Link::poll_frame`] still gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error("no common version: this side speaks {ours:?}, the other {theirs:?}")]
    Versions { ours: Versions, theirs: Versions },
    #[error("the other end broke the protocol: {0}")]
    Protocol(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinkEvent {
    /// The other end answered, or spoke first.
    Greeted(Greeting),
    /// The other end now wants to be pinged every so many seconds, and judged by it.
    PingEvery(u16),
    /// Machine: a client opened a circuit. Call [`Link::answer`].
    Asked {
        circuit: u32,
        request: OpenRequest,
    },
    Circuit {
        circuit: u32,
        event: Event,
    },
}

enum Slot {
    Asked(OpenRequest),
    Live(Box<Circuit>),
}

/// One end of a socket, without the socket. Bytes that arrive go in [`Self::receive`]; then
/// everything [`Self::poll_event`] and [`Self::poll_frame`] give has to be handled, in that
/// order, and again after any other call. Call `poll_frame` only when the socket can take a
/// frame: the choice of the most urgent one is made at that moment.
pub struct Link {
    side: Side,
    dialled: bool,
    greeting: Greeting,
    greeted: bool,
    events: VecDeque<LinkEvent>,
    out: VecDeque<Vec<u8>>,
    pong: bool,
    slots: BTreeMap<u32, Slot>,
    /// Highest circuit number so far. Numbers are never used twice on a socket, so a late frame
    /// cannot reach another circuit.
    last: u32,
    /// The circuit that sent last.
    turn: u32,
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link")
            .field("side", &self.side)
            .field("greeted", &self.greeted)
            .field("circuits", &self.slots.len())
            .finish_non_exhaustive()
    }
}

impl Link {
    /// The end that opened the socket: any client, or a machine that dials Connect.
    pub fn dial(side: Side, greeting: Greeting) -> Self {
        let mut link = Self::new(side, greeting, true);
        link.out.push_back(Frame::Hello(greeting).encode());
        link
    }

    /// The end that accepted the socket: a machine on its `/peer` route.
    pub fn accept(side: Side, greeting: Greeting) -> Self {
        Self::new(side, greeting, false)
    }

    fn new(side: Side, greeting: Greeting, dialled: bool) -> Self {
        Self {
            side,
            dialled,
            greeting,
            greeted: false,
            events: VecDeque::new(),
            out: VecDeque::new(),
            pong: false,
            slots: BTreeMap::new(),
            last: 0,
            turn: 0,
        }
    }

    /// Client: opens a circuit. `target` is the machine's name for Connect, empty on a direct
    /// route.
    pub fn open(&mut self, goal: Goal, target: &str) -> Result<u32, Misuse> {
        if self.side != Side::Client {
            return Err(Misuse::WrongSide);
        }
        if target.len() > MAX_TARGET {
            return Err(Misuse::Size);
        }
        self.forget_finished();
        if self.slots.len() >= MAX_CIRCUITS {
            return Err(Misuse::TooMany);
        }
        let number = self.last.checked_add(1).ok_or(Misuse::TooMany)?;
        self.last = number;
        let circuit = Circuit::dial(number, self.greeting.versions, goal, target.to_owned());
        self.slots.insert(number, Slot::Live(Box::new(circuit)));
        Ok(number)
    }

    /// Machine: answers [`LinkEvent::Asked`]. `codes` are the pairing codes valid now, needed
    /// when [`OpenRequest::needs_codes`]. One may end during the handshake: only taking it at
    /// [`Event::Proven`] decides.
    pub fn answer(
        &mut self,
        circuit: u32,
        secret: &MachineSecret,
        codes: Vec<Candidate>,
    ) -> Result<(), Misuse> {
        match self.slots.get_mut(&circuit) {
            Some(slot) => {
                let Slot::Asked(request) = slot else {
                    return Err(Misuse::NotNow);
                };
                let live = Circuit::answer(circuit, self.greeting.versions, request, secret, codes);
                *slot = Slot::Live(Box::new(live));
                Ok(())
            }
            None => Err(Misuse::NoCircuit),
        }
    }

    pub fn circuit(&mut self, circuit: u32) -> Result<&mut Circuit, Misuse> {
        match self.slots.get_mut(&circuit) {
            Some(Slot::Live(circuit)) => Ok(circuit),
            Some(Slot::Asked(_)) => Err(Misuse::NotNow),
            None => Err(Misuse::NoCircuit),
        }
    }

    /// Closes a circuit in any state, also one that was not answered.
    pub fn close(&mut self, circuit: u32, code: CloseCode) {
        match self.slots.get_mut(&circuit) {
            Some(Slot::Live(circuit)) => circuit.close(code),
            Some(Slot::Asked(_)) => {
                self.slots.remove(&circuit);
                self.out.push_back(Frame::Close { circuit, code }.encode());
            }
            None => {}
        }
    }

    /// Handshakes going on.
    pub fn unfinished(&self) -> usize {
        self.slots
            .values()
            .filter(|slot| match slot {
                Slot::Asked(_) => true,
                Slot::Live(circuit) => circuit.is_unfinished(),
            })
            .count()
    }

    /// Asks the other end for a sign of life. `every` also announces how often this end wants
    /// to be pinged from now on, in seconds.
    pub fn ping(&mut self, every: Option<u16>) {
        self.out.push_back(Frame::Ping { every }.encode());
    }

    /// Takes one binary message of the socket. A fault of one circuit closes that circuit and
    /// comes as an [`Event::Failed`]; an error here is about the whole socket.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        let frame = Frame::decode(bytes)?;
        if !self.greeted {
            return self.on_greeting(&frame);
        }
        match frame {
            Frame::Hello(_) | Frame::Welcome(_) => {
                return Err(LinkError::Protocol("a second greeting"));
            }
            Frame::Ping { every } => {
                self.pong = true;
                self.events.extend(every.map(LinkEvent::PingEvery));
            }
            Frame::Pong => {}
            Frame::Open { circuit, payload } if self.side == Side::Machine => {
                self.on_asked(circuit, payload)?;
            }
            Frame::Open { circuit, .. }
            | Frame::Data { circuit, .. }
            | Frame::Credit { circuit, .. }
            | Frame::Close { circuit, .. } => match self.slots.get_mut(&circuit) {
                Some(Slot::Live(live)) => live.receive(&frame),
                Some(Slot::Asked(_)) if matches!(frame, Frame::Close { .. }) => {
                    self.slots.remove(&circuit);
                    self.events.retain(
                        |event| !matches!(event, LinkEvent::Asked { circuit: asked, .. } if *asked == circuit),
                    );
                }
                Some(Slot::Asked(_)) => {
                    return Err(LinkError::Protocol("a circuit is used before its answer"));
                }
                None if circuit <= self.last => {}
                None => return Err(LinkError::Protocol("an unknown circuit")),
            },
        }
        Ok(())
    }

    fn on_greeting(&mut self, frame: &Frame<'_>) -> Result<(), LinkError> {
        let theirs = match *frame {
            Frame::Welcome(greeting) if self.dialled => greeting,
            Frame::Hello(greeting) if !self.dialled => {
                // Also when no version fits, so that the other end can say which side is too old.
                self.out.push_back(Frame::Welcome(self.greeting).encode());
                greeting
            }
            _ => return Err(LinkError::Protocol("no greeting")),
        };
        let ours = self.greeting.versions;
        ours.agree(theirs.versions).ok_or(LinkError::Versions {
            ours,
            theirs: theirs.versions,
        })?;
        self.greeted = true;
        self.events.push_back(LinkEvent::Greeted(theirs));
        Ok(())
    }

    fn on_asked(&mut self, circuit: u32, payload: &[u8]) -> Result<(), LinkError> {
        if circuit <= self.last {
            return Err(LinkError::Protocol("a circuit number is used twice"));
        }
        self.last = circuit;
        self.forget_finished();
        let code = match OpenRequest::decode(payload) {
            None => CloseCode::Protocol,
            Some(_) if self.slots.len() >= MAX_CIRCUITS || self.unfinished() >= MAX_UNFINISHED => {
                CloseCode::Busy
            }
            Some(request) => {
                self.slots.insert(circuit, Slot::Asked(request.clone()));
                self.events.push_back(LinkEvent::Asked { circuit, request });
                return Ok(());
            }
        };
        if self.out.len() >= MAX_WAITING {
            return Err(LinkError::Protocol("circuits opened without reading"));
        }
        self.out.push_back(Frame::Close { circuit, code }.encode());
        Ok(())
    }

    fn forget_finished(&mut self) {
        self.slots.retain(|_, slot| match slot {
            Slot::Asked(_) => true,
            Slot::Live(circuit) => !circuit.is_over(),
        });
    }

    pub fn poll_event(&mut self) -> Option<LinkEvent> {
        self.events.pop_front().or_else(|| {
            self.slots.iter_mut().find_map(|(number, slot)| match slot {
                Slot::Live(circuit) => circuit.poll_event().map(|event| LinkEvent::Circuit {
                    circuit: *number,
                    event,
                }),
                Slot::Asked(_) => None,
            })
        })
    }

    /// The next binary message for the socket. Circuits take turns, one frame each.
    pub fn poll_frame(&mut self) -> Option<Vec<u8>> {
        if let Some(frame) = self.out.pop_front() {
            return Some(frame);
        }
        if std::mem::take(&mut self.pong) {
            return Some(Frame::Pong.encode());
        }
        let numbers: Vec<u32> = self
            .slots
            .range(self.turn.saturating_add(1)..)
            .chain(self.slots.range(..=self.turn))
            .map(|(number, _)| *number)
            .collect();
        for number in numbers {
            if let Some(Slot::Live(circuit)) = self.slots.get_mut(&number)
                && let Some(frame) = circuit.poll_frame()
            {
                self.turn = number;
                return Some(frame);
            }
        }
        self.forget_finished();
        None
    }
}
