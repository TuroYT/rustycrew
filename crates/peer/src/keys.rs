//! Keys, codes and signatures. Secret ones are wiped when dropped and never shown by `Debug`.

use std::fmt;

use hkdf::Hkdf;
use p256::ecdsa::{self, VerifyingKey, signature::Verifier};
use sha2::Sha256;
use snow::{params::DHChoice, resolvers::CryptoResolver};
use zeroize::{Zeroize, Zeroizing};

use crate::{
    limits::MAX_ABOUT,
    noise::{Wiping, wiping_the_stack},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("a pairing code has 12 letters and digits")]
    Code,
    #[error("not a P-256 public key")]
    DeviceKey,
    #[error("not a P-256 signature")]
    Signature,
    #[error("the system gives no random bytes")]
    Random,
}

/// 32 secret bytes that stay at one address, so that moving them leaves no copy behind and the
/// wiping reaches the only one.
#[derive(Default)]
struct Secret(Box<Zeroizing<[u8; 32]>>);

impl Secret {
    /// Wipes the copy that the caller gave.
    fn from_bytes(mut bytes: [u8; 32]) -> Self {
        let mut secret = Self::default();
        secret.0.copy_from_slice(&bytes);
        bytes.zeroize();
        secret
    }
}

impl Clone for Secret {
    /// From one box to the other. The derived one would go through the stack and leave the
    /// secret there.
    fn clone(&self) -> Self {
        let mut secret = Self::default();
        secret.0.copy_from_slice(self.0.as_slice());
        secret
    }
}

/// A machine's X25519 private key.
#[derive(Clone)]
pub struct MachineSecret(Secret);

impl MachineSecret {
    pub fn generate() -> Result<Self, KeyError> {
        let mut bytes = Secret::default();
        getrandom::fill(bytes.0.as_mut_slice()).map_err(|_| KeyError::Random)?;
        Ok(Self(bytes))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Secret::from_bytes(bytes))
    }

    /// The secret itself, to write it to its file.
    pub fn expose(&self) -> &[u8; 32] {
        &self.0.0
    }

    pub fn public(&self) -> MachineKey {
        let mut dh = Wiping
            .resolve_dh(&DHChoice::Curve25519)
            .expect("the manifest turns this curve on");
        dh.set(self.expose());
        let mut key = [0; 32];
        key.copy_from_slice(dh.pubkey());
        MachineKey(key)
    }
}

impl fmt::Debug for MachineSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MachineSecret(hidden)")
    }
}

/// A machine's X25519 public key: its identity for the devices that pinned it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MachineKey([u8; 32]);

impl MachineKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for MachineKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MachineKey({}…)", hex(&self.0[..4]))
    }
}

/// The key made from a pairing code. It is as secret as the code while the code is valid.
#[derive(Clone)]
pub struct PairingKey(Secret);

const CODE_CHARS: usize = 12;
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

impl PairingKey {
    /// Accepts a code as people type it: any case and separators, `O` for `0`, `I` and `L`
    /// for `1`.
    pub fn from_code(typed: &str) -> Result<Self, KeyError> {
        let mut code = Zeroizing::new([0; CODE_CHARS]);
        let mut length = 0;
        for typed in typed.bytes().filter(u8::is_ascii_alphanumeric) {
            let typed = match typed.to_ascii_uppercase() {
                b'O' => b'0',
                b'I' | b'L' => b'1',
                other => other,
            };
            if !CODE_ALPHABET.contains(&typed) {
                return Err(KeyError::Code);
            }
            *code.get_mut(length).ok_or(KeyError::Code)? = typed;
            length += 1;
        }
        if length != CODE_CHARS {
            return Err(KeyError::Code);
        }
        let mut key = Secret::default();
        Hkdf::<Sha256>::new(Some(b"RustyCrew pairing 1"), code.as_ref())
            .expand(b"psk", key.0.as_mut_slice())
            .map_err(|_| KeyError::Code)?;
        Ok(Self(key))
    }

    /// The key as the machine stored it with the code.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Secret::from_bytes(bytes))
    }

    /// The secret itself, to store it until the code ends.
    pub fn expose(&self) -> &[u8; 32] {
        &self.0.0
    }
}

