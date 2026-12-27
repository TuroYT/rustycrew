//! Reading the message and the selection back from the page.
//!
//! Each block is one child of the field, see `draw.rs`. Positions of the page are a node and an offset in UTF-16 units; ours
//! are bytes of the text, line breaks and fences included.

use super::layout::fenced;
use crate::composer::text::{byte_to_utf16, utf16_to_byte};
use leptos::prelude::window;
use std::ops::Range;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, Node};

/// What a chip stands for in the text.
pub const TEXT: &str = "data-text";
pub const LANGUAGE: &str = "data-language";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeafKind {
    Text,
    Chip,
    /// A line or a code block with nothing in it.
    Empty,
}

/// A part of the page the caret can be next to.
#[derive(Debug)]
pub struct Leaf {
    pub node: Node,
    pub kind: LeafKind,
    pub range: Range<usize>,
    /// Number of the block it is in.
    pub block: usize,
}

/// The message as the page holds it now.
#[derive(Debug, Default)]
pub struct Reading {
    pub text: String,
    pub leaves: Vec<Leaf>,
}

pub fn children(node: &Node) -> impl Iterator<Item = Node> + use<> {
    let list = node.child_nodes();
    (0..list.length()).filter_map(move |at| list.item(at))
}

pub fn is_break(node: &Node) -> bool {
    node.node_name() == "BR"
}

/// Whether a child of the field is one of its blocks, and not something a browser left there.
fn is_block(node: &Node) -> bool {
    node.dyn_ref::<Element>().is_some_and(|element| {
        let classes = element.class_list();
        classes.contains("field-line") || classes.contains("field-code")
    })
}

/// Whether the caret of the page is in the field itself, between its lines.
pub fn is_between_lines(root: &Element) -> bool {
    let selection = window().get_selection().ok().flatten();
    selection.is_some_and(|selection| {
        selection.is_collapsed() && selection.anchor_node().as_ref() == Some(root)
    })
}

/// Where the caret or the start of the selection of the page is.
pub fn anchor_node() -> Option<Node> {
    window().get_selection().ok().flatten()?.anchor_node()
}

/// The message as the page holds it. Only a block of the field starts a line: whatever else a
/// browser wrote next to them belongs to the line before, or to the first one.
pub fn read(root: &Element) -> Reading {
    let mut out = Reading::default();
    let mut blocks = 0;
    for (at, child) in children(root).enumerate() {
        if is_block(&child) {
            if blocks > 0 {
                out.text.push('\n');
            }
            blocks += 1;
        } else if is_break(&child) {
            continue;
        }
        let language = child
            .dyn_ref::<Element>()
            .and_then(|element| element.get_attribute(LANGUAGE));
        match language {
            Some(language) => {
                let body = child
                    .dyn_ref::<Element>()
                    .and_then(|element| element.query_selector("code").ok().flatten());
                let whole = fenced(&language, "");
                // The fences are on lines of their own: the body goes before the last break.
                let head = &whole[..whole.len() - 4];
                out.text.push_str(head);
                if let Some(body) = body {
                    out.inline(&body, at);
                }
                out.text.push_str("\n```");
            }
            None => out.inline(&child, at),
        }
    }
    out
}

impl Reading {
    /// Reads the content of one block.
    fn inline(&mut self, parent: &Node, block: usize) {
        let before = self.leaves.len();
        if parent.node_type() == Node::TEXT_NODE {
            self.leaf(parent.clone(), LeafKind::Text, block);
        } else {
            self.walk(parent, block);
        }
        if self.leaves.len() == before {
            let at = self.text.len();
            self.leaves.push(Leaf {
                node: parent.clone(),
                kind: LeafKind::Empty,
                range: at..at,
                block,
            });
        }
    }

    fn walk(&mut self, parent: &Node, block: usize) {
        for child in children(parent) {
            if child.node_type() == Node::TEXT_NODE {
                if child.node_value().is_some_and(|text| !text.is_empty()) {
                    self.leaf(child, LeafKind::Text, block);
                }
            } else if is_break(&child) {
                // The last one only gives the line below its height.
                if child.next_sibling().is_some() {
                    self.text.push('\n');
                }
            } else if child
                .dyn_ref::<Element>()
                .is_some_and(|element| element.has_attribute(TEXT))
            {
                self.leaf(child, LeafKind::Chip, block);
            } else {
                self.walk(&child, block);
            }
        }
    }

