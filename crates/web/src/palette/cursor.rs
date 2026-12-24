//! The highlighted row of a list that a search field above it drives.

use crate::ui::{scroll_to, unique};
use leptos::prelude::*;

/// Rows PageUp and PageDown go over.
const PAGE: usize = 8;

/// The row a key goes to, among `count`. Arrows go round.
fn step(key: &str, at: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let at = at.min(last);
    Some(match key {
        "ArrowDown" if at == last => 0,
        "ArrowDown" => at + 1,
        "ArrowUp" if at == 0 => last,
        "ArrowUp" => at - 1,
        "PageDown" => (at + PAGE).min(last),
        "PageUp" => at.saturating_sub(PAGE),
        _ => return None,
    })
}

/// `Copy`: hand it to the field and to the rows.
#[derive(Clone, Copy)]
pub struct Cursor {
    at: RwSignal<usize>,
    /// Nothing is highlighted until a key or the pointer picks a row.
    resting: RwSignal<bool>,
    count: Signal<usize>,
    list: u64,
}

impl Cursor {
    pub fn new(count: impl Into<Signal<usize>>) -> Self {
        let cursor = Self {
            at: RwSignal::new(0),
            resting: RwSignal::new(false),
            count: count.into(),
            list: unique(),
        };
        Effect::new(move || {
            if let Some(id) = cursor.active()
                && let Some(row) = document().get_element_by_id(&id)
            {
                scroll_to(&row);
            }
        });
        cursor
    }

    /// Never past the last row.
    pub fn get(self) -> usize {
        self.at.get().min(self.count.get().saturating_sub(1))
    }

    pub fn get_untracked(self) -> usize {
        untrack(|| self.get())
    }

    /// The highlighted row, if there is one.
    pub fn picked(self) -> Option<usize> {
        (self.count.get() != 0 && !self.resting.get()).then(|| self.get())
    }

    pub fn is_at(self, at: usize) -> bool {
        self.picked() == Some(at)
    }

    /// Back to the top of the list, whose first row is highlighted or not.
    pub fn reset(self, highlighted: bool) {
        self.at.set(0);
        self.resting.set(!highlighted);
        if let Some(list) = document().get_element_by_id(&self.list_id()) {
            list.set_scroll_top(0);
        }
    }

    pub fn go(self, at: usize) {
        self.resting.set(false);
        if self.at.get_untracked() != at {
            self.at.set(at);
        }
    }

    /// Moves for a key of the field. Returns whether it was one of its keys.
    pub fn on_key(self, event: &web_sys::KeyboardEvent) -> bool {
        let modified = event.ctrl_key() || event.meta_key() || event.alt_key() || event.shift_key();
        let (at, count) = (self.get_untracked(), self.count.get_untracked());
        // From rest, the first row is one step away, and the last one a step back.
        let to = match event.key().as_str() {
            "ArrowDown" if self.resting.get_untracked() => (count != 0).then_some(0),
            key => step(key, at, count),
        };
        let Some(to) = to.filter(|_| !modified && !event.is_composing()) else {
            return false;
        };
        event.prevent_default();
        self.resting.set(false);
        self.at.set(to);
        true
    }

    /// Id of the list, for `aria-controls`.
    pub fn list_id(self) -> String {
        format!("list-{}", self.list)
    }

    pub fn row_id(self, at: usize) -> String {
        format!("list-{}-{at}", self.list)
    }

    /// Id of the highlighted row, for `aria-activedescendant`.
    pub fn active(self) -> Option<String> {
        self.picked().map(|at| self.row_id(at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_go_round_and_pages_stop() {
        assert_eq!(step("ArrowDown", 0, 3), Some(1));
        assert_eq!(step("ArrowDown", 2, 3), Some(0));
        assert_eq!(step("ArrowUp", 0, 3), Some(2));
        assert_eq!(step("ArrowUp", 0, 1), Some(0));
        assert_eq!(step("PageDown", 0, 3), Some(2));
        assert_eq!(step("PageDown", 0, 9), Some(8));
        assert_eq!(step("PageDown", 0, 10), Some(8));
        assert_eq!(step("PageUp", 2, 3), Some(0));
        assert_eq!(step("a", 0, 3), None);
    }

    #[test]
    fn a_list_that_shrank_or_emptied_has_no_row_past_its_end() {
        assert_eq!(step("ArrowUp", 9, 3), Some(1));
        assert_eq!(step("ArrowDown", 9, 3), Some(0));
        assert_eq!(step("ArrowDown", 0, 0), None);
    }
}
