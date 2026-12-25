//! Keeps what several places on screen share, and for a while what none shows any more.

use rustycrew_proto::AttachmentId;
use std::collections::{HashMap, VecDeque};

struct Item<V> {
    value: V,
    users: usize,
    /// `None` until it is loaded.
    bytes: Option<u64>,
}

/// Unused items stay until they weigh more than `limit` together: the oldest go first.
pub struct Shelf<V> {
    items: HashMap<AttachmentId, Item<V>>,
    idle: VecDeque<AttachmentId>,
    limit: u64,
}

impl<V> Shelf<V> {
    pub fn new(limit: u64) -> Self {
        Self {
            items: HashMap::new(),
            idle: VecDeque::new(),
            limit,
        }
    }

    /// Counts one more user of a known item.
    pub fn take(&mut self, id: &AttachmentId) -> Option<&V> {
        let item = self.items.get_mut(id)?;
        item.users += 1;
        self.idle.retain(|idle| idle != id);
        Some(&item.value)
    }

    /// Adds an item that is not loaded yet, for one user.
    pub fn add(&mut self, id: AttachmentId, value: V) {
        let item = Item {
            value,
            users: 1,
            bytes: None,
        };
        self.items.insert(id, item);
    }

    /// Says that an item is loaded and worth keeping.
    pub fn loaded(&mut self, id: &AttachmentId, bytes: u64, edit: impl FnOnce(&mut V)) {
        if let Some(item) = self.items.get_mut(id) {
            item.bytes = Some(bytes);
            edit(&mut item.value);
        }
    }

    /// Counts one user less. The last one of an item that is not loaded drops it.
    pub fn release(&mut self, id: &AttachmentId) {
        let Some(item) = self.items.get_mut(id) else {
            return;
        };
        item.users = item.users.saturating_sub(1);
        if item.users > 0 {
            return;
        }
        if item.bytes.is_none() {
            self.items.remove(id);
            return;
        }
        self.idle.push_back(id.clone());
        while self.idle_bytes() > self.limit
            && let Some(oldest) = self.idle.pop_front()
        {
            self.items.remove(&oldest);
        }
    }

    fn idle_bytes(&self) -> u64 {
        let bytes = |id| self.items.get(id).and_then(|item| item.bytes);
        self.idle.iter().filter_map(bytes).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shelf(sizes: &[(&str, u64)]) -> Shelf<()> {
        let mut shelf = Shelf::new(10);
        for (id, bytes) in sizes {
            shelf.add((*id).into(), ());
            shelf.loaded(&(*id).into(), *bytes, |()| {});
        }
        shelf
    }

    fn known(shelf: &Shelf<()>) -> Vec<&str> {
        let mut ids: Vec<_> = shelf.items.keys().map(AttachmentId::as_str).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn unused_items_stay_up_to_the_limit_and_no_further() {
        let mut shelf = shelf(&[("a", 4), ("b", 6), ("c", 1)]);
        shelf.release(&"a".into());
        shelf.release(&"b".into());
        assert_eq!(known(&shelf), ["a", "b", "c"]);
        shelf.release(&"c".into());
        assert_eq!(known(&shelf), ["b", "c"]);
    }

    #[test]
    fn one_item_over_the_limit_is_not_kept() {
        let mut shelf = shelf(&[("a", 11)]);
        shelf.release(&"a".into());
        assert!(known(&shelf).is_empty());
        shelf.release(&"a".into());
        assert_eq!(shelf.take(&"a".into()), None);
    }

    #[test]
    fn items_in_use_never_go() {
        let mut shelf = shelf(&[("a", 50), ("b", 1)]);
        assert!(shelf.take(&"a".into()).is_some());
        shelf.release(&"a".into());
        shelf.release(&"b".into());
        assert_eq!(known(&shelf), ["a", "b"]);
        // Taken again, it no longer waits to be dropped.
        assert!(shelf.take(&"b".into()).is_some());
        assert_eq!(shelf.idle_bytes(), 0);
    }

    #[test]
    fn an_item_that_never_loaded_goes_with_its_last_user() {
        let mut shelf = shelf(&[]);
        shelf.add("a".into(), ());
        shelf.take(&"a".into());
        shelf.release(&"a".into());
        assert_eq!(known(&shelf), ["a"]);
        shelf.release(&"a".into());
        assert!(known(&shelf).is_empty());
    }
}
