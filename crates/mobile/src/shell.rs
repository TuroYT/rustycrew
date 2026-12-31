//! What the shell gives the core: keys, a file, and a place for what arrives.

use crate::{error::CoreError, session::SessionState};
use rustycrew_i18n::Lang;
use rustycrew_peer::{Challenge, DeviceKey, Signature};
use rustycrew_proto::{MAX_ATTACHMENT_BYTES, MAX_ATTACHMENTS};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum ShellError {
    #[error("{reason}")]
    Failed { reason: String },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for ShellError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed {
            reason: error.reason,
        }
    }
}

/// P-256 keys that never leave their keeper: the Android Keystore. Calls may block.
#[uniffi::export(with_foreign)]
pub trait Keystore: Send + Sync {
    /// Makes a key and returns its public half, as 65 bytes or as the `SubjectPublicKeyInfo`
    /// that `PublicKey.getEncoded()` gives.
    fn create(&self, alias: String) -> Result<Vec<u8>, ShellError>;
    /// ECDSA with SHA-256 over `message`, as ASN.1: `SHA256withECDSA` in Java.
    fn sign(&self, alias: String, message: Vec<u8>) -> Result<Vec<u8>, ShellError>;
    /// Deleting a key that does not exist is not an error.
    fn delete(&self, alias: String) -> Result<(), ShellError>;
}

/// One small file that the shell encrypts. Calls may block.
#[uniffi::export(with_foreign)]
pub trait Vault: Send + Sync {
    /// `None` when nothing was saved yet.
    fn load(&self) -> Result<Option<Vec<u8>>, ShellError>;
    /// Replaces the file whole, or fails and leaves the old one.
    fn save(&self, bytes: Vec<u8>) -> Result<(), ShellError>;
}

/// Where a session says what happens. Calls come one at a time and must return quickly.
#[uniffi::export(with_foreign)]
pub trait Page: Send + Sync {
    /// One binary message for the page. Its format is in `bridge.rs`.
    fn receive(&self, frame: Vec<u8>);
    fn state(&self, state: SessionState);
}

/// What a message can take of what another app shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ShareLimits {
    pub files: u32,
    /// Of one file.
    pub bytes: u64,
}

#[uniffi::export]
pub fn share_limits() -> ShareLimits {
    ShareLimits {
        files: MAX_ATTACHMENTS as u32,
        bytes: MAX_ATTACHMENT_BYTES as u64,
    }
}

/// The language of every sentence from now on: that of the app's own texts, as a tag such as
/// `fr`. English until this is called.
#[uniffi::export]
pub fn set_language(tag: String) {
    rustycrew_i18n::set(Lang::from_tag(&tag));
}

/// Runs a call of the shell that may block away from the network threads.
pub(crate) async fn blocking<T: Send + 'static>(
    call: impl FnOnce() -> Result<T, CoreError> + Send + 'static,
) -> Result<T, CoreError> {
    tokio::task::spawn_blocking(call)
        .await
        .unwrap_or_else(|error| Err(CoreError::Keystore(error.to_string())))
}

pub(crate) async fn create_key(
    keys: Arc<dyn Keystore>,
    alias: String,
) -> Result<DeviceKey, CoreError> {
    blocking(move || {
        let public = keys.create(alias).map_err(keystore)?;
        // The point is the end of the `SubjectPublicKeyInfo`.
        let point = public.len().saturating_sub(DeviceKey::BYTES);
        DeviceKey::from_bytes(&public[point..]).map_err(keystore)
    })
    .await
}

pub(crate) async fn sign(
    keys: Arc<dyn Keystore>,
    alias: String,
    challenge: Challenge,
) -> Result<Signature, CoreError> {
    blocking(move || {
        let signature = keys
            .sign(alias, challenge.message().to_vec())
            .map_err(keystore)?;
        Signature::from_der(&signature).map_err(keystore)
    })
    .await
}

pub(crate) async fn delete_key(keys: Arc<dyn Keystore>, alias: String) -> Result<(), CoreError> {
    blocking(move || keys.delete(alias).map_err(keystore)).await
}

fn keystore(error: impl std::fmt::Display) -> CoreError {
    CoreError::Keystore(error.to_string())
}
