//! What a circuit tells its driver, and how it can fail.

use std::fmt;

use crate::{
    credit::Breach,
    frame::{CloseCode, Versions},
    keys::{Challenge, DeviceKey, MachineKey},
    stream::{BadLength, Lane, Refusal, ResetCode},
};

/// Why this end closed a circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Fault {
    #[error("the code or the key does not fit, or the handshake was changed on its way")]
    Handshake,
    #[error("the signature of the device is wrong")]
    Proof,
    #[error("an encrypted frame was altered, repeated, lost or moved")]
    Altered,
    #[error("no common version: this side speaks {ours:?}, the other {theirs:?}")]
    Versions { ours: Versions, theirs: Versions },
    #[error("more bytes than the credit allows")]
    Credit,
    #[error("the other end broke the protocol: {0}")]
    Protocol(&'static str),
    #[error("nothing more can be encrypted")]
    Internal,
}

impl Fault {
    pub(crate) fn code(self) -> CloseCode {
        match self {
            Self::Handshake | Self::Proof => CloseCode::Handshake,
            Self::Versions { .. } => CloseCode::Versions,
            Self::Credit => CloseCode::Credit,
            Self::Altered | Self::Protocol(_) | Self::Internal => CloseCode::Protocol,
        }
    }
}

impl From<Breach> for Fault {
    fn from(_: Breach) -> Self {
        Self::Credit
    }
}

impl From<BadLength> for Fault {
    fn from(_: BadLength) -> Self {
        Self::Protocol("a message is empty or too long")
    }
}

/// A call that this circuit cannot obey now. Nothing was changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Misuse {
    #[error("no such circuit")]
    NoCircuit,
    #[error("the circuit is not at that point")]
    NotNow,
    #[error("the other side does this")]
    WrongSide,
    #[error("no such request, or it has ended")]
    NoStream,
    #[error("empty, or over the limit")]
    Size,
    #[error("too many at once")]
    TooMany,
}

/// What happened on a circuit.
#[derive(Clone, PartialEq)]
pub enum Event {
    /// Client: have the device sign this, then call [`crate::Circuit::prove`]. `machine` is the
    /// pinned key or, for a pairing, the key to pin at [`Self::Open`]. The machine at the other
    /// end holds its private half: nobody can give the key of another. When this client already
    /// has an approval for that key, it must ask before replacing it.
    Sign {
        challenge: Challenge,
        machine: MachineKey,
    },
    /// Machine: a device proved that it holds this key. Look it up, or for a pairing take the
    /// code `code` for good, then call [`crate::Circuit::admit`] or [`crate::Circuit::refuse`].
    Proven {
        device: DeviceKey,
        about: Vec<u8>,
        code: Option<String>,
    },
    /// Client: the machine accepted this device. The streams are open.
    Open {
        version: u32,
        about: Vec<u8>,
    },
    /// Client: the machine turned this device away. Only the machine itself can say so.
    Refused(Refusal),
    Message {
        lane: Lane,
        bytes: Vec<u8>,
    },
    /// A new request for the machine, or the start of its answer for the client.
    Head {
        stream: u32,
        bytes: Vec<u8>,
    },
    /// Call [`crate::Circuit::take`] once these bytes went where they go.
    Body {
        stream: u32,
        bytes: Vec<u8>,
    },
    /// The body is whole.
    End {
        stream: u32,
    },
    /// The request ended before its end, in both directions. After [`Self::End`], with
    /// [`ResetCode::Answered`], the answer is good and only the sending stops.
    Reset {
        stream: u32,
        code: ResetCode,
    },
    /// The other end or a relay closed the circuit. Nobody signed this.
    Closed(CloseCode),
    /// This end closed the circuit.
    Failed(Fault),
}

/// Content is replaced by its size, so that an event can be logged.
impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sign { machine, .. } => write!(f, "Sign({machine:?})"),
            Self::Proven { device, code, .. } => {
                write!(f, "Proven({device:?}, by code: {})", code.is_some())
            }
            Self::Open { version, .. } => write!(f, "Open(version {version})"),
            Self::Refused(refusal) => write!(f, "Refused({refusal:?})"),
            Self::Message { lane, bytes } => write!(f, "Message({lane:?}, {} B)", bytes.len()),
            Self::Head { stream, bytes } => write!(f, "Head({stream}, {} B)", bytes.len()),
            Self::Body { stream, bytes } => write!(f, "Body({stream}, {} B)", bytes.len()),
            Self::End { stream } => write!(f, "End({stream})"),
            Self::Reset { stream, code } => write!(f, "Reset({stream}, {code:?})"),
            Self::Closed(code) => write!(f, "Closed({code:?})"),
            Self::Failed(fault) => write!(f, "Failed({fault})"),
        }
    }
}
