//! Slows down whoever guesses passwords or codes.
//!
//! Each key has an allowance of tries that fills up again with time. A browser that signed in
//! before has one of its own, so that someone who knows a name cannot keep its owner out.

use rustycrew_connect_api::Millis;
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Mutex, PoisonError},
    time::Duration,
};
use tokio::time::Instant;

/// What a try is counted against.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// In lower case.
    Name(String),
    Address(IpAddr),
    /// Browsers that never signed in here, from one network.
    SignInNetwork(IpAddr),
    /// The digest of the cookie of a browser that signed in before.
    Browser(String),
    /// The id of a session, for what needs the password again.
    Session(i64),
    /// Accounts that strangers create: from one home, from one network, and in all.
    SignUp(IpAddr),
    SignUpNetwork(IpAddr),
    SignUps,
    /// The id of an account, for the sockets of its machines.
    Sockets(String),
    /// Machines that ask to be added: from one home, and from one network.
    Linking(IpAddr),
    LinkingNetwork(IpAddr),
    /// Lines of the log about machines that did not prove their key.
    Unproven,
}

impl Key {
    /// Tries at once, and how long one takes to come back. An address may be shared.
    fn allowance(&self) -> (i64, Millis) {
        match self {
            Self::Address(_) => (30, 20_000),
            Self::SignInNetwork(_) => (120, 5_000),
            Self::SignUp(_) => (3, 20 * 60_000),
            Self::SignUpNetwork(_) => (10, 6 * 60_000),
            Self::SignUps => (30, 2 * 60_000),
            Self::Sockets(_) => (60, 1_000),
            Self::Linking(_) => (20, 3_000),
            Self::LinkingNetwork(_) => (80, 1_000),
            _ => (10, 60_000),
        }
    }

    fn full_after(&self) -> Millis {
        let (tries, each) = self.allowance();
        tries * each
    }
}

/// How much one socket may send that asks for nothing, such as pings.
pub struct Chatter {
    /// When its allowance will be full again.
    full_at: Instant,
}

impl Chatter {
    /// At once, for a line that was stuck. The quickest of our own pings come every 5 s.
    const MOST: u32 = 60;
    const EACH: Duration = Duration::from_secs(1);

    pub fn new(now: Instant) -> Self {
        Self { full_at: now }
    }

    /// Counts one. False when it is too much.
    pub fn allows(&mut self, now: Instant) -> bool {
        let after = self.full_at.max(now) + Self::EACH;
        let allowed = after - now <= Self::EACH * Self::MOST;
        if allowed {
            self.full_at = after;
        }
        allowed
    }
}

/// Keys remembered at most. Beyond it the one that tried least is forgotten.
const MOST_KEYS: usize = 10_000;

/// For each key, when its allowance will be full again. In the past when it is.
#[derive(Default)]
pub struct Limits(Mutex<HashMap<Key, Millis>>);

/// Too many tries. One more is possible after this time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wait(pub Millis);

impl Limits {
    /// Takes one try from every key, or none when one of them has none left.
    pub fn take(&self, keys: &[Key], now: Millis) -> Result<(), Wait> {
        let mut full_at = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let after = |full_at: &HashMap<Key, Millis>, key: &Key| {
            let from = full_at.get(key).copied().unwrap_or(now).max(now);
            from + key.allowance().1
        };
        let wait = keys
            .iter()
            .map(|key| after(&full_at, key) - now - key.full_after())
            .max()
            .unwrap_or(0);
        if wait > 0 {
            return Err(Wait(wait));
        }
        for key in keys {
            let after = after(&full_at, key);
            if full_at.len() >= MOST_KEYS && !full_at.contains_key(key) {
                make_room(&mut full_at, now);
            }
            full_at.insert(key.clone(), after);
        }
        Ok(())
    }

    /// Gives back the try taken by an attempt that was right, or that was not looked at.
    pub fn give_back(&self, keys: &[Key]) {
        let mut full_at = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for key in keys {
            if let Some(at) = full_at.get_mut(key) {
                *at -= key.allowance().1;
            }
        }
    }
}

