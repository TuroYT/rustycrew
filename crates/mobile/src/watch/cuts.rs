//! How often the other end should send a sign of life, and what proxies on the way make of it.

use rustycrew_i18n::t;
use std::time::Duration;

/// Phones and routers keep a quiet connection for longer than this.
const USUAL: Duration = Duration::from_secs(4 * 60);
/// A connection cut sooner than this was not idle.
const SHORTEST: Duration = Duration::from_secs(10);
/// How far the ages of cuts by one timer may be apart.
const DRIFT: Duration = Duration::from_secs(2);
const PROOF: usize = 3;

/// The last connections to one address. A proxy that closes idle ones does it at a constant age.
#[derive(Debug, Default)]
pub(super) struct Cuts {
    ages: Vec<Duration>,
    limit: Option<Duration>,
}

impl Cuts {
    /// A connection was closed after this time without a byte. Returns whether that taught
    /// something.
    pub fn note(&mut self, idle: Duration) -> bool {
        // After a longer silence it was not idle: the sign of life did not come.
        if !(SHORTEST..self.every()).contains(&idle) {
            self.ages.clear();
            return false;
        }
        let same = |age: &Duration| age.abs_diff(idle) <= DRIFT;
        self.ages.retain(same);
        self.ages.push(idle);
        if self.ages.len() < PROOF {
            return false;
        }
        self.limit = self.ages.iter().min().copied();
        self.ages.clear();
        true
    }

    /// How often to ask for signs of life: often enough for a proxy that was recognised.
    pub fn every(&self) -> Duration {
        self.limit.map_or(USUAL, |limit| limit * 3 / 4)
    }

    /// What the user can do about it.
    pub fn advice(&self) -> Option<String> {
        let limit = (self.limit?.as_secs_f64() / 5.0).round() * 5.0;
        Some(t!(
            format!(
                "Your proxy closes idle connections after {limit} s, so this phone is woken up more often. Set a longer limit there, 15 minutes for instance: proxy_read_timeout 15m; in nginx."
            ),
            format!(
                "Votre proxy ferme les connexions inactives après {limit} s, ce qui réveille ce téléphone plus souvent. Allongez ce délai sur le proxy, à 15 minutes par exemple : proxy_read_timeout 15m; dans nginx."
            )
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(seconds: f64) -> Duration {
        Duration::from_secs_f64(seconds)
    }

    #[test]
    fn three_cuts_at_one_age_are_a_proxy() {
        let mut cuts = Cuts::default();
        assert_eq!((cuts.every(), cuts.advice()), (USUAL, None));
        assert!(!cuts.note(seconds(60.1)));
        assert!(!cuts.note(seconds(60.9)));
        assert!(cuts.note(seconds(59.9)));
        assert!(cuts.advice().unwrap().contains("after 60 s"));
        assert!(cuts.every() > seconds(44.0) && cuts.every() < seconds(46.0));
        // The signs now come in time, and what is cut later is something else.
        assert!(!cuts.note(seconds(60.0)));
    }

    #[test]
    fn a_shorter_limit_behind_the_first_one_is_found_too() {
        let mut cuts = Cuts::default();
        for _ in 0..PROOF {
            cuts.note(seconds(60.0));
        }
        for _ in 0..PROOF {
            cuts.note(seconds(30.0));
        }
        assert_eq!(cuts.every(), seconds(22.5));
    }

    #[test]
    fn cuts_at_any_age_are_no_proxy() {
        let mut cuts = Cuts::default();
        for age in [60.0, 20.0, 61.0, 90.0, 9.9, 60.0, 60.0, 240.0, 60.0, 485.0] {
            assert!(!cuts.note(seconds(age)), "{age}");
        }
        assert_eq!(cuts.advice(), None);
    }
}
