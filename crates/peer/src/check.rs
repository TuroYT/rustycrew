//! How a machine shows a server, which is not its client, that a public key is its own.
//!
//! The two messages are those of the `NK` handshake against that key. Only the private key opens
//! the first and gives the second. No session comes of it.

use snow::HandshakeState;

use crate::{
    keys::{MachineKey, MachineSecret},
    noise::{CONNECT, Refused, builder, read, wiping_the_stack, write},
};

/// Never the start of a session between a client and a machine: see `noise::Context`.
const LABEL: &[u8] = b"RustyCrew key check 1\0";

/// The side that asks, until the answer comes.
pub struct KeyCheck(Box<HandshakeState>);

impl KeyCheck {
    /// Returns the question to send. Each is new, and good for one answer. `context` says what
    /// the proof is for: both ends must give the same. `None` for a key that nobody can have.
    pub fn ask(key: &MachineKey, context: &[u8]) -> Option<(Self, Vec<u8>)> {
        let ask = || -> Result<_, Refused> {
            let prologue = [LABEL, context].concat();
            let mut state = Box::new(
                builder(CONNECT, &prologue)?
                    .remote_public_key(key.as_bytes())?
                    .build_initiator()?,
            );
            let question = write(&mut state)?;
            Ok((Self(state), question))
        };
        wiping_the_stack(ask).ok()
    }

    pub fn passes(mut self, answer: &[u8]) -> bool {
        wiping_the_stack(|| read(&mut self.0, answer)).is_ok()
    }
}

impl MachineSecret {
    /// Answers the question of a [`KeyCheck`]. `None` when it was made for another key or
    /// another purpose.
    pub fn answer_check(&self, question: &[u8], context: &[u8]) -> Option<Vec<u8>> {
        let answer = || -> Result<_, Refused> {
            let prologue = [LABEL, context].concat();
            let mut state = Box::new(
                builder(CONNECT, &prologue)?
                    .local_private_key(self.expose())?
                    .build_responder()?,
            );
            read(&mut state, question)?;
            write(&mut state)
        };
        wiping_the_stack(answer).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_private_key_answers_and_only_once() {
        let desk = MachineSecret::generate().unwrap();
        let ask = |context| KeyCheck::ask(&desk.public(), context).unwrap();
        let (check, question) = ask(b"here");
        let answer = desk.answer_check(&question, b"here").unwrap();
        assert!(check.passes(&answer));

        let (check, _) = ask(b"here");
        assert!(!check.passes(&answer), "an answer to an earlier question");
        assert!(desk.answer_check(&question, b"there").is_none());
        let other = MachineSecret::generate().unwrap();
        assert!(other.answer_check(&question, b"here").is_none());

        for length in [0, 1, answer.len() - 1] {
            assert!(!ask(b"here").0.passes(&answer[..length]), "{length}");
            assert!(desk.answer_check(&question[..length], b"here").is_none());
        }
        // Answers that need no key at all.
        assert!(!ask(b"").0.passes(&[0; 48]));
        assert!(!ask(b"").0.passes(&[0; 4096]));
    }

    #[test]
    fn a_key_without_strength_is_refused() {
        assert!(KeyCheck::ask(&MachineKey::from_bytes([0; 32]), b"").is_none());
    }
}
