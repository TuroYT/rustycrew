//! Drawing the message in the page.
//!
//! Each block is one child of the field. A line holds a text node for each part that looks
//! plain, a `span` around one where it does not, and chips. A code block holds one text node.

use super::dom::{LANGUAGE, TEXT, children, is_break};
use super::layout::{Block, ChipKind, Piece};
use crate::composer::markup::{LineKind, Look};
use crate::ui::Icon;
use leptos::prelude::document;
use rustycrew_i18n::t;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, Node};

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

/// What the page was last given to show.
#[derive(Default)]
pub struct Drawing {
    text: String,
    blocks: Rc<Vec<Block>>,
    /// Somebody else may have changed the page since then.
    pub is_doubtful: bool,
}

impl Drawing {
    /// The browser wrote this itself, in the texts there are.
    pub fn follow(&mut self, text: &str, blocks: Rc<Vec<Block>>) {
        text.clone_into(&mut self.text);
        self.blocks = blocks;
    }

    /// Makes the page show a text. Blocks that already do are left alone, so that the caret,
    /// the marks of the spelling checker and an open list of languages stay. True when the
    /// page changed.
    pub fn draw(&mut self, root: &Element, text: &str, blocks: Rc<Vec<Block>>) -> bool {
        let known = if self.is_doubtful { 0 } else { usize::MAX };
        let (old, new) = (&self.blocks, &blocks);
        let same = |a: &Block, b: &Block| {
            self.text[a.range().clone()] == text[b.range().clone()]
                && same_look((&self.text, a), (text, b))
        };
        let head = old.iter().zip(&**new).take(known);
        let head = head.take_while(|(a, b)| same(a, b)).count();
        let most = known.min(old.len() - head).min(new.len() - head);
        let tail = old.iter().rev().zip(new.iter().rev()).take(most);
        let tail = tail.take_while(|(a, b)| same(a, b)).count();
        let mut changed = false;
        if self.is_doubtful || head + tail < old.len().max(new.len()) {
            let present: Vec<Node> = children(root).collect();
            let until = present.len().saturating_sub(tail).max(head);
            let end = present.get(until);
            for (at, block) in new[head..new.len() - tail].iter().enumerate() {
                let old = present[..until].get(head + at);
                changed |= put(root, old, end, text, block);
            }
            for extra in present[..until].iter().skip(new.len() - tail) {
                let _ = root.remove_child(extra);
                changed = true;
            }
        }
        self.is_doubtful = false;
        self.follow(text, blocks);
        changed
    }
}

/// Has a block shown in the place of a child of the field, or before `end`. True when the page
/// changed.
fn put(root: &Element, old: Option<&Node>, end: Option<&Node>, text: &str, block: &Block) -> bool {
    let kept = old
        .and_then(|node| node.dyn_ref::<Element>())
        .and_then(|element| refresh(element, text, block));
    if let Some(changed) = kept {
        return changed;
    }
    let Ok(new) = build(text, block) else {
        return false;
    };
    let _ = match old {
        Some(old) => root.replace_child(&new, old),
        None => root.insert_before(&new, end),
    };
    true
}

/// Whether a line is missing under what is drawn: a text that ends with a line break, or a
/// chip the caret must be able to follow.
fn needs_break(text: &str, block: &Block) -> bool {
    match block {
        Block::Line { pieces, .. } => !matches!(pieces.last(), Some(Piece::Text { .. })),
        Block::Code { body, .. } => body.is_empty() || text[body.clone()].ends_with('\n'),
    }
}

/// Whether two blocks differ only by what is written in their text nodes.
fn same_look((text, a): (&str, &Block), (other, b): (&str, &Block)) -> bool {
    let same_pieces = |a: &[Piece], b: &[Piece]| {
        a.len() == b.len()
            && a.iter().zip(b).all(|(a, b)| match (a, b) {
                (Piece::Text { look, .. }, Piece::Text { look: next, .. }) => look == next,
                (
                    Piece::Chip { range, kind, .. },
                    Piece::Chip {
                        range: to,
                        kind: next,
                        ..
                    },
                ) => kind == next && text[range.clone()] == other[to.clone()],
                _ => false,
            })
    };
    needs_break(text, a) == needs_break(other, b)
        && match (a, b) {
            (
                Block::Line { kind, pieces, .. },
                Block::Line {
                    kind: next,
                    pieces: parts,
                    ..
                },
            ) => kind == next && same_pieces(pieces, parts),
            (
                Block::Code { language, body, .. },
                Block::Code {
                    language: next,
                    body: inside,
                    ..
                },
            ) => language == next && body.is_empty() == inside.is_empty(),
            _ => false,
        }
}

/// Whether two drawings differ only by what is written in their text nodes.
pub fn same_shape(before: (&str, &[Block]), after: (&str, &[Block])) -> bool {
    before.1.len() == after.1.len()
        && before
            .1
            .iter()
            .zip(after.1)
            .all(|(a, b)| same_look((before.0, a), (after.0, b)))
}

/// The classes of the element of a line.
fn line_classes(kind: LineKind) -> String {
    format!("field-line {}", kind.class()).trim_end().to_owned()
}

/// The classes a text needs around it, or nothing for a text node alone. In an item the mark
/// has the letters of code, so its words have a class to get their own back.
fn text_classes(kind: LineKind, look: Look) -> String {
    match (look.classes(), kind) {
        (classes, LineKind::Item(_)) if classes.is_empty() => "md-words".to_owned(),
        (classes, _) => classes,
    }
}

