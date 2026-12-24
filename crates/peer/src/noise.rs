//! The two handshakes and the session they give, on top of `snow`.
//!
//! - Pairing: `NNpsk0`, with the key made from the code. The machine tries each valid code.
//! - Connection: `NK`, against the machine's pinned key.
//!
//! In both, the client speaks first, the machine answers, and the device then signs the hash of
//! the handshake inside the session (see [`crate::Challenge`]).

use std::hint::black_box;

use snow::{
    Builder, HandshakeState, TransportState,
    params::{CipherChoice, DHChoice, HashChoice},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Random},
};

use crate::{
    frame::{Purpose, Versions},
    keys::{Challenge, MachineKey, MachineSecret, PairingKey},
    limits::{MAX_PAYLOAD, TAG_BYTES},
};

const PAIR: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const CONNECT: &str = "Noise_NK_25519_ChaChaPoly_BLAKE2s";
/// Room for an ephemeral key, a machine key and the tag of the payload.
const MAX_HANDSHAKE: usize = 128;

/// Both ends must have used the same key or code, versions and purpose, and nothing may have
/// changed on the way. Which of these failed is not known, on purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Refused;

impl From<snow::Error> for Refused {
    fn from(_: snow::Error) -> Self {
        Self
    }
}

/// Everything said in clear before the handshake, plus the key the client expects. Every field
/// has a fixed length, so two different contexts never give the same bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Context {
    pub purpose: Purpose,
    pub client: Versions,
    pub machine: Versions,
}

impl Context {
    /// `machine` is `None` for a pairing: the device learns the key inside the handshake.
    fn prologue(&self, machine: Option<&MachineKey>) -> Vec<u8> {
        [
            b"RustyCrew peer\0".as_slice(),
            &[self.purpose as u8],
            &self.client.encode(),
            &self.machine.encode(),
            &[u8::from(machine.is_some())],
            machine.map_or(&[0; 32][..], |key| key.as_bytes()),
        ]
        .concat()
    }
}

/// What a client holds when it starts.
#[derive(Clone, Debug)]
pub enum Goal {
    /// Connect to a machine whose key was pinned.
    Connect(MachineKey),
    /// Pair with the machine that made this code.
    Pair(PairingKey),
}

impl Goal {
    pub(crate) fn purpose(&self) -> Purpose {
        match self {
            Self::Connect(_) => Purpose::Connect,
            Self::Pair(_) => Purpose::Pair,
        }
    }
}

/// The client between its message and the machine's answer.
pub(crate) struct Initiator {
    state: Box<HandshakeState>,
    pinned: Option<MachineKey>,
}

impl Initiator {
    pub fn start(goal: &Goal, context: &Context) -> Result<(Self, Vec<u8>), Refused> {
        let pinned = match goal {
            Goal::Connect(key) => Some(*key),
            Goal::Pair(_) => None,
        };
        let prologue = context.prologue(pinned.as_ref());
        let state = match goal {
            Goal::Connect(key) => builder(CONNECT, &prologue)?
                .remote_public_key(key.as_bytes())?
                .build_initiator()?,
            Goal::Pair(key) => builder(PAIR, &prologue)?
                .psk(0, key.expose())?
                .build_initiator()?,
        };
        let mut state = Box::new(state);
        let hello = write(&mut state, &[])?;
        Ok((Self { state, pinned }, hello))
    }

    /// Reads the machine's answer. Returns the machine's key: the pinned one, or the one given
    /// by a machine that knows the code.
    pub fn finish(mut self, answer: &[u8]) -> Result<(Session, MachineKey), Refused> {
        let given = read(&mut self.state, answer)?;
        let machine = match self.pinned {
            Some(key) if given.is_empty() => key,
            Some(_) => return Err(Refused),
            None => MachineKey::from_bytes(given.as_slice().try_into().map_err(|_| Refused)?),
        };
        Ok((Session::new(self.state)?, machine))
    }
}

/// A code that is valid now, and the caller's name for it.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub id: String,
    pub key: PairingKey,
}

/// The machine while it waits for the client's first message.
pub(crate) enum Responder {
    Connect {
        state: Box<HandshakeState>,
    },
    Pair {
        prologue: Vec<u8>,
        machine: MachineKey,
        codes: Vec<Candidate>,
    },
}

