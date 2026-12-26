//! Rows that slide to their new place, and the focus that follows them.

use super::drag::elements;
use crate::layout::titlebar::focus_is_lost;
use crate::ui::motion::{Spring, animate, bring, moves};
use crate::ui::refocus;
use leptos::prelude::*;
use rustycrew_proto::ThreadId;
use std::collections::HashMap;
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

/// How long a row takes to appear.
const APPEAR: f64 = 200.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Still,
    /// From this many pixels lower.
    Slide(i32),
    Fade,
}

/// `seen` is the part of the list on screen, from top to bottom.
fn motion(before: Option<i32>, now: i32, seen: (i32, i32)) -> Motion {
    let is_seen = |at: i32| (seen.0..seen.1).contains(&at);
    match before {
        Some(before) if before == now => Motion::Still,
        Some(before) if is_seen(before) || is_seen(now) => Motion::Slide(before - now),
        None if is_seen(now) => Motion::Fade,
        _ => Motion::Still,
    }
}

/// The rows from top to bottom, with where they are in the list.
fn rows() -> Vec<(ThreadId, i32, HtmlElement)> {
    elements("[data-row-id]")
        .into_iter()
        .filter_map(|row| {
            let id = ThreadId::from(row.get_attribute("data-row-id")?);
            Some((id, row.offset_top(), row))
        })
        .collect()
}

/// The part of the list on screen, in the measures of its rows, with a row more at the top.
fn seen(row: &HtmlElement) -> Option<(i32, i32)> {
    let view = row.closest(".scroll-fade").ok()??;
    let top = view.scroll_top();
    Some((top - row.offset_height(), top + view.client_height()))
}

/// Who had the focus, when the list takes it away by moving or removing its row.
fn heir(order: &[ThreadId], lost: &ThreadId, now: &HashMap<ThreadId, i32>) -> Option<ThreadId> {
    let at = order.iter().position(|id| id == lost)?;
    let after = order[at..].iter();
    let mut near = after.chain(order[..at].iter().rev());
    near.find(|id| now.contains_key(id)).cloned()
}

/// `Copy`.
#[derive(Clone, Copy)]
pub struct Rows {
    /// Where the rows were when the list last came to rest.
    places: StoredValue<HashMap<ThreadId, i32>>,
    order: StoredValue<Vec<ThreadId>>,
    focused: StoredValue<Option<ThreadId>>,
}

impl Rows {
    pub fn new() -> Self {
        Self {
            places: StoredValue::new(HashMap::new()),
            order: StoredValue::new(Vec::new()),
            focused: StoredValue::new(None),
        }
    }

    /// Remembers where everything is, without moving anything.
    pub fn settle(self) {
        let rows = rows();
        self.order
            .try_set_value(rows.iter().map(|(id, ..)| id.clone()).collect());
        self.places
            .try_set_value(rows.into_iter().map(|(id, top, _)| (id, top)).collect());
    }

    /// After a change of the list: moves the rows from their old places.
    pub fn play(self) {
        let Some(before) = self.places.try_get_value() else {
            return;
        };
        let rows = rows();
        // A list that just came has nothing to tell.
        let seen = rows
            .first()
            .filter(|_| moves() && !before.is_empty())
            .and_then(|(_, _, row)| seen(row));
        if let Some(seen) = seen {
            for (id, top, row) in &rows {
                match motion(before.get(id).copied(), *top, seen) {
                    Motion::Still => {}
                    Motion::Slide(by) => {
                        bring(row, (0.0, by.into()), (0.0, 0.0), Spring::MOVE, || ());
                    }
                    Motion::Fade => {
                        let steps = ["0".to_owned(), "1".to_owned()];
                        // Purely for the eye: a browser without it shows the row at once.
                        let _ = animate(row, "opacity", &steps, APPEAR);
                    }
                }
            }
        }
        let places: HashMap<ThreadId, i32> =
            rows.iter().map(|(id, top, _)| (id.clone(), *top)).collect();
        if let Some(lost) = self
            .focused
            .try_get_value()
            .flatten()
            .filter(|_| focus_is_lost())
        {
            let heir = self.order.with_value(|order| heir(order, &lost, &places));
            let row = heir.and_then(|heir| rows.iter().find(|(id, ..)| *id == heir));
            let link = row.and_then(|(_, _, row)| row.query_selector("[data-row]").ok().flatten());
            refocus(link.and_then(|link| link.dyn_into().ok()).as_ref());
        }
        self.settle();
    }

    pub fn focus_in(self, event: &web_sys::FocusEvent) {
        let row = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .and_then(|target| target.closest("[data-row-id]").ok().flatten())
            .and_then(|row| row.get_attribute("data-row-id"));
        self.focused.set_value(row.map(ThreadId::from));
    }

    /// Leaving on purpose forgets the row. One that was removed is still wanted.
    pub fn focus_out(self, event: &web_sys::FocusEvent) {
        let element = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        let forget = move || {
            if element.is_some_and(|element| element.is_connected()) && focus_is_lost() {
                self.focused.try_set_value(None);
            }
        };
        set_timeout(forget, std::time::Duration::ZERO);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_seen_moves() {
        let seen = (100, 700);
        assert_eq!(motion(None, 200, seen), Motion::Fade);
        assert_eq!(motion(None, 700, seen), Motion::Still);
        assert_eq!(motion(Some(200), 200, seen), Motion::Still);
        assert_eq!(motion(Some(500), 100, seen), Motion::Slide(400));
        // It comes from under the edge, or goes there.
        assert_eq!(motion(Some(3000), 100, seen), Motion::Slide(2900));
        assert_eq!(motion(Some(699), 5000, seen), Motion::Slide(-4301));
        assert_eq!(motion(Some(99), 700, seen), Motion::Still);
    }

    #[test]
    fn the_focus_goes_to_the_row_itself_then_to_the_next_then_back_up() {
        let order: Vec<ThreadId> = ["a", "b", "c"].map(ThreadId::from).into();
        let left = |ids: &[&str]| ids.iter().map(|id| (ThreadId::from(*id), 0)).collect();
        let find = |now: &[&str]| heir(&order, &"b".into(), &left(now));
        assert_eq!(find(&["a", "b", "c"]), Some("b".into()));
        assert_eq!(find(&["a", "c"]), Some("c".into()));
        assert_eq!(find(&["a"]), Some("a".into()));
        assert_eq!(find(&[]), None);
        assert_eq!(heir(&order, &"x".into(), &left(&["a"])), None);
    }
}