/// Writes the text nodes of a block again where they differ, and says whether one did. `None`
/// when the page holds something else than what would be drawn there.
fn refresh(element: &Element, text: &str, block: &Block) -> Option<bool> {
    let mut nodes;
    let mut wanted: Vec<(Node, &str)> = Vec::new();
    match block {
        Block::Line { kind, pieces, .. } => {
            if element.class_name() != line_classes(*kind) || !hangs(element, *kind) {
                return None;
            }
            nodes = children(element);
            for piece in pieces {
                let node = nodes.next()?;
                match piece {
                    Piece::Text { range, look } => {
                        let own = text_in(&node, &text_classes(*kind, *look))?;
                        wanted.push((own, &text[range.clone()]));
                    }
                    Piece::Chip { range, .. } => {
                        let chip = node.dyn_ref::<Element>()?.get_attribute(TEXT)?;
                        (chip == text[range.clone()]).then_some(())?;
                    }
                }
            }
        }
        Block::Code { language, body, .. } => {
            (element.get_attribute(LANGUAGE).as_ref() == Some(language)).then_some(())?;
            nodes = children(&*element.query_selector("code").ok()??);
            if !body.is_empty() {
                wanted.push((text_in(&nodes.next()?, "")?, &text[body.clone()]));
            }
        }
    }
    if needs_break(text, block) {
        is_break(&nodes.next()?).then_some(())?;
    }
    nodes.next().is_none().then_some(())?;
    let mut changed = false;
    for (node, wanted) in wanted {
        if node.node_value().as_deref() != Some(wanted) {
            node.set_node_value(Some(wanted));
            changed = true;
        }
    }
    Some(changed)
}

/// The text node a part is written in, when it is the one that would be drawn.
fn text_in(node: &Node, classes: &str) -> Option<Node> {
    if classes.is_empty() {
        return (node.node_type() == Node::TEXT_NODE).then(|| node.clone());
    }
    let element = node.dyn_ref::<Element>()?;
    let is_ours = element.class_name() == classes && element.child_nodes().length() == 1;
    element
        .first_child()
        .filter(|child| is_ours && child.node_type() == Node::TEXT_NODE)
}

/// How far the lines an item wraps into stand from the edge, for `styles/markup.css`.
const HANG: &str = "--hang";

fn hangs(element: &Element, kind: LineKind) -> bool {
    let LineKind::Item(wide) = kind else {
        return true;
    };
    let style = element.unchecked_ref::<HtmlElement>().style();
    style.get_property_value(HANG).ok() == Some(wide.to_string())
}

fn build(text: &str, block: &Block) -> Result<Element, JsValue> {
    let document = document();
    let element = document.create_element("div")?;
    let holder = match block {
        Block::Line { kind, pieces, .. } => {
            element.set_class_name(&line_classes(*kind));
            element.set_attribute("dir", "auto")?;
            if let LineKind::Item(wide) = kind {
                let style = element.unchecked_ref::<HtmlElement>().style();
                style.set_property(HANG, &wide.to_string())?;
            }
            for piece in pieces {
                match piece {
                    Piece::Text { range, look } => {
                        let classes = text_classes(*kind, *look);
                        element.append_child(&dressed(&text[range.clone()], &classes, *look)?)?;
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

/// A text node, in a `span` when it has classes.
fn dressed(text: &str, classes: &str, look: Look) -> Result<Node, JsValue> {
    let document = document();
    let text = document.create_text_node(text);
    if classes.is_empty() {
        return Ok(text.into());
    }
    let span = document.create_element("span")?;
    span.set_class_name(classes);
    if look.has(Look::CODE) {
        span.set_attribute("spellcheck", "false")?;
    }
    span.append_child(&text)?;
    Ok(span.into())
}

fn chip(text: &str, kind: ChipKind, label: &str) -> Result<Element, JsValue> {
    let document = document();
    let (class, icon) = match kind {
        ChipKind::File => ("prompt-chip", Icon::File),
        ChipKind::Folder => ("prompt-chip", Icon::Folder),
        ChipKind::Skill => ("prompt-chip", Icon::Blocks),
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
    list.set_attribute("aria-label", t!("Language of the code", "Langage du code"))?;
    let unknown = (!current.is_empty() && !LANGUAGES.contains(&current)).then_some(current);
    for language in std::iter::once("").chain(unknown).chain(LANGUAGES) {
        let option = document.create_element("option")?;
        option.set_attribute("value", language)?;
        if language == current {
            option.set_attribute("selected", "")?;
        }
        option.set_text_content(Some(if language.is_empty() {
            t!("Plain text", "Texte brut")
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
        assert!(same("a\nb", "a\nbc"));
        assert!(same("x @a/b y", "x @a/b yz"));
        assert!(same("```\na\n```", "```\nab\n```"));
        assert!(same("**a** b", "**ab** b"));
        assert!(same("1. a", "2. ab"));
        assert!(same("a **b", "a **bc"));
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
        // A mark that closes, one that makes a list, a wider number, another heading.
        assert!(!same("**a*", "**a**"));
        assert!(!same("-", "- "));
        assert!(!same("9. a", "10. a"));
        assert!(!same("# a", "## a"));
    }
}
