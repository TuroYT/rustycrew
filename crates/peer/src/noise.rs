//! The two handshakes and the session they give, on top of `snow`.
//!
//! - Pairing: `NXpsk0`, with the key made from the code. The machine tries each valid code. Its
//!   answer carries its public key, and opens only if it also holds the private one.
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

const PAIR: &str = "Noise_NXpsk0_25519_ChaChaPoly_BLAKE2s";
pub(crate) const CONNECT: &str = "Noise_NK_25519_ChaChaPoly_BLAKE2s";
/// Room for an ephemeral key, a machine key and their two tags.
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

/// What one side says in its `OPEN`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Offer<'a> {
    pub versions: Versions,
    /// What follows the fields known here, from a later version. Covered without being
    /// understood, so that a relay cannot hide it from both ends.
    pub more: &'a [u8],
}

/// Everything both `OPEN` frames say, plus the key the client expects. Only the target is left
/// out: Connect uses it and may change it, and the machine must not trust it. Lengths are fixed
/// or written first, so two different contexts never give the same bytes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Context<'a> {
    pub purpose: Purpose,
    pub client: Offer<'a>,
    pub machine: Offer<'a>,
}

impl Context<'_> {
    /// `machine` is `None` for a pairing: the device learns the key inside the handshake.
    fn prologue(&self, machine: Option<&MachineKey>) -> Vec<u8> {
        let mut bytes = [
            b"RustyCrew peer\0".as_slice(),
            &[self.purpose as u8, u8::from(machine.is_some())],
            machine.map_or(&[0; 32][..], |key| key.as_bytes()),
        ]
        .concat();
        for offer in [self.client, self.machine] {
            bytes.extend_from_slice(&offer.versions.encode());
            bytes.extend_from_slice(&(offer.more.len() as u64).to_be_bytes());
            bytes.extend_from_slice(offer.more);
        }
        bytes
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
}

impl Initiator {
    pub fn start(goal: &Goal, context: &Context<'_>) -> Result<(Self, Vec<u8>), Refused> {
        wiping_the_stack(|| Self::greet(goal, context))
    }

    fn greet(goal: &Goal, context: &Context<'_>) -> Result<(Self, Vec<u8>), Refused> {
        let state = match goal {
            Goal::Connect(key) => builder(CONNECT, &context.prologue(Some(key)))?
                .remote_public_key(key.as_bytes())?
                .build_initiator()?,
            Goal::Pair(key) => builder(PAIR, &context.prologue(None))?
                .psk(0, key.expose())?
                .build_initiator()?,
        };
        let mut state = Box::new(state);
        let hello = write(&mut state);
        forget_code(&mut state)?;
        Ok((Self { state }, hello?))
    }

    /// Reads the machine's answer. Returns the machine's key: the pinned one, or the one that a
    /// machine that knows the code gave. In both cases the machine has just used the private key.
    pub fn finish(self, answer: &[u8]) -> Result<(Session, MachineKey), Refused> {
        wiping_the_stack(|| self.conclude(answer))
    }

    fn conclude(mut self, answer: &[u8]) -> Result<(Session, MachineKey), Refused> {
        read(&mut self.state, answer)?;
        let machine = self.state.get_remote_static().ok_or(Refused)?;
        let machine = MachineKey::from_bytes(machine.try_into().map_err(|_| Refused)?);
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
        secret: MachineSecret,
        codes: Vec<Candidate>,
    },
}

impl Responder {
    pub fn new(
        secret: &MachineSecret,
        codes: Vec<Candidate>,
        context: &Context<'_>,
    ) -> Result<Self, Refused> {
        wiping_the_stack(|| Self::prepare(secret, codes, context))
    }

    fn prepare(
        secret: &MachineSecret,
        codes: Vec<Candidate>,
        context: &Context<'_>,
    ) -> Result<Self, Refused> {
        Ok(match context.purpose {
            Purpose::Connect => Self::Connect {
                state: Box::new(
                    builder(CONNECT, &context.prologue(Some(&secret.public())))?
                        .local_private_key(secret.expose())?
                        .build_responder()?,
                ),
            },
            Purpose::Pair => Self::Pair {
                prologue: context.prologue(None),
                secret: secret.clone(),
                codes,
            },
        })
    }

