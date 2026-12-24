//! Going from one part of the window to the next with F6.

use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

/// The area to go to from the one at `at`, among `count`.
fn target(at: Option<usize>, count: usize, step: Step) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (at, step) {
        (None, Step::Next) => 0,
        (None, Step::Previous) => last,
        (Some(at), Step::Next) if at >= last => 0,
        (Some(at), Step::Next) => at + 1,
        (Some(0), Step::Previous) => last,
        (Some(at), Step::Previous) => at - 1,
    })
}

fn all(within: &Element, selector: &str) -> Vec<HtmlElement> {
    let Ok(found) = within.query_selector_all(selector) else {
        return Vec::new();
    };
    (0..found.length())
        .filter_map(|at| found.item(at)?.dyn_into().ok())
        .collect()
}

fn can_go(area: &HtmlElement) -> bool {
    // An element without boxes has no `offsetParent`, nor does a fixed one, which no area is.
    area.offset_parent().is_some() && !matches!(area.closest("[inert]"), Ok(Some(_)))
}

/// Gives the focus to the next `data-area`: to what carries `data-area-focus` in it, such as
/// the message field, or else to the area itself.
pub fn cycle(step: Step) {
    let Some(page) = document().body() else {
        return;
    };
    let mut areas = all(&page, "[data-area]");
    areas.retain(can_go);
    let focused = document().active_element();
    // The innermost one: the drawer is inside the conversation.
    let at = areas
        .iter()
        .rposition(|area| area.contains(focused.as_deref()));
    let Some(area) = target(at, areas.len(), step).map(|to| &areas[to]) else {
        return;
    };
    let own = |field: &HtmlElement| {
        let nearest = field.closest("[data-area]").ok().flatten();
        nearest.as_ref() == Some(area) && field.offset_parent().is_some()
    };
    let field = all(area, "[data-area-focus]").into_iter().find(own);
    let _ = field.as_ref().unwrap_or(area).focus();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_go_round_both_ways() {
        assert_eq!(target(None, 0, Step::Next), None);
        assert_eq!(target(Some(0), 1, Step::Next), Some(0));
        assert_eq!(target(Some(0), 1, Step::Previous), Some(0));
        assert_eq!(target(None, 3, Step::Next), Some(0));
        assert_eq!(target(None, 3, Step::Previous), Some(2));
        assert_eq!(target(Some(1), 3, Step::Next), Some(2));
        assert_eq!(target(Some(2), 3, Step::Next), Some(0));
        assert_eq!(target(Some(0), 3, Step::Previous), Some(2));
    }
}