impl Responder {
    pub fn new(
        secret: &MachineSecret,
        codes: Vec<Candidate>,
        context: &Context,
    ) -> Result<Self, Refused> {
        let machine = secret.public();
        Ok(match context.purpose {
            Purpose::Connect => Self::Connect {
                state: Box::new(
                    builder(CONNECT, &context.prologue(Some(&machine)))?
                        .local_private_key(secret.expose())?
                        .build_responder()?,
                ),
            },
            Purpose::Pair => Self::Pair {
                prologue: context.prologue(None),
                machine,
                codes,
            },
        })
    }

    /// Returns the session, the answer to send and, for a pairing, the code that fits.
    pub fn answer(self, hello: &[u8]) -> Result<(Session, Vec<u8>, Option<String>), Refused> {
        match self {
            Self::Connect { mut state } => {
                read(&mut state, hello)?;
                let answer = write(&mut state, &[])?;
                Ok((Session::new(state)?, answer, None))
            }
            Self::Pair {
                prologue,
                machine,
                codes,
            } => {
                for Candidate { id, key } in codes {
                    let mut state = Box::new(
                        builder(PAIR, &prologue)?
                            .psk(0, key.expose())?
                            .build_responder()?,
                    );
                    let fits = read(&mut state, hello).is_ok();
                    // Not needed again: `psk0` is the first thing the first message uses.
                    state.set_psk(0, &[0; 32])?;
                    if fits {
                        let answer = write(&mut state, machine.as_bytes())?;
                        return Ok((Session::new(state)?, answer, Some(id)));
                    }
                }
                Err(Refused)
            }
        }
    }
}

fn builder<'a>(name: &str, prologue: &'a [u8]) -> Result<Builder<'a>, Refused> {
    Ok(Builder::with_resolver(name.parse()?, Box::new(Wiping)).prologue(prologue)?)
}

fn write(state: &mut HandshakeState, payload: &[u8]) -> Result<Vec<u8>, Refused> {
    let mut message = vec![0; MAX_HANDSHAKE];
    let length = state.write_message(payload, &mut message)?;
    message.truncate(length);
    Ok(message)
}

fn read(state: &mut HandshakeState, message: &[u8]) -> Result<Vec<u8>, Refused> {
    if message.len() > MAX_HANDSHAKE {
        return Err(Refused);
    }
    let mut payload = vec![0; MAX_HANDSHAKE];
    let length = state.read_message(message, &mut payload)?;
    payload.truncate(length);
    Ok(payload)
}

/// Keys for both directions. Each message has the next number as its nonce, so one that is
/// altered, repeated, left out or moved does not open.
pub(crate) struct Session {
    state: TransportState,
    challenge: Challenge,
}

impl Session {
    fn new(mut state: Box<HandshakeState>) -> Result<Self, Refused> {
        let challenge = Challenge::new(state.get_handshake_hash());
        state.set_psk(0, &[0; 32])?;
        Ok(Self {
            state: state.into_transport_mode()?,
            challenge,
        })
    }

    pub fn challenge(&self) -> &Challenge {
        &self.challenge
    }

    /// Appends the encrypted message to `out`.
    pub fn seal(&mut self, clear: &[u8], out: &mut Vec<u8>) -> Result<(), Refused> {
        let start = out.len();
        out.resize(start + clear.len() + TAG_BYTES, 0);
        self.state.write_message(clear, &mut out[start..])?;
        Ok(())
    }

    pub fn open(&mut self, sealed: &[u8]) -> Result<Vec<u8>, Refused> {
        if sealed.len() > MAX_PAYLOAD {
            return Err(Refused);
        }
        let mut clear = vec![0; sealed.len().saturating_sub(TAG_BYTES)];
        self.state.read_message(sealed, &mut clear)?;
        Ok(clear)
    }
}

/// The primitives of `snow`, made to forget their keys when dropped, which `snow` 0.10 does not
/// do. It also refuses a key exchange whose result is all zeros, as RFC 7748 advises.
pub(crate) struct Wiping;

impl CryptoResolver for Wiping {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        DefaultResolver.resolve_rng()
    }

    fn resolve_dh(&self, choice: &DHChoice) -> Option<Box<dyn Dh>> {
        Some(Box::new(WipedDh(DefaultResolver.resolve_dh(choice)?)))
    }

    fn resolve_hash(&self, choice: &HashChoice) -> Option<Box<dyn Hash>> {
        DefaultResolver.resolve_hash(choice)
    }

    fn resolve_cipher(&self, choice: &CipherChoice) -> Option<Box<dyn Cipher>> {
        Some(Box::new(WipedCipher(
            DefaultResolver.resolve_cipher(choice)?,
        )))
    }
}

