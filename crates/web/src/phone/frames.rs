//! The binary messages between this page and the core of the app. The table is in
//! `crates/mobile/src/bridge.rs`.

use serde::Deserialize;

const MESSAGE: u8 = 1;
const HEAD: u8 = 2;
const BODY: u8 = 3;
const END: u8 = 4;
const RESET: u8 = 5;
const TAKEN: u8 = 6;
const STATE: u8 = 7;
/// Only for the shell around the page: a file to keep on the phone.
const SAVE: u8 = 8;

/// The connection to the machine, as the core sees it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum State {
    Connecting,
    Open {
        name: String,
        address: String,
    },
    /// Still open, on another route. A fresh `Hello` follows.
    Moved {
        address: String,
    },
    /// The core tries again by itself.
    Waiting {
        retry_in_ms: u32,
        problem: String,
    },
    /// The machine turned this phone away.
    Ended {
        problem: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum FromCore<'a> {
    Message(&'a [u8]),
    About(u32, Part),
    State(State),
}

/// Something about one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Head(Vec<u8>),
    Body(Vec<u8>),
    End,
    Reset(u8),
    /// This many bytes of the body have left.
    Taken(u32),
}

impl<'a> FromCore<'a> {
    pub fn read(frame: &'a [u8]) -> Option<Self> {
        let (&kind, rest) = frame.split_first()?;
        match kind {
            MESSAGE => return Some(Self::Message(rest)),
            STATE => return serde_json::from_slice(rest).ok().map(Self::State),
            _ => {}
        }
        let (id, rest) = number(rest)?;
        let part = match kind {
            HEAD => Part::Head(rest.to_vec()),
            BODY => Part::Body(rest.to_vec()),
            END => Part::End,
            RESET => Part::Reset(*rest.first()?),
            TAKEN => Part::Taken(number(rest)?.0),
            _ => return None,
        };
        Some(Self::About(id, part))
    }
}

fn number(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let (number, rest) = bytes.split_first_chunk()?;
    Some((u32::from_be_bytes(*number), rest))
}

pub fn message(text: &str) -> Vec<u8> {
    [&[MESSAGE], text.as_bytes()].concat()
}

pub fn head(id: u32, json: &str) -> Vec<u8> {
    about(HEAD, id, json.as_bytes())
}

pub fn body(id: u32, bytes: &[u8]) -> Vec<u8> {
    about(BODY, id, bytes)
}

pub fn end(id: u32) -> Vec<u8> {
    about(END, id, &[])
}

pub fn reset(id: u32) -> Vec<u8> {
    about(RESET, id, &[0])
}

pub fn taken(id: u32, bytes: u32) -> Vec<u8> {
    about(TAKEN, id, &bytes.to_be_bytes())
}

/// `length u32` of the name, the name, the bytes.
pub fn save(name: &str, bytes: &[u8]) -> Vec<u8> {
    let length = name.len() as u32;
    [
        &[SAVE],
        length.to_be_bytes().as_slice(),
        name.as_bytes(),
        bytes,
    ]
    .concat()
}

fn about(kind: u8, id: u32, bytes: &[u8]) -> Vec<u8> {
    [&[kind], id.to_be_bytes().as_slice(), bytes].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_core_says_is_read() {
        let about = |id, part| Some(FromCore::About(id, part));
        assert_eq!(
            FromCore::read(&message("é")),
            Some(FromCore::Message("é".as_bytes()))
        );
        assert_eq!(
            FromCore::read(&head(1, "{}")),
            about(1, Part::Head(b"{}".to_vec()))
        );
        assert_eq!(
            FromCore::read(&body(u32::MAX, b"")),
            about(u32::MAX, Part::Body(Vec::new()))
        );
        assert_eq!(FromCore::read(&end(2)), about(2, Part::End));
        assert_eq!(FromCore::read(&reset(3)), about(3, Part::Reset(0)));
        assert_eq!(
            FromCore::read(&taken(4, 70_000)),
            about(4, Part::Taken(70_000))
        );
    }

    #[test]
    fn the_states_are_those_the_core_writes() {
        let read = |json: &str| match FromCore::read(&[&[STATE], json.as_bytes()].concat()) {
            Some(FromCore::State(state)) => Some(state),
            _ => None,
        };
        assert_eq!(read(r#"{"state":"connecting"}"#), Some(State::Connecting));
        assert_eq!(
            read(r#"{"state":"waiting","retry_in_ms":500,"problem":"p"}"#),
            Some(State::Waiting {
                retry_in_ms: 500,
                problem: "p".into()
            })
        );
        assert_eq!(
            read(r#"{"state":"moved","address":"http://desk:4577","route":"direct"}"#),
            Some(State::Moved {
                address: "http://desk:4577".into()
            })
        );
        assert_eq!(read(r#"{"state":"later"}"#), None);
    }

    #[test]
    fn short_and_unknown_frames_are_dropped() {
        for frame in [&[][..], &[9, 0, 0, 0, 1], &[HEAD, 0, 0, 0], &reset(1)[..5]] {
            assert_eq!(FromCore::read(frame), None, "{frame:?}");
        }
        assert_eq!(FromCore::read(&taken(4, 1)[..8]), None);
    }

    #[test]
    fn a_saved_file_carries_its_name() {
        assert_eq!(save("é", b"x"), b"\x08\0\0\0\x02\xc3\xa9x");
        assert_eq!(save("", b""), b"\x08\0\0\0\0");
    }
}
