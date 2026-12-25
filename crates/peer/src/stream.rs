//! The inner layer: frames inside the encrypted session, and messages cut across them.
//!
//! `type u8 | stream u32 | payload`. A message is `length u32 | bytes`, and may be cut anywhere.

use std::collections::VecDeque;

use crate::{
    frame::u32_at,
    keys::Proof,
    limits::{MAX_ABOUT, MAX_CHUNK},
};

/// Bytes before the payload of an inner frame.
pub(crate) const INNER_HEADER: usize = 5;
const LENGTH: usize = 4;

/// The three streams that are always open, from the most urgent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lane {
    /// Terminal output and the answer to an attach.
    Terminals,
    /// `ClientFrame` and `ServerFrame`.
    Main,
    /// What needs the user.
    Watch,
}

impl Lane {
    pub(crate) const ALL: [Self; 3] = [Self::Terminals, Self::Main, Self::Watch];

    pub(crate) fn stream(self) -> u32 {
        match self {
            Self::Main => 1,
            Self::Terminals => 2,
            Self::Watch => 3,
        }
    }

    fn of(stream: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|lane| lane.stream() == stream)
    }
}

/// Why a machine turns a device away. It travels inside the session, so a relay cannot say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The device is not approved, or no longer.
    NotApproved,
    /// The rule of this machine for browsers through Connect.
    NotAllowed,
    /// The code was used or ended during the handshake.
    CodeGone,
    /// From a later version.
    Other(u8),
}

impl Refusal {
    fn to_byte(self) -> u8 {
        match self {
            Self::NotApproved => 1,
            Self::NotAllowed => 2,
            Self::CodeGone => 3,
            Self::Other(byte) => byte,
        }
    }

    fn from_byte(byte: u8) -> Self {
        match byte {
            1 => Self::NotApproved,
            2 => Self::NotAllowed,
            3 => Self::CodeGone,
            byte => Self::Other(byte),
        }
    }
}

/// Why one request ended before its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetCode {
    Cancelled,
    TooLarge,
    /// Too many streams.
    Busy,
    /// The machine has sent its whole answer and does not want the rest of the body.
    Answered,
    /// From a later version.
    Other(u8),
}

impl ResetCode {
    fn to_byte(self) -> u8 {
        match self {
            Self::Cancelled => 0,
            Self::TooLarge => 1,
            Self::Busy => 2,
            Self::Answered => 3,
            Self::Other(byte) => byte,
        }
    }

    fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::Cancelled,
            1 => Self::TooLarge,
            2 => Self::Busy,
            3 => Self::Answered,
            byte => Self::Other(byte),
        }
    }
}