    fn leaf(&mut self, node: Node, kind: LeafKind, block: usize) {
        let start = self.text.len();
        let text = match kind {
            LeafKind::Chip => node
                .dyn_ref::<Element>()
                .and_then(|element| element.get_attribute(TEXT)),
            _ => node.node_value(),
        };
        self.text.push_str(&text.unwrap_or_default());
        self.leaves.push(Leaf {
            node,
            kind,
            range: start..self.text.len(),
            block,
        });
    }

    /// The byte a place of the page stands for.
    pub fn byte_of(&self, root: &Element, node: &Node, offset: u32) -> usize {
        for leaf in &self.leaves {
            if leaf.kind == LeafKind::Text && leaf.node == *node {
                let text = &self.text[leaf.range.clone()];
                return leaf.range.start + utf16_to_byte(text, offset as usize);
            }
            if leaf.kind != LeafKind::Text && leaf.node.contains(Some(node)) {
                let at_start = leaf.kind == LeafKind::Empty || offset == 0;
                return if at_start {
                    leaf.range.start
                } else {
                    leaf.range.end
                };
            }
        }
        let next = node.child_nodes().item(offset);
        let is_after = |leaf: &Leaf| {
            next.as_ref().is_some_and(|next| {
                next.contains(Some(&leaf.node))
                    || next.compare_document_position(&leaf.node)
                        & Node::DOCUMENT_POSITION_FOLLOWING
                        != 0
            })
        };
        let root: &Node = root;
        if node == root {
            let first = self.leaves.iter().find(|leaf| is_after(leaf));
            return first.map_or(self.text.len(), |leaf| leaf.range.start);
        }
        let block = children(root).position(|child| child.contains(Some(node)));
        let mut inside = self.leaves.iter().filter(|leaf| Some(leaf.block) == block);
        let mut last = self.text.len();
        inside
            .find(|leaf| {
                last = leaf.range.end;
                is_after(leaf)
            })
            .map_or(last, |leaf| leaf.range.start)
    }

    /// The number of the leaf a byte is shown in.
    pub fn leaf_of(&self, at: usize) -> Option<usize> {
        let holds = |(_, leaf): &(usize, &Leaf)| leaf.range.start <= at && at <= leaf.range.end;
        self.leaves
            .iter()
            .enumerate()
            .filter(holds)
            .min_by_key(|(_, leaf)| match leaf.kind {
                LeafKind::Text => 0,
                LeafKind::Empty => 1,
                LeafKind::Chip => 2,
            })
            .map(|(number, _)| number)
            // Between two blocks, or on a fence: the next place there is.
            .or_else(|| self.leaves.iter().position(|leaf| leaf.range.start > at))
            .or_else(|| self.leaves.len().checked_sub(1))
    }

    /// The place of the page a byte is shown at.
    pub fn point_of(&self, at: usize) -> Option<(Node, u32)> {
        let found = &self.leaves[self.leaf_of(at)?];
        let at = at.clamp(found.range.start, found.range.end);
        match found.kind {
            LeafKind::Text => {
                let text = &self.text[found.range.clone()];
                Some((
                    found.node.clone(),
                    byte_to_utf16(text, at - found.range.start) as u32,
                ))
            }
            LeafKind::Empty => Some((found.node.clone(), 0)),
            LeafKind::Chip => {
                let parent = found.node.parent_node()?;
                let index = children(&parent).position(|child| child == found.node)? as u32;
                Some((parent, index + u32::from(at > found.range.start)))
            }
        }
    }
}

