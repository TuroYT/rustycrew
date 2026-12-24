//! Every number both ends must agree on, and the times their drivers must keep.

use std::time::Duration;

/// Clear bytes in one frame, before the 16 bytes that encryption adds.
pub const MAX_CHUNK: usize = 16 * 1024;
/// What encryption adds to each frame.
pub const TAG_BYTES: usize = 16;
/// Largest payload of a frame.
pub const MAX_PAYLOAD: usize = MAX_CHUNK + TAG_BYTES;
/// Bytes one end may have in flight on a circuit before the other grants more.
pub const CIRCUIT_CREDIT: u32 = 256 * 1024;
/// Bytes the requests of a circuit may have in flight together, inside the circuit's credit.
pub const REQUEST_WINDOW: u32 = 128 * 1024;
/// Frames of terminals and messages after which a waiting request sends one.
pub const LANE_FRAMES_PER_REQUEST_FRAME: u32 = 8;

pub const MAX_CIRCUITS: usize = 32;
/// Streams of one circuit, the three lanes included.
pub const MAX_STREAMS: usize = 64;
/// Largest message on a lane.
pub const MAX_MESSAGE: usize = 8 * 1024 * 1024;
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
/// A circuit that is not open after this time is closed with [`crate::CloseCode::Timeout`].
pub const HANDSHAKE_TIME: Duration = Duration::from_secs(10);
/// How often to ping, unless the other end announced another interval.
pub const PING_EVERY: Duration = Duration::from_secs(20);
/// Silence after which the socket is dead. Any received byte ends the silence.
pub const SILENCE: Duration = Duration::from_secs(45);
