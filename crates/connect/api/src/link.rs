//! How a machine is added, and how its socket ends.
//!
//! The machine opens a WebSocket at `/link/new` with a bearer token that it made itself, and says
//! [`FromMachine::Ask`]. It proves that the key it names is its own, then gets a code, which a person types or opens in a browser that is signed
//! in. The machine then asks its own user, and only its answer adds it to the account. From then
//! on the same token opens `/link/machine`.

use crate::Millis;
use serde::{Deserialize, Serialize};

/// How long a person has to open the link and to answer.
pub const LINK_MINUTES: u32 = 15;
/// Characters of the code that names a request.
pub const LINK_CODE_CHARS: usize = 8;
/// The largest text message on `/link/new`.
pub const MAX_LINK_MESSAGE: usize = 4 * 1024;
pub const MAX_MACHINE_NAME: usize = 64;

/// WebSocket close codes on `/link/*`. From Connect: this session or machine has no right to be
/// here any more. The same credentials will not work again.
pub const CLOSE_NOT_ALLOWED: u16 = 4401;
/// From Connect: the account of this machine was disabled. The same token works again once it is
/// enabled, so the machine asks from time to time.
pub const CLOSE_DISABLED: u16 = 4403;
/// The same, as the HTTP status of `/link/machine`. One that proxies do not give by themselves.
pub const STATUS_DISABLED: u16 = 423;
/// From Connect: another process connected with the identity of this machine.
pub const CLOSE_REPLACED: u16 = 4409;
/// From a machine: its user unlinked it, so Connect forgets it.
pub const CLOSE_UNLINKED: u16 = 4410;

/// What a machine says on `/link/new`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromMachine {
    /// The first message.
    Ask {
        name: String,
        /// For the page, such as `Linux`.
        system: String,
        version: String,
        /// Its public key, 64 hexadecimal digits.
        key: String,
    },
    /// The answer to [`ToMachine::Prove`], in hexadecimal digits.
    Proof { answer: String },
    /// The user answered [`ToMachine::Asked`].
    Answer { accept: bool },
    #[serde(other, skip_serializing)]
    Unknown,
}

/// What Connect says on `/link/new`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToMachine {
    /// A question that only the private key of the machine answers, in hexadecimal digits. It is
    /// made for the address of this server: see [`key_check_context`].
    Prove {
        question: String,
    },
    Code {
        code: String,
    },
    /// Somebody who is signed in wants the machine.
    Asked {
        account: String,
        browser: String,
        address: String,
    },
    /// The machine belongs to the account now, and has this id.
    Linked {
        machine: String,
    },
    /// It does not, for this reason.
    Refused {
        message: String,
    },
    #[serde(other, skip_serializing)]
    Unknown,
}

/// A machine that waits to be added. `GET /api/links/{code}`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkOffer {
    pub name: String,
    pub system: String,
    pub version: String,
    /// Where it called from.
    pub address: String,
    pub expires_at: Millis,
    pub step: LinkStep,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum LinkStep {
    /// Nobody has asked for it yet.
    Waiting,
    /// This account did. The user of the machine has to answer.
    Asked,
    /// It is in the list, with this id.
    Linked { machine: String },
    /// It was not added, for this reason.
    Refused { message: String },
}

/// Asks for a machine. `POST /api/links/{code}`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkAsk {
    /// Names this browser to the user of the machine.
    pub browser: String,
}

/// The machines of an account. `GET /api/machines?known={tag}` waits until the list differs from
/// the one of that tag, for [`LIST_PATIENCE`] at most.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineList {
    pub tag: String,
    pub machines: Vec<crate::Machine>,
}

/// In seconds. Under the 60 s after which many proxies give up.
pub const LIST_PATIENCE: u64 = 25;

/// What a proof of a key is bound to, so that another server which the machine asks to be added
/// to cannot pass the question of this one on. `origin` is what [`crate::address::origin`] gives.
pub fn key_check_context(origin: &str) -> Vec<u8> {
    format!("link\0{origin}").into_bytes()
}

pub fn to_hex(bytes: &[u8]) -> String {
    let digits = bytes.iter().flat_map(|byte| [byte >> 4, byte & 15]);
    digits
        .filter_map(|digit| char::from_digit(digit.into(), 16))
        .collect()
}

pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let pairs = (0..text.len()).step_by(2);
    pairs
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

/// Text of another party, for a terminal or a page: one line, without anything that moves the
/// cursor or turns the direction of the text around.
pub fn plain(text: &str, most_chars: usize) -> String {
    let shown = |c: &char| {
        !c.is_control()
            && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let text: String = text.chars().filter(shown).take(most_chars).collect();
    text.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_text_is_one_plain_line() {
        assert_eq!(plain(" de\u{1b}[31msk\n\u{202e}\u{7} ", 64), "de[31msk");
        assert_eq!(plain("éééé", 3), "ééé");
        assert_eq!(plain("\u{7}\t", 9), "");
        assert_eq!(plain("a", 0), "");
    }

    #[test]
    fn bytes_are_two_digits_each() {
        assert_eq!(to_hex(&[0, 15, 255]), "000fff");
        assert_eq!(from_hex("000fFF"), Some(vec![0, 15, 255]));
        assert_eq!((from_hex(""), to_hex(&[])), (Some(vec![]), String::new()));
        for wrong in ["0", "+f", "é", "0g", " 0"] {
            assert_eq!(from_hex(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn messages_of_a_later_version_are_told_apart() {
        let ask = FromMachine::Ask {
            name: "desk".into(),
            system: "Linux".into(),
            version: "1".into(),
            key: "00".into(),
        };
        let json = serde_json::to_string(&ask).unwrap();
        assert_eq!(serde_json::from_str::<FromMachine>(&json).unwrap(), ask);
        let later = r#"{"type":"later","more":1}"#;
        assert_eq!(
            serde_json::from_str::<FromMachine>(later).unwrap(),
            FromMachine::Unknown
        );
        assert_eq!(
            serde_json::from_str::<ToMachine>(later).unwrap(),
            ToMachine::Unknown
        );
        let machine = "m1".to_owned();
        assert_eq!(
            serde_json::to_string(&ToMachine::Linked { machine }).unwrap(),
            r#"{"type":"linked","machine":"m1"}"#
        );
    }
}