    /// Returns the session, the answer to send and, for a pairing, the code that fits.
    pub fn answer(self, hello: &[u8]) -> Result<(Session, Vec<u8>, Option<String>), Refused> {
        wiping_the_stack(|| self.reply(hello))
    }

    fn reply(self, hello: &[u8]) -> Result<(Session, Vec<u8>, Option<String>), Refused> {
        match self {
            Self::Connect { mut state } => {
                read(&mut state, hello)?;
                let answer = write(&mut state)?;
                Ok((Session::new(state)?, answer, None))
            }
            Self::Pair {
                prologue,
                secret,
                codes,
            } => {
                for Candidate { id, key } in codes {
                    let mut state = Box::new(
                        builder(PAIR, &prologue)?
                            .psk(0, key.expose())?
                            .local_private_key(secret.expose())?
                            .build_responder()?,
                    );
                    let fits = read(&mut state, hello).is_ok();
                    forget_code(&mut state)?;
                    if fits {
                        let answer = write(&mut state)?;
                        return Ok((Session::new(state)?, answer, Some(id)));
                    }
                }
                Err(Refused)
            }
        }
    }
}

pub(crate) fn builder<'a>(name: &str, prologue: &'a [u8]) -> Result<Builder<'a>, Refused> {
    Ok(Builder::with_resolver(name.parse()?, Box::new(Wiping)).prologue(prologue)?)
}

/// Overwrites the copy of the pairing key that `snow` keeps. `psk0` is the first thing the first
/// message uses, and nothing uses it again. Called even when the handshake is about to be
/// dropped, since nothing else would do it then.
fn forget_code(state: &mut HandshakeState) -> Result<(), Refused> {
    state.set_psk(0, &[0; 32])?;
    black_box(state);
    Ok(())
}

/// Runs `run`, then overwrites the stack that it used. `snow` returns its states by value, keys
/// included, and each move leaves a copy on the stack. The next value built there can take that
/// copy to the heap in its padding.
pub(crate) fn wiping_the_stack<T>(run: impl FnOnce() -> T) -> T {
    /// Several times what a handshake takes without optimization.
    const DEPTH: usize = 64 * 1024;

    // Neither may be inlined: both must start at the same place of the stack.
    #[inline(never)]
    fn apart<T>(run: impl FnOnce() -> T) -> T {
        run()
    }
    #[inline(never)]
    fn overwrite() {
        black_box(&mut [0_u8; DEPTH]);
    }

    let result = apart(run);
    overwrite();
    result
}

/// The messages of the handshake carry keys and no payload.
pub(crate) fn write(state: &mut HandshakeState) -> Result<Vec<u8>, Refused> {
    let mut message = vec![0; MAX_HANDSHAKE];
    let length = state.write_message(&[], &mut message)?;
    message.truncate(length);
    Ok(message)
}

pub(crate) fn read(state: &mut HandshakeState, message: &[u8]) -> Result<(), Refused> {
    if message.len() > MAX_HANDSHAKE {
        return Err(Refused);
    }
    match state.read_message(message, &mut [0; MAX_HANDSHAKE])? {
        0 => Ok(()),
        _ => Err(Refused),
    }
}

/// Keys for both directions. Each message has the next number as its nonce, so one that is
/// altered, repeated, left out or moved does not open.
pub(crate) struct Session {
    state: TransportState,
    challenge: Challenge,
}

impl Session {
    fn new(state: Box<HandshakeState>) -> Result<Self, Refused> {
        let challenge = Challenge::new(state.get_handshake_hash());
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
        let offer = Offer {
            versions: Versions::CURRENT,
            more: b"",
        };
        // The point of order one: any private key gives zeros with it.
        let context = Context {
            purpose: Purpose::Connect,
            client: offer,
            machine: offer,
        };
        let goal = Goal::Connect(MachineKey::from_bytes([0; 32]));
        assert!(Initiator::start(&goal, &context).is_err());
    }

    /// A machine that says the public key of another and has only its own private key.
    struct Liar {
        claimed: [u8; 32],
    }

    struct LyingDh {
        own: Box<dyn Dh>,
        claimed: [u8; 32],
        is_static: bool,
    }