struct WipedDh(Box<dyn Dh>);

impl Drop for WipedDh {
    fn drop(&mut self) {
        self.0.set(&[0; 32]);
        black_box(self.0.privkey());
    }
}

impl Dh for WipedDh {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn pub_len(&self) -> usize {
        self.0.pub_len()
    }
    fn priv_len(&self) -> usize {
        self.0.priv_len()
    }
    fn set(&mut self, privkey: &[u8]) {
        self.0.set(privkey);
    }
    fn generate(&mut self, rng: &mut dyn Random) -> Result<(), snow::Error> {
        self.0.generate(rng)
    }
    fn pubkey(&self) -> &[u8] {
        self.0.pubkey()
    }
    fn privkey(&self) -> &[u8] {
        self.0.privkey()
    }
    fn dh(&self, pubkey: &[u8], out: &mut [u8]) -> Result<(), snow::Error> {
        self.0.dh(pubkey, out)?;
        if out.iter().fold(0, |all, byte| all | byte) == 0 {
            return Err(snow::Error::Dh);
        }
        Ok(())
    }
}

struct WipedCipher(Box<dyn Cipher>);

impl Drop for WipedCipher {
    fn drop(&mut self) {
        self.0.set(&[0; 32]);
        black_box(&*self.0);
    }
}

impl Cipher for WipedCipher {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn set(&mut self, key: &[u8; 32]) {
        self.0.set(key);
    }
    fn encrypt(&self, nonce: u64, authtext: &[u8], plaintext: &[u8], out: &mut [u8]) -> usize {
        self.0.encrypt(nonce, authtext, plaintext, out)
    }
    fn decrypt(
        &self,
        nonce: u64,
        authtext: &[u8],
        ciphertext: &[u8],
        out: &mut [u8],
    ) -> Result<usize, snow::Error> {
        self.0.decrypt(nonce, authtext, ciphertext, out)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    #[cfg(target_arch = "wasm32")]
    use wasm_bindgen_test::wasm_bindgen_test as test;

    #[derive(Clone, Default)]
    struct Spy(Arc<Mutex<Vec<u8>>>);

    impl Cipher for Spy {
        fn name(&self) -> &'static str {
            "spy"
        }
        fn set(&mut self, key: &[u8; 32]) {
            *self.0.lock().unwrap() = key.to_vec();
        }
        fn encrypt(&self, _: u64, _: &[u8], _: &[u8], _: &mut [u8]) -> usize {
            0
        }
        fn decrypt(&self, _: u64, _: &[u8], _: &[u8], _: &mut [u8]) -> Result<usize, snow::Error> {
            Ok(0)
        }
    }

    #[test]
    fn a_dropped_cipher_forgets_its_key() {
        let spy = Spy::default();
        let mut cipher = WipedCipher(Box::new(spy.clone()));
        cipher.set(&[7; 32]);
        assert_eq!(*spy.0.lock().unwrap(), [7; 32]);
        drop(cipher);
        assert_eq!(*spy.0.lock().unwrap(), [0; 32]);
    }

    #[test]
    fn a_key_exchange_that_gives_zeros_is_refused() {
        // The point of order one: any private key gives zeros with it.
        let context = Context {
            purpose: Purpose::Connect,
            client: Versions::CURRENT,
            machine: Versions::CURRENT,
        };
        let goal = Goal::Connect(MachineKey::from_bytes([0; 32]));
        assert!(Initiator::start(&goal, &context).is_err());
    }

    /// A change here would lock out every machine and client of another version.
    #[test]
    fn the_prologue_does_not_change() {
        let context = Context {
            purpose: Purpose::Connect,
            client: Versions {
                oldest: 1,
                newest: 2,
            },
            machine: Versions {
                oldest: 3,
                newest: 4,
            },
        };
        let key = MachineKey::from_bytes([9; 32]);
        let expected = [
            b"RustyCrew peer\0\x02".as_slice(),
            &[0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4, 1],
            &[9; 32],
        ]
        .concat();
        assert_eq!(context.prologue(Some(&key)), expected);
    }
}
