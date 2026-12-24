//! Drawing the message in the page, and reading it and the selection back.
//!
//! Each block is one child of the field. A paragraph holds text nodes and chips, a code block
//! holds one text node. Positions of the page are a node and an offset in UTF-16 units; ours
//! are bytes of the text, line breaks and fences included.

use super::layout::{Block, ChipKind, Piece, fenced};
use crate::composer::text::{byte_to_utf16, utf16_to_byte};
use crate::ui::Icon;
use leptos::prelude::{document, window};
use std::ops::Range;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, Node};

/// What a chip stands for in the text.
const TEXT: &str = "data-text";
/// What a block looks like, to know whether it can be kept.
const SHAPE: &str = "data-shape";
pub const LANGUAGE: &str = "data-language";

const LANGUAGES: [&str; 26] = [
    "bash",
    "c",
    "cpp",
    "csharp",
    "css",
    "diff",
    "dockerfile",
    "go",
    "html",
    "java",
    "javascript",
    "json",
    "kotlin",
    "lua",
    "markdown",
    "php",
    "python",
    "ruby",
    "rust",
    "sql",
    "swift",
    "toml",
    "tsx",
    "typescript",
    "xml",
    "yaml",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeafKind {
    Text,
    Chip,
    /// A paragraph or a code block with nothing in it.
    Empty,
}

/// A part of the page the caret can be next to.
#[derive(Debug)]
struct Leaf {
    node: Node,
    kind: LeafKind,
    range: Range<usize>,
    /// Number of the block it is in.
    block: usize,
}

/// The message as the page holds it now.
#[derive(Debug, Default)]
pub struct Reading {
    pub text: String,
    leaves: Vec<Leaf>,
}

fn children(node: &Node) -> impl Iterator<Item = Node> + use<> {
    let list = node.child_nodes();
    (0..list.length()).filter_map(move |at| list.item(at))
}

fn is_break(node: &Node) -> bool {
    node.node_name() == "BR"
}

pub fn read(root: &Element) -> Reading {
    let mut out = Reading::default();
    for (at, child) in children(root).enumerate() {
        if at > 0 {
            out.text.push('\n');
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

    /// The place of the page a byte is shown at.
    pub fn point_of(&self, at: usize) -> Option<(Node, u32)> {
        let holds = |leaf: &&Leaf| leaf.range.start <= at && at <= leaf.range.end;
        let found = self
            .leaves
            .iter()
            .filter(holds)
            .min_by_key(|leaf| match leaf.kind {
                LeafKind::Text => 0,
                LeafKind::Empty => 1,
                LeafKind::Chip => 2,
            })
            // Between two blocks, or on a fence: the next place there is.
            .or_else(|| self.leaves.iter().find(|leaf| leaf.range.start > at))
            .or_else(|| self.leaves.last())?;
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

/// Selects a range, and brings its end into view.
pub fn select(root: &HtmlElement, reading: &Reading, range: &Range<usize>) {
    let ends = (reading.point_of(range.start), reading.point_of(range.end));
    let ((Some((start, from)), Some((end, to))), Some(selection)) =
        (ends, window().get_selection().ok().flatten())
    else {
        return;
    };
    let _ = selection.set_base_and_extent(&start, from, &end, to);
    if range.end == reading.text.len() {
        root.set_scroll_top(root.scroll_height());
        return;
    }
    let caret = selection
        .get_range_at(0)
        .map(|range| range.get_bounding_client_rect());
    if let Ok(caret) = caret
        && caret.height() > 0.0
    {
        let view = root.get_bounding_client_rect();
        let by = if caret.bottom() > view.bottom() {
            caret.bottom() - view.bottom()
        } else if caret.top() < view.top() {
            caret.top() - view.top()
        } else {
            return;
        };
        root.set_scroll_top(root.scroll_top() + by.round() as i32);
    }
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

/// Whether a line is missing under what is drawn: a text that ends with a line break, or a
/// chip the caret must be able to follow.
fn needs_break(text: &str, block: &Block) -> bool {
    match block {
        Block::Paragraph { range, pieces } => {
            text[range.clone()].ends_with('\n') || !matches!(pieces.last(), Some(Piece::Text(_)))
        }
        Block::Code { body, .. } => body.is_empty() || text[body.clone()].ends_with('\n'),
    }
}

/// Everything about a block but the text it lets one type in.
fn shape(text: &str, block: &Block) -> String {
    let mut out = match block {
        Block::Paragraph { pieces, .. } => pieces
            .iter()
            .map(|piece| match piece {
                Piece::Text(_) => "t ".to_owned(),
                Piece::Chip { range, kind, .. } => format!("{kind:?}{} ", &text[range.clone()]),
            })
            .collect(),
        Block::Code { language, body, .. } => format!("code {language} {}", body.is_empty()),
    };
    if needs_break(text, block) {
        out.push('.');
    }
    out
}

/// Whether two drawings differ only by what is written in their text nodes.
pub fn same_shape(before: (&str, &[Block]), after: (&str, &[Block])) -> bool {
    before.1.len() == after.1.len()
        && before
            .1
            .iter()
            .zip(after.1)
            .all(|(a, b)| shape(before.0, a) == shape(after.0, b))
}

/// The parts of a block that are text nodes, in order.
fn texts<'a>(text: &'a str, block: &Block) -> Vec<&'a str> {
    match block {
        Block::Paragraph { pieces, .. } => pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Text(range) => Some(&text[range.clone()]),
                Piece::Chip { .. } => None,
            })
            .collect(),
        Block::Code { body, .. } if body.is_empty() => Vec::new(),
        Block::Code { body, .. } => vec![&text[body.clone()]],
    }
}

/// Makes the page show a text. Blocks that already do are left alone, so that the caret,
/// the marks of the spelling checker and an open list of languages stay.
pub fn draw(root: &Element, text: &str, blocks: &[Block]) {
    let present: Vec<Node> = children(root).collect();
    for (at, block) in blocks.iter().enumerate() {
        let shape = shape(text, block);
        let kept = present
            .get(at)
            .and_then(|node| node.dyn_ref::<Element>())
            .is_some_and(|element| {
                element.get_attribute(SHAPE).as_deref() == Some(shape.as_str())
                    && refresh(element, text, block)
            });
        if kept {
            continue;
        }
        let Ok(new) = build(text, block, &shape) else {
            continue;
        };
        let _ = match present.get(at) {
            Some(old) => root.replace_child(&new, old),
            None => root.append_child(&new),
        };
    }
    for extra in present.iter().skip(blocks.len()) {
        let _ = root.remove_child(extra);
    }
}

/// Writes the text nodes of a block again. False when the page holds something else than
/// what was drawn there, which an input method can do.
fn refresh(element: &Element, text: &str, block: &Block) -> bool {
    let holder: Option<Node> = match block {
        Block::Paragraph { .. } => Some(element.clone().into()),
        Block::Code { .. } => element
            .query_selector("code")
            .ok()
            .flatten()
            .map(Into::into),
    };
    let Some(holder) = holder else {
        return false;
    };
    let parts = match block {
        Block::Paragraph { pieces, .. } => pieces.len(),
        Block::Code { body, .. } => usize::from(!body.is_empty()),
    };
    let nodes: Vec<Node> = children(&holder).collect();
    let wanted = texts(text, block);
    let present: Vec<&Node> = nodes
        .iter()
        .filter(|node| node.node_type() == Node::TEXT_NODE)
        .collect();
    if nodes.len() != parts + usize::from(needs_break(text, block)) || present.len() != wanted.len()
    {
        return false;
    }
    for (node, wanted) in present.into_iter().zip(wanted) {
        if node.node_value().as_deref() != Some(wanted) {
            node.set_node_value(Some(wanted));
        }
    }
    true
}

fn build(text: &str, block: &Block, shape: &str) -> Result<Element, JsValue> {
    let document = document();
    let element = document.create_element("div")?;
    element.set_attribute(SHAPE, shape)?;
    let holder = match block {
        Block::Paragraph { pieces, .. } => {
            element.set_class_name("field-lines");
            element.set_attribute("dir", "auto")?;
            for piece in pieces {
                match piece {
                    Piece::Text(range) => {
                        element.append_child(&document.create_text_node(&text[range.clone()]))?;
                    }
                    Piece::Chip { range, kind, label } => {
                        let chip = chip(&text[range.clone()], *kind, label)?;
                        element.append_child(&chip)?;
                    }
                }
            }
            element.clone()
        }
        Block::Code { language, body, .. } => {
            element.set_class_name("field-code");
            element.set_attribute(LANGUAGE, language)?;
            let languages = languages(language)?;
            element.append_child(&languages)?;
            let code = document.create_element("code")?;
            code.set_attribute("spellcheck", "false")?;
            code.set_attribute("dir", "ltr")?;
            if !body.is_empty() {
                code.append_child(&document.create_text_node(&text[body.clone()]))?;
            }
            element.append_child(&code)?;
            code
        }
    };
    if needs_break(text, block) {
        let line = document.create_element("br")?;
        holder.append_child(&line)?;
    }
    Ok(element)
}

fn chip(text: &str, kind: ChipKind, label: &str) -> Result<Element, JsValue> {
    let document = document();
    let (class, icon) = match kind {
        ChipKind::File => ("prompt-chip", Icon::File),
        ChipKind::Folder => ("prompt-chip", Icon::Folder),
        ChipKind::Skill => ("prompt-chip prompt-skill", Icon::Blocks),
    };
    let element = document.create_element("span")?;
    element.set_class_name(class);
    element.set_attribute("contenteditable", "false")?;
    element.set_attribute(TEXT, text)?;
    element.set_attribute(
        "data-tip",
        text.trim_start_matches(['@', '$', '"'])
            .trim_end_matches('"'),
    )?;
    // Our own drawing, not something typed.
    element.set_inner_html(&format!(
        "<svg class=\"icon\" viewBox=\"0 0 24 24\" aria-hidden=\"true\"><path d=\"{}\"/></svg>",
        icon.path()
    ));
    let name = document.create_element("span")?;
    name.set_text_content(Some(label));
    element.append_child(&name)?;
    Ok(element)
}

fn languages(current: &str) -> Result<Element, JsValue> {
    let document = document();
    let holder = document.create_element("span")?;
    holder.set_class_name("field-language");
    holder.set_attribute("contenteditable", "false")?;
    let list = document.create_element("select")?;
    list.set_attribute("aria-label", "Language of the code")?;
    let unknown = (!current.is_empty() && !LANGUAGES.contains(&current)).then_some(current);
    for language in std::iter::once("").chain(unknown).chain(LANGUAGES) {
        let option = document.create_element("option")?;
        option.set_attribute("value", language)?;
        if language == current {
            option.set_attribute("selected", "")?;
        }
        option.set_text_content(Some(if language.is_empty() {
            "Plain text"
        } else {
            language
        }));
        list.append_child(&option)?;
    }
    holder.append_child(&list)?;
    Ok(holder)
}

#[cfg(test)]
mod tests {
    use super::super::layout::{Known, blocks};
    use super::*;

    fn same(before: &str, after: &str) -> bool {
        let known = Known::default();
        same_shape(
            (before, &blocks(before, &known)),
            (after, &blocks(after, &known)),
        )
    }

    #[test]
    fn typing_in_a_text_keeps_the_shape() {
        assert!(same("a", "ab"));
        assert!(same("a\nb", "a\n\nb"));
        assert!(same("x @a/b y", "x @a/b yz"));
        assert!(same("```\na\n```", "```\nab\n```"));
    }

    #[test]
    fn what_needs_other_nodes_changes_it() {
        // The first letter, the last one, a line begun, a chip, another chip, a block.
        assert!(!same("", "a"));
        assert!(!same("a", "a\n"));
        assert!(!same("a\n", "a\nb"));
        assert!(!same("@a/b", "@a/b "));
        assert!(!same("@a/b c", "@a/d c"));
        assert!(!same("```\n\n```", "```\na\n```"));
        assert!(!same("```\na\n```", "```c\na\n```"));
        assert!(!same("a", "a\n```\nb\n```"));
    }
}