    impl CryptoResolver for Liar {
        fn resolve_rng(&self) -> Option<Box<dyn Random>> {
            DefaultResolver.resolve_rng()
        }
        fn resolve_dh(&self, choice: &DHChoice) -> Option<Box<dyn Dh>> {
            Some(Box::new(LyingDh {
                own: DefaultResolver.resolve_dh(choice)?,
                claimed: self.claimed,
                is_static: false,
            }))
        }
        fn resolve_hash(&self, choice: &HashChoice) -> Option<Box<dyn Hash>> {
            DefaultResolver.resolve_hash(choice)
        }
        fn resolve_cipher(&self, choice: &CipherChoice) -> Option<Box<dyn Cipher>> {
            DefaultResolver.resolve_cipher(choice)
        }
    }

    impl Dh for LyingDh {
        fn name(&self) -> &'static str {
            self.own.name()
        }
        fn pub_len(&self) -> usize {
            self.own.pub_len()
        }
        fn priv_len(&self) -> usize {
            self.own.priv_len()
        }
        fn set(&mut self, privkey: &[u8]) {
            self.is_static = true;
            self.own.set(privkey);
        }
        fn generate(&mut self, rng: &mut dyn Random) -> Result<(), snow::Error> {
            self.own.generate(rng)
        }
        fn pubkey(&self) -> &[u8] {
            if self.is_static {
                &self.claimed
            } else {
                self.own.pubkey()
            }
        }
        fn privkey(&self) -> &[u8] {
            self.own.privkey()
        }
        fn dh(&self, pubkey: &[u8], out: &mut [u8]) -> Result<(), snow::Error> {
            self.own.dh(pubkey, out)
        }
    }

    #[test]
    fn a_machine_cannot_pair_under_the_key_of_another() {
        let code = PairingKey::from_bytes([3; 32]);
        let own = MachineSecret::from_bytes([6; 32]);
        let victim = MachineSecret::from_bytes([5; 32]).public();
        let offer = Offer {
            versions: Versions::CURRENT,
            more: b"",
        };
        let context = Context {
            purpose: Purpose::Pair,
            client: offer,
            machine: offer,
        };
        // The first one is honest, and shows that this fake machine can pair at all.
        for claimed in [own.public(), victim] {
            let goal = Goal::Pair(code.clone());
            let (client, hello) = Initiator::start(&goal, &context).unwrap();
            let liar = Liar {
                claimed: *claimed.as_bytes(),
            };
            let prologue = context.prologue(None);
            let mut machine = Builder::with_resolver(PAIR.parse().unwrap(), Box::new(liar))
                .prologue(&prologue)
                .unwrap()
                .psk(0, code.expose())
                .unwrap()
                .local_private_key(own.expose())
                .unwrap()
                .build_responder()
                .unwrap();
            read(&mut machine, &hello).unwrap();
            let answer = write(&mut machine).unwrap();
            assert_eq!(answer.len(), 96);
            let finished = client.finish(&answer).map(|(_, machine)| machine);
            if claimed == own.public() {
                assert_eq!(finished, Ok(claimed));
            } else {
                assert_eq!(finished, Err(Refused));
            }
        }
    }

    /// A change here would lock out every machine and client of another version.
    #[test]
    fn the_prologue_does_not_change() {
        let context = Context {
            purpose: Purpose::Connect,
            client: Offer {
                versions: Versions {
                    oldest: 1,
                    newest: 2,
                },
                more: b"xyz",
            },
            machine: Offer {
                versions: Versions {
                    oldest: 3,
                    newest: 4,
                },
                more: b"",
            },
        };
        let key = MachineKey::from_bytes([9; 32]);
        let expected = [
            b"RustyCrew peer\0\x02\x01".as_slice(),
            &[9; 32],
            &[0, 0, 0, 1, 0, 0, 0, 2],
            &[0, 0, 0, 0, 0, 0, 0, 3],
            b"xyz",
            &[0, 0, 0, 3, 0, 0, 0, 4],
            &[0, 0, 0, 0, 0, 0, 0, 0],
        ]
        .concat();
        assert_eq!(context.prologue(Some(&key)), expected);
    }
}
