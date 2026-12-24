//! Rows that slide to their new place, and the focus that follows them.

use super::drag::elements;
use crate::layout::titlebar::focus_is_lost;
use crate::ui::{reduced_motion, refocus};
use js_sys::{Array, Function, Object, Reflect};
use leptos::prelude::*;
use rustycrew_proto::ThreadId;
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::HtmlElement;

const DURATION: f64 = 150.0;
/// Rows that go further, or lists longer than this, fade instead.
const FAR: i32 = 40;
const MANY: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Still,
    /// From this many pixels lower.
    Slide(i32),
    Fade,
}

fn motion(before: Option<i32>, now: i32, rows: usize) -> Motion {
    match before {
        Some(before) if before == now => Motion::Still,
        Some(before) if (before - now).abs() > FAR || rows > MANY => Motion::Fade,
        Some(before) => Motion::Slide(before - now),
        // A row that was not there has nowhere to come from.
        None => Motion::Still,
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

/// `element.animate(…)`, without adding a part of `web-sys` for this alone.
fn animate(element: &HtmlElement, property: &str, from: &str, to: &str) -> Result<(), JsValue> {
    let frames = Object::new();
    let values = Array::of2(&from.into(), &to.into());
    Reflect::set(&frames, &property.into(), &values)?;
    let timing = Object::new();
    Reflect::set(&timing, &"duration".into(), &DURATION.into())?;
    Reflect::set(&timing, &"easing".into(), &"ease-out".into())?;
    let animate: Function = Reflect::get(element, &"animate".into())?.dyn_into()?;
    animate.call2(element, &frames, &timing)?;
    Ok(())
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
        let still = reduced_motion();
        for (id, top, row) in &rows {
            // Purely for the eye: a browser without it shows the list as it is.
            let _ = match motion(before.get(id).copied(), *top, rows.len()) {
                _ if still => Ok(()),
                Motion::Still => Ok(()),
                Motion::Slide(by) => animate(row, "translate", &format!("0 {by}px"), "0 0"),
                Motion::Fade => animate(row, "opacity", "0", "1"),
            };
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
    fn short_ways_slide_and_long_ones_fade() {
        assert_eq!(motion(None, 10, 5), Motion::Still);
        assert_eq!(motion(Some(10), 10, 500), Motion::Still);
        assert_eq!(motion(Some(50), 10, 40), Motion::Slide(40));
        assert_eq!(motion(Some(51), 10, 5), Motion::Fade);
        assert_eq!(motion(Some(0), 40, 5), Motion::Slide(-40));
        assert_eq!(motion(Some(11), 10, 41), Motion::Fade);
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
