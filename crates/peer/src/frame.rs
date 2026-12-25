//! The outer layer: what travels in one binary WebSocket message, and all that Connect reads.
//!
//! `type u8 | circuit u32 | payload`, numbers big-endian. Frames about the whole socket have
//! circuit 0. Nothing here is encrypted or authenticated: a relay can forge any of it, which
//! lets it cut or slow a circuit and nothing more.

use crate::limits::{MAX_OPEN, MAX_PAYLOAD, MAX_TARGET, PING_RANGE};

/// Bytes before the payload.
pub const HEADER: usize = 5;

/// A range of versions that one side speaks, both ends included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Versions {
    pub oldest: u32,
    pub newest: u32,
}

impl Versions {
    /// What this crate speaks, for the frames as for the encrypted session.
    pub const CURRENT: Self = Self {
        oldest: 1,
        newest: 1,
    };

    /// The newest version that both ranges hold.
    pub fn agree(self, other: Self) -> Option<u32> {
        let newest = self.newest.min(other.newest);
        (newest >= self.oldest.max(other.oldest)).then_some(newest)
    }

    pub(crate) fn encode(self) -> [u8; 8] {
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&self.oldest.to_be_bytes());
        bytes[4..].copy_from_slice(&self.newest.to_be_bytes());
        bytes
    }

    /// Gives back the bytes that follow: a later version may say more.
    pub(crate) fn decode(bytes: &[u8]) -> Option<(Self, &[u8])> {
        let (oldest, rest) = u32_at(bytes)?;
        let (newest, rest) = u32_at(rest)?;
        (oldest <= newest).then_some((Self { oldest, newest }, rest))
    }
}

/// First words of both ends of a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Greeting {
    pub versions: Versions,
    /// Random, one per process start. Two that keep replacing each other are two copies of
    /// one identity.
    pub instance: [u8; 16],
    /// How often its sender wants to be pinged, in seconds. Always in [`PING_RANGE`] once read.
    pub ping_every: u16,
}

impl Greeting {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = self.versions.encode().to_vec();
        bytes.extend_from_slice(&self.instance);
        bytes.extend_from_slice(&self.ping_every.to_be_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (versions, rest) = Versions::decode(bytes)?;
        let (instance, rest) = rest.split_first_chunk()?;
        let (every, _) = rest.split_first_chunk()?;
        Some(Self {
            versions,
            instance: *instance,
            ping_every: ping_interval(*every),
        })
    }
}

fn ping_interval(bytes: [u8; 2]) -> u16 {
    u16::from_be_bytes(bytes).clamp(*PING_RANGE.start(), *PING_RANGE.end())
}

/// What a circuit is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Purpose {
    /// A new device that holds a pairing code.
    Pair = 1,
    /// A device that the machine knows.
    Connect = 2,
}

/// Payload of the `OPEN` that a client sends. Connect reads `target` and must forward all the
/// rest unchanged, `more` included: the handshake fails otherwise. The machine answers with an
/// `OPEN` that holds its [`Versions`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRequest {
    pub versions: Versions,
    pub purpose: Purpose,
    /// The machine, as Connect names it. Empty on a direct route. The machine must not trust it.
    pub target: String,
    /// Bytes of a later version. This one does not understand them, but the handshake covers
    /// them.
    pub more: Vec<u8>,
}

impl OpenRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = self.versions.encode().to_vec();
        bytes.push(self.purpose as u8);
        bytes.push(u8::try_from(self.target.len()).unwrap_or(u8::MAX));
        bytes.extend_from_slice(self.target.as_bytes());
        bytes.extend_from_slice(&self.more);
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (versions, rest) = Versions::decode(bytes)?;
        let (&[purpose, length], rest) = rest.split_first_chunk()?;
        let purpose = match purpose {
            1 => Purpose::Pair,
            2 => Purpose::Connect,
            _ => return None,
        };
        let (target, more) = rest.split_at_checked(usize::from(length))?;
        (target.len() <= MAX_TARGET).then_some(())?;
        Some(Self {
            versions,
            purpose,
            target: std::str::from_utf8(target).ok()?.to_owned(),
            more: more.to_vec(),
        })
    }
}

/// Why a circuit ended. Not authenticated: a relay can say any of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseCode {
    Done,
    /// The other end broke the protocol.
    Protocol,
    /// No code or key fits. Said the same way for a wrong code, a used one and an expired one.
    Handshake,
    /// The two ends share no version.
    Versions,
    /// More bytes than were granted.
    Credit,
    /// Too many circuits or unfinished handshakes.
    Busy,
    /// The machine is not connected.
    Offline,
    /// No such machine in this account.
    NotFound,
    /// The handshake took too long.
    Timeout,
    /// From a later version.
    Other(u8),
}

impl CloseCode {
    fn to_byte(self) -> u8 {
        match self {
            Self::Done => 0,
            Self::Protocol => 1,
            Self::Handshake => 2,
            Self::Versions => 3,
            Self::Credit => 4,
            Self::Busy => 5,
            Self::Offline => 6,
            Self::NotFound => 7,
            Self::Timeout => 8,
            Self::Other(byte) => byte,
        }
    }

    fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::Done,
            1 => Self::Protocol,
            2 => Self::Handshake,
            3 => Self::Versions,
            4 => Self::Credit,
            5 => Self::Busy,
            6 => Self::Offline,
            7 => Self::NotFound,
            8 => Self::Timeout,
            byte => Self::Other(byte),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame<'a> {
    /// From the end that dialled.
    Hello(Greeting),
    /// The answer to [`Self::Hello`].
    Welcome(Greeting),
    Open {
        circuit: u32,
        payload: &'a [u8],
    },
    Data {
        circuit: u32,
        payload: &'a [u8],
    },
    /// The sender took this many bytes of `Data` payload and accepts as many more.
    Credit {
        circuit: u32,
        bytes: u32,
    },
    Close {
        circuit: u32,
        code: CloseCode,
    },
    /// `every`, in seconds, replaces the interval of the greeting. Always in [`PING_RANGE`] once
    /// read.
    Ping {
        every: Option<u16>,
    },
    Pong,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("a frame is cut short")]
    Short,
    #[error("a frame is too large")]
    TooLarge,
    #[error("unknown frame type {0}")]
    UnknownType(u8),
    #[error("a frame has the wrong circuit number")]
    Circuit,
    #[error("the content of a frame makes no sense")]
    Malformed,
}

const HELLO: u8 = 1;
const WELCOME: u8 = 2;
const OPEN: u8 = 3;
const DATA: u8 = 4;
const CREDIT: u8 = 5;
const CLOSE: u8 = 6;
const PING: u8 = 7;
const PONG: u8 = 8;

impl<'a> Frame<'a> {
    pub fn encode(&self) -> Vec<u8> {
        match *self {
            Self::Hello(greeting) => assemble(HELLO, 0, &greeting.encode()),
            Self::Welcome(greeting) => assemble(WELCOME, 0, &greeting.encode()),
            Self::Open { circuit, payload } => assemble(OPEN, circuit, payload),
            Self::Data { circuit, payload } => assemble(DATA, circuit, payload),
            Self::Credit { circuit, bytes } => assemble(CREDIT, circuit, &bytes.to_be_bytes()),
            Self::Close { circuit, code } => assemble(CLOSE, circuit, &[code.to_byte()]),
            Self::Ping { every: None } => assemble(PING, 0, &[]),
            Self::Ping { every: Some(every) } => assemble(PING, 0, &every.to_be_bytes()),
            Self::Pong => assemble(PONG, 0, &[]),
        }
    }

    pub fn decode(bytes: &'a [u8]) -> Result<Self, FrameError> {
        let (&kind, rest) = bytes.split_first().ok_or(FrameError::Short)?;
        if !(HELLO..=PONG).contains(&kind) {
            return Err(FrameError::UnknownType(kind));
        }
        let (circuit, payload) = u32_at(rest).ok_or(FrameError::Short)?;
        let limit = if kind == OPEN { MAX_OPEN } else { MAX_PAYLOAD };
        if payload.len() > limit {
            return Err(FrameError::TooLarge);
        }
        if matches!(kind, OPEN..=CLOSE) != (circuit != 0) {
            return Err(FrameError::Circuit);
        }
        let frame = match kind {
            HELLO => Greeting::decode(payload).map(Self::Hello),
            WELCOME => Greeting::decode(payload).map(Self::Welcome),
            OPEN => Some(Self::Open { circuit, payload }),
            DATA => (!payload.is_empty()).then_some(Self::Data { circuit, payload }),
            CREDIT => match u32_at(payload) {
                Some((bytes, [])) if bytes > 0 => Some(Self::Credit { circuit, bytes }),
                _ => None,
            },
            CLOSE => match *payload {
                [code] => Some(Self::Close {
                    circuit,
                    code: CloseCode::from_byte(code),
                }),
                _ => None,
            },
            PING => match *payload {
                [] => Some(Self::Ping { every: None }),
                [high, low] => Some(Self::Ping {
                    every: Some(ping_interval([high, low])),
                }),
                _ => None,
            },
            _ => payload.is_empty().then_some(Self::Pong),
        };
        frame.ok_or(FrameError::Malformed)
    }

    /// Gives an encoded frame another circuit number in place, for a relay. Call it only on
    /// bytes that [`Self::decode`] accepted.
    pub fn renumber(bytes: &mut [u8], circuit: u32) {
        if let Some(field) = bytes.get_mut(1..HEADER) {
            field.copy_from_slice(&circuit.to_be_bytes());
        }
    }
}

fn assemble(kind: u8, circuit: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = header(circuit, payload.len(), kind);
    bytes.extend_from_slice(payload);
    bytes
}

/// The start of a `Data` frame, with room for `length` more bytes.
pub(crate) fn data_header(circuit: u32, length: usize) -> Vec<u8> {
    header(circuit, length, DATA)
}

fn header(circuit: u32, length: usize, kind: u8) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER + length);
    bytes.push(kind);
    bytes.extend_from_slice(&circuit.to_be_bytes());
    bytes
}

pub(crate) fn u32_at(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let (number, rest) = bytes.split_first_chunk()?;
    Some((u32::from_be_bytes(*number), rest))
}