fn make_room(full_at: &mut HashMap<Key, Millis>, now: Millis) {
    full_at.retain(|_, at| *at > now);
    if full_at.len() < MOST_KEYS {
        return;
    }
    let least = full_at.iter().min_by_key(|(_, at)| **at);
    if let Some(key) = least.map(|(key, _)| key.clone()) {
        full_at.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(name: &str) -> Key {
        Key::Name(name.into())
    }

    #[test]
    fn tries_run_out_and_come_back_one_by_one() {
        let limits = Limits::default();
        let ada = [name("ada")];
        for _ in 0..10 {
            assert_eq!(limits.take(&ada, 1_000), Ok(()));
        }
        assert_eq!(limits.take(&ada, 1_000), Err(Wait(60_000)));
        assert_eq!(limits.take(&ada, 60_999), Err(Wait(1)));
        assert_eq!(limits.take(&ada, 61_000), Ok(()));
        assert_eq!(limits.take(&ada, 61_000), Err(Wait(60_000)));
        // Someone else, and the same one much later.
        assert_eq!(limits.take(&[name("bob")], 1_000), Ok(()));
        for _ in 0..10 {
            assert_eq!(limits.take(&ada, 10_000_000), Ok(()));
        }
        assert!(limits.take(&ada, 10_000_000).is_err());
    }

    #[test]
    fn a_refused_try_costs_nothing_to_the_other_keys() {
        let limits = Limits::default();
        let home = Key::Address("203.0.113.7".parse().unwrap());
        for _ in 0..10 {
            limits.take(&[name("ada")], 0).unwrap();
        }
        for _ in 0..50 {
            assert!(limits.take(&[name("ada"), home.clone()], 0).is_err());
        }
        for _ in 0..30 {
            assert_eq!(limits.take(std::slice::from_ref(&home), 0), Ok(()));
        }
        assert_eq!(limits.take(&[home], 0), Err(Wait(20_000)));
    }

    #[test]
    fn a_right_password_does_not_use_up_the_allowance() {
        let limits = Limits::default();
        let ada = [name("ada")];
        for _ in 0..100 {
            limits.take(&ada, 0).unwrap();
            limits.give_back(&ada);
        }
        for _ in 0..10 {
            limits.take(&ada, 0).unwrap();
        }
        assert!(limits.take(&ada, 0).is_err());
        limits.give_back(&[name("nobody")]);
    }

    #[test]
    fn one_home_cannot_take_the_places_of_its_network_to_add_machines() {
        let limits = Limits::default();
        let network: IpAddr = "2001:db8:1::".parse().unwrap();
        let from = |home: u32| {
            let home = format!("2001:db8:1:{home}::").parse().unwrap();
            [Key::Linking(home), Key::LinkingNetwork(network)]
        };
        for home in 0..4 {
            for _ in 0..20 {
                assert_eq!(limits.take(&from(home), 0), Ok(()));
            }
            assert!(limits.take(&from(home), 0).is_err());
        }
        assert_eq!(limits.take(&from(4), 0), Err(Wait(1_000)));
        assert_eq!(limits.take(&from(4), 999), Err(Wait(1)));
        assert_eq!(limits.take(&from(4), 1_000), Ok(()));
        assert_eq!(limits.take(&from(0), 2_999), Err(Wait(1)));
        assert_eq!(limits.take(&from(0), 3_000), Ok(()));
    }

    #[test]
    fn pings_pass_at_the_pace_of_real_ends_and_not_as_a_flood() {
        let start = Instant::now();
        let mut chatter = Chatter::new(start);
        for _ in 0..60 {
            assert!(chatter.allows(start));
        }
        let second = Duration::from_secs(1);
        let just_before = second - Duration::from_nanos(1);
        assert!(!chatter.allows(start) && !chatter.allows(start + just_before));
        assert!(chatter.allows(start + second) && !chatter.allows(start + second));
        // An hour of the quickest pings, after a flood.
        for turn in 1..720 {
            assert!(chatter.allows(start + second * 5 * turn));
        }
    }

    #[test]
    fn inventing_names_does_not_free_the_one_under_attack() {
        let limits = Limits::default();
        let ada = [name("ada")];
        for _ in 0..10 {
            limits.take(&ada, 0).unwrap();
        }
        for number in 0..MOST_KEYS + 5 {
            limits.take(&[name(&number.to_string())], 0).unwrap();
        }
        assert_eq!(limits.0.lock().unwrap().len(), MOST_KEYS);
        assert!(limits.take(&ada, 0).is_err());
        // Those whose allowance is full again go first, all at once.
        limits.take(&[name("later")], 120_000).unwrap();
        assert_eq!(limits.0.lock().unwrap().len(), 2);
    }
}