/// First stream number of a request.
pub(crate) const FIRST_REQUEST: u32 = 4;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Inner<'a> {
    Prove(Proof),
    Admit(&'a [u8]),
    Refuse(Refusal),
    Lane(Lane, &'a [u8]),
    /// Bytes of a request or of its answer.
    Request {
        stream: u32,
        bytes: &'a [u8],
        /// They start a request. Said aloud, so that one that comes too late is not taken for
        /// the rest of a request that has ended.
        first: bool,
        last: bool,
    },
    Reset {
        stream: u32,
        code: ResetCode,
    },
    /// More bytes for the requests of this circuit.
    Window(u32),
}

const PROVE: u8 = 1;
const ADMIT: u8 = 2;
const REFUSE: u8 = 3;
const DATA: u8 = 4;
const END: u8 = 5;
const RESET: u8 = 6;
const WINDOW: u8 = 7;
const START: u8 = 8;
/// A whole request in one frame.
const WHOLE: u8 = 9;

impl<'a> Inner<'a> {
    pub fn decode(clear: &'a [u8]) -> Option<Self> {
        let (&kind, rest) = clear.split_first()?;
        let (stream, payload) = u32_at(rest)?;
        match (kind, stream) {
            (PROVE, 0) => Proof::decode(payload).map(Self::Prove),
            (ADMIT, 0) => (payload.len() <= MAX_ABOUT).then_some(Self::Admit(payload)),
            (REFUSE, 0) => match *payload {
                [byte] => Some(Self::Refuse(Refusal::from_byte(byte))),
                _ => None,
            },
            (WINDOW, 0) => match u32_at(payload)? {
                (bytes, []) if bytes > 0 => Some(Self::Window(bytes)),
                _ => None,
            },
            (DATA, 1..FIRST_REQUEST) if !payload.is_empty() => {
                Lane::of(stream).map(|lane| Self::Lane(lane, payload))
            }
            (DATA | END | START | WHOLE, FIRST_REQUEST..) if kind == END || !payload.is_empty() => {
                Some(Self::Request {
                    stream,
                    bytes: payload,
                    first: matches!(kind, START | WHOLE),
                    last: matches!(kind, END | WHOLE),
                })
            }
            (RESET, FIRST_REQUEST..) => match *payload {
                [byte] => Some(Self::Reset {
                    stream,
                    code: ResetCode::from_byte(byte),
                }),
                _ => None,
            },
            _ => None,
        }
    }
}

fn inner(kind: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = start(kind, stream);
    bytes.extend_from_slice(payload);
    bytes
}

fn start(kind: u8, stream: u32) -> Vec<u8> {
    let mut bytes = vec![kind];
    bytes.extend_from_slice(&stream.to_be_bytes());
    bytes
}

pub(crate) fn prove(proof: &Proof) -> Vec<u8> {
    inner(PROVE, 0, &proof.encode())
}

pub(crate) fn admit(about: &[u8]) -> Vec<u8> {
    inner(ADMIT, 0, about)
}

pub(crate) fn refuse(refusal: Refusal) -> Vec<u8> {
    inner(REFUSE, 0, &[refusal.to_byte()])
}

pub(crate) fn reset(stream: u32, code: ResetCode) -> Vec<u8> {
    inner(RESET, stream, &[code.to_byte()])
}

/// Size of a [`window`] frame.
pub(crate) const WINDOW_FRAME: usize = INNER_HEADER + 4;

pub(crate) fn window(bytes: u32) -> Vec<u8> {
    inner(WINDOW, 0, &bytes.to_be_bytes())
}

/// Messages waiting on one lane.
#[derive(Default)]
pub(crate) struct Outbox {
    messages: VecDeque<Vec<u8>>,
    /// Bytes of the first message, length included, already sent.
    sent: usize,
    waiting: usize,
}

impl Outbox {
    pub fn push(&mut self, message: Vec<u8>) {
        self.waiting += LENGTH + message.len();
        self.messages.push_back(message);
    }

    pub fn waiting(&self) -> usize {
        self.waiting
    }

    /// Size of the next frame, header included, or `None` when nothing waits.
    pub fn next_frame(&self) -> Option<usize> {
        (self.waiting > 0).then(|| MAX_CHUNK.min(INNER_HEADER + self.waiting))
    }

    /// Fills one frame, with several messages when they are small.
    pub fn take_frame(&mut self, lane: Lane) -> Vec<u8> {
        let mut frame = start(DATA, lane.stream());
        while let Some(message) = self.messages.front() {
            let length = u32::try_from(message.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes();
            let room = MAX_CHUNK - frame.len();
            let prefix = length.get(self.sent..).unwrap_or_default();
            let prefix = &prefix[..prefix.len().min(room)];
            let rest = &message[self.sent.saturating_sub(LENGTH)..];
            let rest = &rest[..rest.len().min(room - prefix.len())];
            frame.extend_from_slice(prefix);
            frame.extend_from_slice(rest);
            self.sent += prefix.len() + rest.len();
            self.waiting -= prefix.len() + rest.len();
            if self.sent < LENGTH + message.len() {
                break;
            }
            self.messages.pop_front();
            self.sent = 0;
        }
        frame
    }
}

/// Bytes waiting on one request.
#[derive(Default)]
pub(crate) struct Body {
    bytes: Vec<u8>,
    sent: usize,
    end: bool,
    ended: bool,
}

impl Body {
    pub fn push_head(&mut self, head: &[u8]) {
        let length = u32::try_from(head.len()).unwrap_or(u32::MAX);
        self.bytes.extend_from_slice(&length.to_be_bytes());
        self.bytes.extend_from_slice(head);
    }

    pub fn push(&mut self, bytes: &[u8]) {
        if self.sent == self.bytes.len() {
            self.bytes.clear();
            self.sent = 0;
        } else if self.sent > self.bytes.len() / 2 {
            self.bytes.drain(..self.sent);
            self.sent = 0;
        }
        self.bytes.extend_from_slice(bytes);
    }

    pub fn waiting(&self) -> usize {
        self.bytes.len() - self.sent
    }

    /// Nothing follows what is waiting.
    pub fn end(&mut self) {
        self.end = true;
    }

    pub fn is_ending(&self) -> bool {
        self.end
    }

    /// The last frame is gone.
    pub fn is_sent(&self) -> bool {
        self.ended
    }

    /// Content of the next frame, in bytes. An end alone is a frame without content.
    pub fn next_frame(&self) -> Option<usize> {
        let ready = self.waiting() > 0 || self.end;
        (ready && !self.ended).then(|| self.waiting().min(MAX_CHUNK - INNER_HEADER))
    }

    /// Drops what waits. Nothing is sent any more, not even an end.
    pub fn abandon(&mut self) {
        *self = Self {
            end: true,
            ended: true,
            ..Self::default()
        };
    }

    /// `first` is for the frame that starts a request.
    pub fn take_frame(&mut self, stream: u32, first: bool) -> Vec<u8> {
        let length = self.waiting().min(MAX_CHUNK - INNER_HEADER);
        self.ended = self.end && length == self.waiting();
        let kind = match (first, self.ended) {
            (true, true) => WHOLE,
            (true, false) => START,
            (false, true) => END,
            (false, false) => DATA,
        };
        let bytes = &self.bytes[self.sent..self.sent + length];
        self.sent += length;
        inner(kind, stream, bytes)
    }
}

/// Puts messages back together from bytes cut anywhere.
pub(crate) struct Assembler {
    limit: usize,
    length: Vec<u8>,
    message: Vec<u8>,
}

/// An empty message, or one over the limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BadLength;

impl Assembler {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            length: Vec::with_capacity(LENGTH),
            message: Vec::new(),
        }
    }

    /// Bytes of a message that is not whole yet.
    pub fn held(&self) -> usize {
        self.message.len()
    }

    /// Takes from `bytes` up to the end of one message. Memory follows what has arrived, never
    /// what was announced: it doubles as it fills, up to the length of the message.
    pub fn push(&mut self, bytes: &mut &[u8]) -> Result<Option<Vec<u8>>, BadLength> {
        let missing = (LENGTH - self.length.len()).min(bytes.len());
        self.length.extend_from_slice(split(bytes, missing));
        let Some((length, _)) = u32_at(&self.length) else {
            return Ok(None);
        };
        let length = length as usize;
        if length == 0 || length > self.limit {
            return Err(BadLength);
        }
        let held = self.message.len();
        let missing = (length - held).min(bytes.len());
        if self.message.capacity() < held + missing {
            let wanted = length.min((held + missing).max(2 * held));
            self.message.reserve_exact(wanted - held);
        }
        self.message.extend_from_slice(split(bytes, missing));
        if self.message.len() < length {
            return Ok(None);
        }
        self.length.clear();
        Ok(Some(std::mem::take(&mut self.message)))
    }
}

