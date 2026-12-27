//! How fast the sockets of one member may send, so that one account cannot take the whole line
//! of the server. The owner is not slowed.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::Duration,
};
use tokio::time::Instant;

/// Bytes each second, for all the sockets of an account together.
const RATE: u64 = 4 * 1024 * 1024;
/// Bytes that pass at once after a quiet time: a picture or a file is not slowed.
const BURST: u64 = 64 * 1024 * 1024;
/// Accounts remembered before those that are quiet again are forgotten.
const MANY: usize = 1024;

/// For each account, when it will have paid for all that it sent.
#[derive(Default)]
pub struct Throttle(Mutex<HashMap<String, Instant>>);

fn time_of(bytes: u64) -> Duration {
    Duration::from_nanos(bytes.saturating_mul(1_000_000_000) / RATE)
}

impl Throttle {
    /// Counts `bytes` of an account, and says how long to wait before reading more.
    pub fn take(&self, account: &str, bytes: usize, now: Instant) -> Duration {
        let mut paid = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if paid.len() >= MANY && !paid.contains_key(account) {
            paid.retain(|_, at| *at > now);
        }
        let at = paid.entry(account.to_owned()).or_insert(now);
        *at = (*at).max(now) + time_of(bytes as u64);
        (*at - now).saturating_sub(time_of(BURST))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_passes_and_what_follows_waits() {
        let throttle = Throttle::default();
        let now = Instant::now();
        let burst = BURST as usize;
        assert_eq!(throttle.take("bob", burst, now), Duration::ZERO);
        assert_eq!(
            throttle.take("bob", RATE as usize, now),
            Duration::from_secs(1)
        );
        // Someone else is not slowed, and time pays the debt.
        assert_eq!(throttle.take("eve", burst, now), Duration::ZERO);
        let later = now + Duration::from_secs(60);
        assert_eq!(throttle.take("bob", burst, later), Duration::ZERO);
    }
}