impl fmt::Debug for PairingKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PairingKey(hidden)")
    }
}

/// A device's P-256 public key: 65 bytes, uncompressed. WebCrypto exports it as `raw`, and it is
/// the end of the `SubjectPublicKeyInfo` that the Android Keystore gives.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeviceKey([u8; Self::BYTES]);

impl DeviceKey {
    pub const BYTES: usize = 65;

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, KeyError> {
        let bytes: [u8; Self::BYTES] = bytes.try_into().map_err(|_| KeyError::DeviceKey)?;
        VerifyingKey::from_sec1_bytes(&bytes).map_err(|_| KeyError::DeviceKey)?;
        Ok(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; Self::BYTES] {
        &self.0
    }

    pub(crate) fn verifies(&self, challenge: &Challenge, signature: &Signature) -> bool {
        VerifyingKey::from_sec1_bytes(&self.0).is_ok_and(|key| {
            ecdsa::Signature::from_slice(&signature.0)
                .is_ok_and(|signature| key.verify(challenge.message(), &signature).is_ok())
        })
    }
}

impl fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceKey({}…)", hex(&self.0[1..5]))
    }
}

/// An ECDSA signature with SHA-256.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signature([u8; Self::BYTES]);

impl Signature {
    pub const BYTES: usize = 64;

    /// `r` then `s`, as WebCrypto gives it.
    pub fn from_raw(bytes: &[u8]) -> Result<Self, KeyError> {
        ecdsa::Signature::from_slice(bytes)
            .map(|signature| Self(signature.to_bytes().into()))
            .map_err(|_| KeyError::Signature)
    }

    /// ASN.1, as the Android Keystore gives it.
    pub fn from_der(bytes: &[u8]) -> Result<Self, KeyError> {
        ecdsa::Signature::from_der(bytes)
            .map(|signature| Self(signature.to_bytes().into()))
            .map_err(|_| KeyError::Signature)
    }

    pub(crate) fn as_bytes(&self) -> &[u8; Self::BYTES] {
        &self.0
    }
}

const CHALLENGE_LABEL: &[u8] = b"RustyCrew device proof 1\0";

/// What a device signs to prove itself: a label and the hash of this one handshake. The hash
/// covers both sides' fresh keys, so a signature is worth nothing on any other connection.
#[derive(Clone, PartialEq, Eq)]
pub struct Challenge(Vec<u8>);

impl Challenge {
    pub(crate) fn new(handshake_hash: &[u8]) -> Self {
        Self([CHALLENGE_LABEL, handshake_hash].concat())
    }

    /// The bytes to sign with ECDSA and SHA-256. The signer does the hashing.
    pub fn message(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Challenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Challenge")
    }
}

/// A device key that signs without leaving its keeper, such as WebCrypto or the Android
/// Keystore. Both answer later, and so does [`Proof::make`], which borrows nothing of the link:
/// other circuits go on meanwhile.
pub trait DeviceSigner {
    type Error;

    fn key(&self) -> DeviceKey;

    fn sign(&self, challenge: &Challenge) -> impl Future<Output = Result<Signature, Self::Error>>;
}

/// A device's answer to a [`Challenge`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub device: DeviceKey,
    pub signature: Signature,
    /// What the device says of itself, up to [`MAX_ABOUT`] bytes: its name, for a pairing.
    pub about: Vec<u8>,
}

impl Proof {
    pub async fn make<S: DeviceSigner>(
        signer: &S,
        challenge: &Challenge,
        about: Vec<u8>,
    ) -> Result<Self, S::Error> {
        Ok(Self {
            device: signer.key(),
            signature: signer.sign(challenge).await?,
            about,
        })
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        [
            self.device.as_bytes().as_slice(),
            self.signature.as_bytes(),
            &self.about,
        ]
        .concat()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let (device, rest) = bytes.split_at_checked(DeviceKey::BYTES)?;
        let (signature, about) = rest.split_at_checked(Signature::BYTES)?;
        (about.len() <= MAX_ABOUT).then_some(())?;
        Some(Self {
            device: DeviceKey::from_bytes(device).ok()?,
            signature: Signature::from_raw(signature).ok()?,
            about: about.to_vec(),
        })
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