fn split<'a>(bytes: &mut &'a [u8], at: usize) -> &'a [u8] {
    let (taken, rest) = bytes.split_at(at);
    *bytes = rest;
    taken
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_arch = "wasm32")]
    use wasm_bindgen_test::wasm_bindgen_test as test;

    fn pushed(assembler: &mut Assembler, mut bytes: &[u8]) -> Result<Vec<Vec<u8>>, BadLength> {
        let mut messages = Vec::new();
        while !bytes.is_empty() {
            messages.extend(assembler.push(&mut bytes)?);
        }
        Ok(messages)
    }

    #[test]
    fn a_message_cut_at_every_byte_comes_back() {
        let mut wire = Vec::new();
        for message in [b"first".as_slice(), b"\0", b"the last one"] {
            wire.extend_from_slice(&(message.len() as u32).to_be_bytes());
            wire.extend_from_slice(message);
        }
        let expected = [b"first".to_vec(), b"\0".to_vec(), b"the last one".to_vec()];
        for cut in 0..=wire.len() {
            let mut assembler = Assembler::new(12);
            let mut messages = pushed(&mut assembler, &wire[..cut]).unwrap();
            messages.extend(pushed(&mut assembler, &wire[cut..]).unwrap());
            assert_eq!(messages, expected, "cut at {cut}");
            assert!(assembler.length.is_empty());
        }
        let mut assembler = Assembler::new(12);
        let one_by_one: Vec<_> = wire
            .iter()
            .flat_map(|byte| pushed(&mut assembler, &[*byte]).unwrap())
            .collect();
        assert_eq!(one_by_one, expected);
    }

    #[test]
    fn a_length_of_zero_or_over_the_limit_is_refused_before_any_content() {
        assert_eq!(pushed(&mut Assembler::new(12), &[0; 4]), Err(BadLength));
        assert_eq!(
            pushed(&mut Assembler::new(12), &13_u32.to_be_bytes()),
            Err(BadLength)
        );
        let mut assembler = Assembler::new(usize::MAX);
        assert_eq!(pushed(&mut assembler, &[0xff; 4]), Ok(vec![]));
        assert!(assembler.message.capacity() < 1024);
    }

    #[test]
    fn an_outbox_packs_small_messages_and_cuts_large_ones() {
        let mut outbox = Outbox::default();
        assert_eq!(outbox.next_frame(), None);
        let messages = [
            vec![1; 3],
            vec![2; 2 * MAX_CHUNK],
            // Leaves two bytes of room, so the length of the next one is cut.
            vec![3; MAX_CHUNK - 3 * INNER_HEADER - 3 - 4 * LENGTH - 2],
            vec![4; 9],
        ];
        for message in &messages {
            outbox.push(message.clone());
        }
        let mut assembler = Assembler::new(2 * MAX_CHUNK);
        let mut back = Vec::new();
        let mut sizes = Vec::new();
        while let Some(size) = outbox.next_frame() {
            let frame = outbox.take_frame(Lane::Main);
            assert_eq!(frame.len(), size);
            sizes.push(size);
            let Some(Inner::Lane(Lane::Main, bytes)) = Inner::decode(&frame) else {
                panic!("not a lane frame");
            };
            back.extend(pushed(&mut assembler, bytes).unwrap());
        }
        assert_eq!(back, messages);
        assert_eq!(outbox.waiting(), 0);
        assert_eq!(sizes[..3], [MAX_CHUNK; 3]);
        assert_eq!(sizes.len(), 4);
    }

    #[test]
    fn a_body_says_which_frame_is_its_last() {
        let mut body = Body::default();
        body.push(&[1; MAX_CHUNK]);
        assert_eq!(body.next_frame(), Some(MAX_CHUNK - INNER_HEADER));
        body.take_frame(4, false);
        body.push(&[2; 10]);
        body.end();
        let frame = body.take_frame(4, false);
        let expected = [vec![1; INNER_HEADER], vec![2; 10]].concat();
        assert_eq!(
            Inner::decode(&frame),
            Some(Inner::Request {
                stream: 4,
                bytes: &expected,
                first: false,
                last: true
            })
        );
        assert_eq!(body.next_frame(), None);

        let mut nothing = Body::default();
        nothing.end();
        assert_eq!(nothing.next_frame(), Some(0));
        nothing.take_frame(4, false);
        assert!(nothing.is_sent());
    }

    #[test]
    fn inner_frames_that_make_no_sense_are_refused() {
        for bad in [
            &[][..],
            &[DATA],
            &[DATA, 0, 0, 0],
            // Unknown type.
            &[0, 0, 0, 0, 4, 1],
            &[10, 0, 0, 0, 4, 1],
            // Data for the control stream, empty data, a lane that ends or is reset.
            &[DATA, 0, 0, 0, 0, 1],
            &[DATA, 0, 0, 0, 1],
            &[DATA, 0, 0, 0, 4],
            &[START, 0, 0, 0, 4],
            &[WHOLE, 0, 0, 0, 4],
            &[START, 0, 0, 0, 1, 1],
            &[END, 0, 0, 0, 1, 1],
            &[RESET, 0, 0, 0, 3, 0],
            &[RESET, 0, 0, 0, 4],
            &[RESET, 0, 0, 0, 4, 0, 0],
            // Control on a stream, or of the wrong size.
            &[ADMIT, 0, 0, 0, 1],
            &[REFUSE, 0, 0, 0, 0],
            &[WINDOW, 0, 0, 0, 0, 0, 0, 0, 0],
            &[WINDOW, 0, 0, 0, 0, 0, 0, 1],
            &[WINDOW, 0, 0, 0, 0, 0, 0, 0, 1, 0],
            &[PROVE, 0, 0, 0, 0, 1, 2, 3],
        ] {
            assert_eq!(Inner::decode(bad), None, "{bad:?}");
        }
        let long = inner(ADMIT, 0, &[0; MAX_ABOUT + 1]);
        assert_eq!(Inner::decode(&long), None);
        assert!(Inner::decode(&long[..long.len() - 1]).is_some());
    }
}
