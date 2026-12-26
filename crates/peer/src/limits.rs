//! Every number both ends must agree on, and the times their drivers must keep.

use std::time::Duration;

/// Clear bytes in one frame, before the 16 bytes that encryption adds.
pub const MAX_CHUNK: usize = 16 * 1024;
/// What encryption adds to each frame.
pub const TAG_BYTES: usize = 16;
/// Largest payload of a frame.
pub const MAX_PAYLOAD: usize = MAX_CHUNK + TAG_BYTES;
/// Largest payload of an `OPEN`: four times what this version says, for later ones.
pub const MAX_OPEN: usize = 512;
/// What a `DATA` frame costs in credit on top of its payload. It stands for the header and the
/// buffer of the frame, so that tiny frames cannot take more memory than the credit says.
pub const FRAME_COST: usize = 64;
/// Bytes one end may have in flight on a circuit before the other grants more.
pub const CIRCUIT_CREDIT: u32 = 256 * 1024;
/// Bytes the requests of a circuit may have in flight together, inside the circuit's credit.
pub const REQUEST_WINDOW: u32 = 128 * 1024;
/// Terminals go first, then messages, notices and requests. One of these that has seen this many
/// frames of others pass while it waited sends the next one.
pub const FRAMES_BEFORE_TURN: u32 = 8;

pub const MAX_CIRCUITS: usize = 32;
/// Streams of one circuit, the three lanes included.
pub const MAX_STREAMS: usize = 64;
/// Largest message that a machine sends on a lane.
pub const MAX_MESSAGE: usize = 8 * 1024 * 1024;
/// Largest message that a client sends. The largest call saves a text of 2 MiB from the editor,
/// and JSON needs more for it: each quote, tab and end of line takes two bytes.
pub const MAX_CLIENT_MESSAGE: usize = 8 * 1024 * 1024;
/// Largest head of a request or of its answer.
pub const MAX_HEAD: usize = 64 * 1024;
/// Largest body of a request or of its answer: one attachment.
pub const MAX_BODY: usize = 20 * 1024 * 1024;
/// Largest text that a device or a machine says about itself in the handshake.
pub const MAX_ABOUT: usize = 1024;
/// Longest name of the machine a client asks for.
pub const MAX_TARGET: usize = 128;
/// Body bytes of one request kept while they wait to be sent.
pub const BODY_BUFFER: usize = 64 * 1024;

/// Handshakes that may be unfinished at once on one link. A direct route must also add up
/// [`crate::Link::unfinished`] over the links of one address, which only its driver knows.
pub const MAX_UNFINISHED: usize = 8;
/// A circuit that is not open after this time is closed with [`crate::CloseCode::Timeout`]. An
/// accepted socket on which no circuit has been open for this long is closed too: see
/// [`crate::Link::has_open_circuit`].
pub const HANDSHAKE_TIME: Duration = Duration::from_secs(10);
/// How often to ping, unless the other end announced another interval.
pub const PING_EVERY: Duration = Duration::from_secs(20);
/// An announced interval outside this range, in seconds, is brought back into it when it is
/// read. Zero would make a timer spin or panic, and hours would keep dead sockets.
pub const PING_RANGE: std::ops::RangeInclusive<u16> = 5..=900;
/// Silence after which the socket is dead. Any received byte ends the silence.
pub const SILENCE: Duration = Duration::from_secs(45);
