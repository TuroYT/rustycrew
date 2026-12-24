//! Cuts a growing text into its top-level blocks, so that only the last one is read
//! again while an agent writes.

use super::ast::{References, details_balance, opens_details, options};
use pulldown_cmark::{Event, Parser, Tag};
use std::ops::Range;

/// Follows one text.
#[derive(Debug, Default)]
pub struct Splitter {
    text: String,
    blocks: Vec<Range<usize>>,
    references: References,
}

impl Splitter {
    /// Reads the text again from its last known block on, or whole when `growing` is
    /// false or when it is not a continuation.
    pub fn update(&mut self, text: &str, growing: bool) {
        let from = if growing && text.starts_with(&self.text) {
            self.unsettled()
        } else {
            0
        };
        if from == 0 {
            self.references.clear();
        }
        self.blocks.retain(|block| block.start < from);
        self.read(&text[from..], from);
        text.clone_into(&mut self.text);
    }

    /// Where the blocks that may still change start. A block is settled once another one
    /// follows it whose first line is complete: `|` alone after a table is a paragraph,
    /// until `| 1` makes it one more row.
    fn unsettled(&self) -> usize {
        let last_line = self.text.rfind('\n').map_or(0, |at| at + 1);
        let settled = self
            .blocks
            .iter()
            .rposition(|block| block.start < last_line);
        settled.map_or(0, |at| self.blocks[at].start)
    }

    fn read(&mut self, text: &str, offset: usize) {
        let parser = Parser::new_ext(text, options());
        for (label, definition) in parser.reference_definitions().iter() {
            let url = definition.dest.to_string();
            self.references.entry(label.to_lowercase()).or_insert(url);
        }
        let mut depth = 0_usize;
        // How many `<details>` are open: what they hold is one block.
        let mut open = 0;
        for (event, range) in parser.into_offset_iter() {
            let starts = depth == 0;
            match event {
                Event::Start(_) => depth += 1,
                Event::End(_) => {
                    depth = depth.saturating_sub(1);
                    continue;
                }
                _ => {}
            }
            if !starts {
                continue;
            }
            let html = matches!(event, Event::Start(Tag::HtmlBlock));
            let balance = if html && (open > 0 || opens_details(&text[range.clone()])) {
                details_balance(&text[range.clone()])
            } else {
                0
            };
            match self.blocks.last_mut() {
                Some(last) if open > 0 => last.end = offset + range.end,
                _ => {
                    // The indentation is part of the block's meaning.
                    let line = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
                    self.blocks.push(offset + line..offset + range.end);
                }
            }
            open = (open + balance).max(0);
        }
    }

    /// The source of each block, in order.
    pub fn blocks(&self) -> impl ExactSizeIterator<Item = &str> {
        self.blocks.iter().map(|range| &self.text[range.clone()])
    }

    pub fn references(&self) -> &References {
        &self.references
    }

    /// Nothing more is coming: forget the text, which the blocks on screen hold already.
    pub fn close(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::super::ast::{Block, parse};
    use super::*;

    fn split(text: &str) -> Vec<String> {
        let mut splitter = Splitter::default();
        splitter.update(text, false);
        splitter.blocks().map(str::to_owned).collect()
    }

    const SAMPLE: &str = "Été 🦀\nsuite\n\n# Titre\n\n  - a\n\n    b\n  - c\n    1. d\n\n```rs\nfn a() {}\n\n\nfn b() {}\n```\n\n| a | b |\n|---|---|\n| 1 | é |\n\n    code\n\n> q\nlazy\n\n---\n<div>\nx\n</div>\n\n<details>\n<summary>S **é**</summary>\n\n- a\n\nb\n\n</details>\n\n> [!NOTE]\n> n[^1]\n\n[^1]: note\n\nSetext\n===\n\nfin **gras**";

    #[test]
    fn blocks_are_cut_at_the_top_level() {
        assert_eq!(split(""), [""; 0]);
        assert_eq!(
            split("a\n\n- b\n- c\n\n---\n"),
            ["a\n", "- b\n- c\n\n", "---\n"]
        );
        assert_eq!(split("a\n\n    b\n"), ["a\n", "    b\n"]);
    }

    /// Reading the blocks one by one gives the same as reading the whole.
    fn read(splitter: &Splitter) -> Vec<Block> {
        splitter
            .blocks()
            .flat_map(|block| parse(block, splitter.references()))
            .collect()
    }

    #[test]
    fn growing_a_character_at_a_time_ends_like_reading_it_whole() {
        let whole = parse(SAMPLE, &References::new());
        let mut splitter = Splitter::default();
        for (end, c) in SAMPLE.char_indices() {
            let text = &SAMPLE[..end + c.len_utf8()];
            splitter.update(text, true);
            assert_eq!(read(&splitter), parse(text, &References::new()), "{text:?}");
        }
        assert_eq!(read(&splitter), whole);
        splitter.update(SAMPLE, false);
        assert_eq!(read(&splitter), whole);
    }

    #[test]
    fn settled_blocks_are_left_alone() {
        let mut splitter = Splitter::default();
        splitter.update("a\n\nb\n\nc\n", true);
        let before: Vec<_> = splitter.blocks[..2].to_vec();
        assert_eq!(splitter.unsettled(), 6);
        splitter.update("a\n\nb\n\nc\nd", true);
        assert_eq!(splitter.blocks[..2], before[..]);
        assert_eq!(splitter.blocks().last(), Some("c\nd"));
        // Another text altogether.
        splitter.update("x", true);
        assert_eq!(splitter.blocks().collect::<Vec<_>>(), ["x"]);
        splitter.update("", true);
        assert_eq!(splitter.blocks().len(), 0);
    }

    #[test]
    fn late_definitions_reach_earlier_blocks_at_the_end() {
        let mut splitter = Splitter::default();
        splitter.update("[a][É]\n\nb\n\n[é]: https://a.b\n", true);
        assert_eq!(splitter.references()["é"], "https://a.b");
        splitter.close();
        assert!(splitter.references().is_empty());
    }
}
