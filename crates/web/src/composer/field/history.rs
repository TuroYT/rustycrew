//! Undo and redo of the field, which draws its own content: the browser cannot.

use std::ops::Range;

/// Steps kept at most.
const STEPS: usize = 200;
/// Bytes kept at most, for someone who edits a very long message.
const BYTES: usize = 4 * 1024 * 1024;
/// A pause this long starts a new step.
const PAUSE_MS: i64 = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moment {
    pub text: String,
    pub selection: Range<usize>,
}

/// What a change does, to put a run of the same kind in one step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Type,
    Erase,
    /// A paste, a pick, a line break: a step of its own.
    Other,
}

#[derive(Debug, Default)]
pub struct History {
    past: Vec<Moment>,
    future: Vec<Moment>,
    last: Option<(Change, i64)>,
}

impl History {
    /// Remembers how things were before a change.
    pub fn record(&mut self, before: Moment, change: Change, now: i64) {
        self.future.clear();
        let same_run = change != Change::Other
            && self
                .last
                .is_some_and(|(last, at)| last == change && now - at < PAUSE_MS);
        self.last = Some((change, now));
        if same_run && !self.past.is_empty() {
            return;
        }
        self.past.push(before);
        let mut bytes: usize = self.past.iter().map(|moment| moment.text.len()).sum();
        while self.past.len() > STEPS || (bytes > BYTES && self.past.len() > 1) {
            bytes -= self.past.remove(0).text.len();
        }
    }

    pub fn undo(&mut self, now: Moment) -> Option<Moment> {
        let before = self.past.pop()?;
        self.future.push(now);
        self.last = None;
        Some(before)
    }

    pub fn redo(&mut self, now: Moment) -> Option<Moment> {
        let after = self.future.pop()?;
        self.past.push(now);
        self.last = None;
        Some(after)
    }

    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment(text: &str) -> Moment {
        Moment {
            text: text.into(),
            selection: text.len()..text.len(),
        }
    }

    #[test]
    fn a_run_of_typing_is_one_step_and_a_pause_starts_another() {
        let mut history = History::default();
        history.record(moment(""), Change::Type, 0);
        history.record(moment("a"), Change::Type, 999);
        history.record(moment("ab"), Change::Type, 1999);
        assert_eq!(history.undo(moment("abc")), Some(moment("ab")));
        assert_eq!(history.undo(moment("ab")), Some(moment("")));
        assert_eq!(history.undo(moment("")), None);
        assert_eq!(history.redo(moment("")), Some(moment("ab")));
        assert_eq!(history.redo(moment("ab")), Some(moment("abc")));
        assert_eq!(history.redo(moment("abc")), None);
    }

    #[test]
    fn erasing_and_pasting_are_steps_of_their_own() {
        let mut history = History::default();
        history.record(moment(""), Change::Type, 0);
        history.record(moment("a"), Change::Erase, 1);
        history.record(moment(""), Change::Other, 2);
        history.record(moment("x"), Change::Other, 3);
        assert_eq!(history.past.len(), 4);
    }

    #[test]
    fn a_change_after_an_undo_drops_what_was_undone() {
        let mut history = History::default();
        history.record(moment(""), Change::Other, 0);
        history.undo(moment("a"));
        history.record(moment(""), Change::Type, 1);
        assert_eq!(history.redo(moment("b")), None);
        assert_eq!(history.undo(moment("b")), Some(moment("")));
    }

    #[test]
    fn old_steps_go_by_number_and_by_size() {
        let mut history = History::default();
        for at in 0..=STEPS {
            history.record(moment(&at.to_string()), Change::Other, 0);
        }
        assert_eq!(history.past.len(), STEPS);
        assert_eq!(history.past[0], moment("1"));
        let big = "a".repeat(BYTES);
        history.record(moment(&big), Change::Other, 0);
        assert_eq!(history.past.len(), 1);
        // One step is always kept, however large.
        history.record(moment(&format!("{big}a")), Change::Other, 0);
        assert_eq!(history.past.len(), 1);
    }
}
