//! Where a byte of the message is on the screen.

use super::dom::{LeafKind, Reading, is_break};
use leptos::prelude::document;
use std::ops::Range;
use wasm_bindgen::JsCast;
use web_sys::{DomRect, Element, Node};

/// A caret, in the coordinates of the window.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub left: f64,
    pub top: f64,
    pub height: f64,
}

impl Spot {
    pub fn bottom(&self) -> f64 {
        self.top + self.height
    }
}

/// The place of the caret, or `None` when the page does not say it for certain: a caret drawn
/// in the wrong place is worse than the one of the browser.
pub fn of(reading: &Reading, at: usize) -> Option<Spot> {
    let found = rough(reading, at)?;
    let (node, offset) = reading.point_of(at)?;
    if node.node_type() != Node::TEXT_NODE {
        return Some(found);
    }
    let length = node.node_value()?.encode_utf16().count() as u32;
    if offset < length {
        // Where a line wraps, the same place is at the end of one line and the start of the
        // next, and only the browser knows which it shows.
        let next = rect(&node, offset, offset + 1)?;
        if next.height() > 0.0 && next.top() > found.top + found.height / 2.0 {
            return None;
        }
    }
    Some(found)
}

/// The place of the caret, well enough to scroll to it.
pub fn rough(reading: &Reading, at: usize) -> Option<Spot> {
    let leaf = &reading.leaves[reading.leaf_of(at)?];
    let (node, offset) = reading.point_of(at)?;
    let after_break = node.node_type() == Node::TEXT_NODE
        && leaf.kind == LeafKind::Text
        && reading.text[leaf.range.start..at.clamp(leaf.range.start, leaf.range.end)]
            .ends_with('\n');
    if !after_break {
        let here = rect(&node, offset, offset)?;
        if here.height() > 0.0 {
            return Some(spot(&here, here.left()));
        }
    }
    beside(&node, offset, after_break)
}

/// Around the lines and chips there is no text to measure: what stands next to the place
/// says where it is.
fn beside(node: &Node, offset: u32, after_break: bool) -> Option<Spot> {
    if after_break {
        // The line under the last line break is held open by a `br`.
        let length = node.node_value()?.encode_utf16().count() as u32;
        return if offset < length {
            let next = rect(node, offset, offset + 1)?;
            Some(spot(&next, next.left()))
        } else {
            let line = node.next_sibling().filter(is_break)?;
            let line = line.dyn_into::<Element>().ok()?.get_bounding_client_rect();
            Some(spot(&line, line.left()))
        };
    }
    let child = |at: u32| {
        let child = node.child_nodes().item(at)?;
        child.dyn_into::<Element>().ok()
    };
    if let Some(next) = child(offset) {
        let next = next.get_bounding_client_rect();
        if next.height() > 0.0 {
            return Some(spot(&next, next.left()));
        }
    }
    let before = child(offset.checked_sub(1)?)?.get_bounding_client_rect();
    (before.height() > 0.0).then(|| spot(&before, before.right()))
}

fn spot(rect: &DomRect, left: f64) -> Spot {
    Spot {
        left,
        top: rect.top(),
        height: rect.height(),
    }
}

fn rect(node: &Node, from: u32, to: u32) -> Option<DomRect> {
    let range = document().create_range().ok()?;
    range.set_start(node, from).ok()?;
    range.set_end(node, to).ok()?;
    Some(range.get_bounding_client_rect())
}

/// The box around characters that are written in one text, on one line.
pub fn around(reading: &Reading, range: &Range<usize>) -> Option<DomRect> {
    let (start, from) = reading.point_of(range.start)?;
    let (end, to) = reading.point_of(range.end)?;
    if start != end || start.node_type() != Node::TEXT_NODE || from >= to {
        return None;
    }
    // Code stands on a background of its own, which a veil of the card would not match.
    let holder = start.parent_element()?;
    if holder.closest("code, .md-code").ok().flatten().is_some() {
        return None;
    }
    let found = rect(&start, from, to)?;
    let line = rough(reading, range.end)?;
    (found.width() > 0.0 && found.height() < line.height * 1.5).then_some(found)
}