impl Reading {
    /// Takes over a change that the browser made inside one text. False when the page does not
    /// hold what was expected.
    pub fn follow(&mut self, edit: &Expected) -> bool {
        let Some(leaf) = self.leaves.get(edit.leaf) else {
            return false;
        };
        let own = leaf.range.clone();
        let text = format!(
            "{}{}{}",
            &self.text[own.start..edit.range.start],
            edit.with,
            &self.text[edit.range.end..own.end]
        );
        if leaf.node.node_value().as_ref() != Some(&text) {
            return false;
        }
        self.text.replace_range(own, &text);
        let moved = |at: usize| at + edit.with.len() - edit.range.len();
        self.leaves[edit.leaf].range.end = moved(self.leaves[edit.leaf].range.end);
        for leaf in &mut self.leaves[edit.leaf + 1..] {
            leaf.range = moved(leaf.range.start)..moved(leaf.range.end);
        }
        true
    }

    /// The text the browser would write in, and whether it holds a whole range.
    pub fn text_with(&self, node: Option<&Node>, range: &Range<usize>) -> Option<usize> {
        self.leaves.iter().position(|leaf| {
            leaf.kind == LeafKind::Text
                && leaf.range.start <= range.start
                && range.end <= leaf.range.end
                && node.is_none_or(|node| leaf.node == *node)
        })
    }
}

/// A change inside one text that is left to the browser.
#[derive(Clone, Debug)]
pub struct Expected {
    pub leaf: usize,
    pub range: Range<usize>,
    pub with: String,
}

/// The selection, when it is in the field.
pub fn selection(root: &Element, reading: &Reading) -> Option<Range<usize>> {
    let selection = window().get_selection().ok().flatten()?;
    let (anchor, focus) = (selection.anchor_node()?, selection.focus_node()?);
    if !root.contains(Some(&anchor)) || !root.contains(Some(&focus)) {
        return None;
    }
    let from = reading.byte_of(root, &anchor, selection.anchor_offset());
    let to = reading.byte_of(root, &focus, selection.focus_offset());
    Some(from.min(to)..from.max(to))
}

/// Selects a range. Nothing happens when it is selected already: a keyboard on the screen
/// starts over each time.
pub fn select(reading: &Reading, range: &Range<usize>) {
    let ends = (reading.point_of(range.start), reading.point_of(range.end));
    let ((Some((start, from)), Some((end, to))), Some(selection)) =
        (ends, window().get_selection().ok().flatten())
    else {
        return;
    };
    let is_there = selection.anchor_node().as_ref() == Some(&start)
        && selection.focus_node().as_ref() == Some(&end)
        && (selection.anchor_offset(), selection.focus_offset()) == (from, to);
    if !is_there {
        let _ = selection.set_base_and_extent(&start, from, &end, to);
    }
}

/// Scrolls the field so that the end of a range shows.
pub fn reveal(view: &HtmlElement, reading: &Reading, at: usize) {
    if at == reading.text.len() {
        view.set_scroll_top(view.scroll_height());
        return;
    }
    let Some(caret) = super::spot::rough(reading, at) else {
        return;
    };
    let edge = view.get_bounding_client_rect();
    let by = if caret.bottom() > edge.bottom() {
        caret.bottom() - edge.bottom()
    } else if caret.top < edge.top() {
        caret.top - edge.top()
    } else {
        return;
    };
    view.set_scroll_top(view.scroll_top() + by.round() as i32);
}

/// Where an input event starts to change the page.
pub fn target_node(event: &web_sys::InputEvent) -> Option<Node> {
    let range = event.get_target_ranges().get(0);
    let node = js_sys::Reflect::get(&range, &"startContainer".into()).ok()?;
    node.dyn_into().ok()
}

/// The place an input event is about to change, as bytes.
pub fn target(
    root: &Element,
    reading: &Reading,
    event: &web_sys::InputEvent,
) -> Option<Range<usize>> {
    let range = event.get_target_ranges().get(0);
    let get = |name: &str| js_sys::Reflect::get(&range, &JsValue::from_str(name)).ok();
    let end = |node: &str, offset: &str| {
        let node = get(node)?.dyn_into::<Node>().ok()?;
        let offset = get(offset)?.as_f64()? as u32;
        Some(reading.byte_of(root, &node, offset))
    };
    let from = end("startContainer", "startOffset")?;
    let to = end("endContainer", "endOffset")?;
    Some(from..to.max(from))
}
