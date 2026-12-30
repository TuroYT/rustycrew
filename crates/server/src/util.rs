//! Small helpers.

use rustycrew_proto::{ErrorCode, Millis, RpcError};
use sha2::{Digest, Sha256};
use std::{
    fmt::{Display, Write},
    sync::{Mutex, MutexGuard, PoisonError},
};

pub fn now() -> Millis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as Millis)
}

/// A sortable unique id with a readable prefix, e.g. `thr_0192…`.
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::now_v7().simple())
}

/// Locks a mutex that another thread may have left by panicking: nothing here panics halfway
/// through an update, so what it guards is sound.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Logs the cause and gives the user a message without internals.
pub fn internal(error: impl Display) -> RpcError {
    tracing::error!("{error}");
    RpcError::new(
        ErrorCode::Internal,
        "Something went wrong on the server. Its log has the details.",
    )
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the operating system provides random bytes");
    bytes
}

/// 256 random bits as lowercase hex.
pub fn random_token() -> String {
    hex(&random_bytes::<32>())
}

pub fn sha256_hex(data: impl AsRef<[u8]>) -> String {
    hex(&Sha256::digest(data))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// The first `limit` characters.
pub fn first_chars(text: &str, limit: usize) -> &str {
    text.char_indices()
        .nth(limit)
        .map_or(text, |(end, _)| &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_and_tokens() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let token = random_token();
        assert_eq!(token.len(), 64);
        assert_ne!(token, random_token());
    }

    #[test]
    fn text_is_cut_between_characters() {
        assert_eq!(first_chars("héllo", 2), "hé");
        assert_eq!(first_chars("hé", 2), "hé");
        assert_eq!(first_chars("hé", 0), "");
        assert_eq!(first_chars("", 3), "");
        assert_eq!(first_chars("a👩‍🚀", 2), "a👩");
    }
}
