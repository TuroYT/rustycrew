//! Amounts that several connections of one owner add up, against one limit.

use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

pub(super) struct Tally<K> {
    totals: Arc<Mutex<HashMap<K, usize>>>,
    limit: usize,
}

/// What one connection adds for its owner, until it is dropped.
pub(super) struct Share<K: Eq + Hash> {
    totals: Arc<Mutex<HashMap<K, usize>>>,
    limit: usize,
    owner: K,
    amount: usize,
}

impl<K: Eq + Hash + Clone> Tally<K> {
    pub fn new(limit: usize) -> Self {
        Self {
            totals: Arc::default(),
            limit,
        }
    }

    /// `None` when that would exceed the limit.
    pub fn join(&self, owner: K, amount: usize) -> Option<Share<K>> {
        let mut share = Share {
            totals: self.totals.clone(),
            limit: self.limit,
            owner,
            amount: 0,
        };
        share.set(amount).then_some(share)
    }
}

impl<K: Eq + Hash + Clone> Share<K> {
    /// Changes the amount, and returns whether the total stays within the limit. An amount that
    /// does not grow is always within it.
    pub fn set(&mut self, amount: usize) -> bool {
        if amount == self.amount {
            return true;
        }
        let grows = amount > self.amount;
        let mut totals = lock(&self.totals);
        let total = totals.entry(self.owner.clone()).or_default();
        *total = *total - self.amount + amount;
        self.amount = amount;
        let fits = !grows || *total <= self.limit;
        if *total == 0 {
            totals.remove(&self.owner);
        }
        fits
    }
}

impl<K: Eq + Hash> Drop for Share<K> {
    fn drop(&mut self) {
        let mut totals = lock(&self.totals);
        if let Some(total) = totals.get_mut(&self.owner) {
            *total -= self.amount;
            if *total == 0 {
                totals.remove(&self.owner);
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_of_one_owner_add_up_and_leave_nothing_behind() {
        let tally = Tally::new(3);
        let mut first = tally.join("a", 1).unwrap();
        let second = tally.join("a", 2).unwrap();
        assert!(tally.join("a", 1).is_none(), "one over");
        assert!(tally.join("b", 3).is_some(), "another owner");
        assert!(tally.join("b", 4).is_none());
        assert!(!first.set(2), "one over");
        assert!(first.set(2), "no more than before");
        assert!(first.set(1), "less");
        drop(second);
        assert!(first.set(3), "at the limit");
        assert!(first.set(0));
        assert!(lock(&tally.totals).is_empty());
        drop(first);
        assert!(lock(&tally.totals).is_empty());
    }
}
