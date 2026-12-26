//! The binary messages between the page and the core. The shell passes them on unread.
//!
//! Each starts with one byte for its kind. Numbers are big-endian. Requests are those of the
//! `http` streams in `docs/CONNECT.md`; the page chooses their numbers, from 1, and does not use
//! one twice in a session.
//!
//! | Kind | From the page | From the core |
//! |---|---|---|
//! | 1 | `ClientFrame` as JSON | `ServerFrame` as JSON |
//! | 2 | `id u32`, head of a request | `id u32`, head of its answer |
//! | 3 | `id u32`, bytes of the body | the same |
//! | 4 | `id u32`: the body is whole | the same, and the request is over |
//! | 5 | `id u32`, `code u8`: give up | the same: it failed or was refused |
//! | 6 | `id u32`, `bytes u32`: read, send more | the same: sent, there is room for more |
//! | 7 | | the state of the connection, as JSON |
//!
//! - A page keeps at most [`UPLOAD_ROOM`] bytes of one request that kind 6 has not given back.
//! - After a state other than `open` and `moved`, all calls and requests that wait have failed. The first
//!   message after `open` is a fresh `Hello`.
//! - Kind 5 with id 0 says that a message of kind 1 was not sent because of its size.

use crate::session::SessionState;
use rustycrew_peer::ResetCode;

/// Bytes of one upload that the core keeps while the network is slower than the page.
pub(crate) const UPLOAD_ROOM: usize = 256 * 1024;

const MESSAGE: u8 = 1;
const HEAD: u8 = 2;
const BODY: u8 = 3;
const END: u8 = 4;
const RESET: u8 = 5;
const TAKEN: u8 = 6;
const STATE: u8 = 7;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FromPage<'a> {
    Message(&'a [u8]),
    Request { id: u32, head: &'a [u8] },
    Body { id: u32, bytes: &'a [u8] },
    End { id: u32 },
    Reset { id: u32 },
    Taken { id: u32, bytes: u32 },
}

impl<'a> FromPage<'a> {
    pub fn read(frame: &'a [u8]) -> Option<Self> {
        let (&kind, rest) = frame.split_first()?;
        if kind == MESSAGE {
            return Some(Self::Message(rest));
        }
        let (id, rest) = number(rest)?;
        Some(match kind {
            HEAD => Self::Request { id, head: rest },
            BODY => Self::Body { id, bytes: rest },
            END => Self::End { id },
            RESET => Self::Reset { id },
            TAKEN => Self::Taken {
                id,
                bytes: number(rest)?.0,
            },
            _ => return None,
        })
    }
}

fn number(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let (number, rest) = bytes.split_first_chunk()?;
    Some((u32::from_be_bytes(*number), rest))
}

pub(crate) fn message(bytes: &[u8]) -> Vec<u8> {
    [&[MESSAGE], bytes].concat()
}

pub(crate) fn head(id: u32, bytes: &[u8]) -> Vec<u8> {
    about(HEAD, id, bytes)
}

pub(crate) fn body(id: u32, bytes: &[u8]) -> Vec<u8> {
    about(BODY, id, bytes)
}

pub(crate) fn end(id: u32) -> Vec<u8> {
    about(END, id, &[])
}

pub(crate) fn reset(id: u32, code: ResetCode) -> Vec<u8> {
    let code = match code {
        ResetCode::Cancelled | ResetCode::Answered => 0,
        ResetCode::TooLarge => 1,
        ResetCode::Busy => 2,
        ResetCode::Other(code) => code,
    };
    about(RESET, id, &[code])
}

pub(crate) fn taken(id: u32, bytes: u32) -> Vec<u8> {
    about(TAKEN, id, &bytes.to_be_bytes())
}

pub(crate) fn state(state: &SessionState) -> Vec<u8> {
    let mut frame = vec![STATE];
    // Writing plain fields to memory cannot fail.
    let _ = serde_json::to_writer(&mut frame, state);
    frame
}

fn about(kind: u8, id: u32, bytes: &[u8]) -> Vec<u8> {
    [&[kind], id.to_be_bytes().as_slice(), bytes].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::RouteKind;

    #[test]
    fn frames_of_the_page_are_read() {
        for (frame, expected) in [
            (message(b"{}"), FromPage::Message(b"{}")),
            (message(b""), FromPage::Message(b"")),
            (head(1, b"h"), FromPage::Request { id: 1, head: b"h" }),
            (
                body(u32::MAX, b""),
                FromPage::Body {
                    id: u32::MAX,
                    bytes: b"",
                },
            ),
            (end(2), FromPage::End { id: 2 }),
            (reset(3, ResetCode::Busy), FromPage::Reset { id: 3 }),
            (
                taken(4, 70_000),
                FromPage::Taken {
                    id: 4,
                    bytes: 70_000,
                },
            ),
        ] {
            assert_eq!(FromPage::read(&frame), Some(expected));
        }
    }

    #[test]
    fn short_and_unknown_frames_are_dropped() {
        for frame in [&[][..], &[0], &[9, 0, 0, 0, 1], &[HEAD, 0, 0, 0], &[STATE]] {
            assert_eq!(FromPage::read(frame), None, "{frame:?}");
        }
        assert_eq!(FromPage::read(&taken(4, 1)[..8]), None);
    }

    #[test]
    fn the_state_names_itself() {
        let open = SessionState::Open {
            name: "desk".into(),
            address: "http://desk:4577".into(),
            route: RouteKind::LocalNetwork,
        };
        assert_eq!(
            state(&open),
            b"\x07{\"state\":\"open\",\"name\":\"desk\",\"address\":\"http://desk:4577\",\"route\":\"local_network\"}"
        );
        let moved = SessionState::Moved {
            address: "http://desk:4577".into(),
            route: RouteKind::Connect,
        };
        assert_eq!(
            state(&moved),
            b"\x07{\"state\":\"moved\",\"address\":\"http://desk:4577\",\"route\":\"connect\"}"
        );
    }
}
