//! What the text of a message looks like in the field, free of the browser.
//!
//! The text is the only truth. It is cut into lines and fenced code blocks, one after the
//! other. The words of a line that name a file or a skill become chips, and the others look
//! the way their marks say. Every position is a byte offset in the text.

use super::lists;
use crate::composer::markup::{LineKind, Look, line_kind, looks};
use std::collections::HashSet;
use std::ops::Range;

const FENCE: &str = "```";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChipKind {
    File,
    Folder,
    Skill,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Text {
        range: Range<usize>,
        look: Look,
    },
    Chip {
        range: Range<usize>,
        kind: ChipKind,
        /// What is shown: the file name, or the name of the skill.
        label: String,
    },
}

impl Piece {
    pub fn range(&self) -> &Range<usize> {
        match self {
            Self::Text { range, .. } | Self::Chip { range, .. } => range,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Line {
        range: Range<usize>,
        kind: LineKind,
        /// Empty when the line is.
        pieces: Vec<Piece>,
    },
    Code {
        /// The fences included, the line breaks around the block not.
        range: Range<usize>,
        language: String,
        body: Range<usize>,
    },
}

impl Block {
    pub fn range(&self) -> &Range<usize> {
        match self {
            Self::Line { range, .. } | Self::Code { range, .. } => range,
        }
    }
}

/// What turns a word into a chip besides its shape.
#[derive(Clone, Debug, Default)]
pub struct Known {
    /// Paths picked from the menu, for those that do not look like one.
    pub paths: HashSet<String>,
    pub skills: HashSet<String>,
    /// Where the word being typed starts: it stays text until the caret leaves it.
    pub typing: Option<usize>,
}

/// A code block written with its fences.
pub fn fenced(language: &str, body: &str) -> String {
    format!("{FENCE}{language}\n{body}\n{FENCE}")
}

/// The language of a line that opens a code block.
pub fn opening(line: &str) -> Option<&str> {
    line.strip_prefix(FENCE).filter(|language| {
        language
            .chars()
            .all(|c| c.is_alphanumeric() || "_+#.-".contains(c))
    })
}

/// Cuts a text into blocks. They are separated by exactly one line break, and there is
/// always at least one. An opening fence that nothing closes is plain text.
pub fn blocks(text: &str, known: &Known) -> Vec<Block> {
    cut(text, known, &|_| None)
}

/// A text already cut, with the start of the word that was being typed then.
#[derive(Clone, Copy)]
pub struct Before<'a> {
    pub text: &'a str,
    pub blocks: &'a [Block],
    pub typing: Option<usize>,
}

/// [`blocks`], taking from a text cut before the lines that did not change: reading the
/// marks of every line again is too slow for a key in a long message. The names in `known`
/// must be those of then, only the word being typed may differ.
pub fn reblocks(text: &str, known: &Known, before: Before<'_>) -> Vec<Block> {
    let (old, new) = (before.text.as_bytes(), text.as_bytes());
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old.iter().rev().zip(new.iter().rev());
    let tail = tail.take_while(|(a, b)| a == b).count();
    cut(text, known, &|line: Range<usize>| {
        // Where the line stood, when it is whole in what stayed at one end.
        let same_head = line.end < head || (line.end == head && old == new);
        let was = if same_head {
            line.start
        } else if line.start > new.len() - tail {
            line.start + old.len() - new.len()
        } else {
            return None;
        };
        let at = before
            .blocks
            .binary_search_by_key(&was, |block| block.range().start)
            .ok()?;
        let Block::Line {
            range,
            kind,
            pieces,
        } = &before.blocks[at]
        else {
            return None;
        };
        let typed = |typing: Option<usize>, range: &Range<usize>| {
            typing.is_some_and(|at| range.contains(&at))
        };
        if range.len() != line.len() || typed(before.typing, range) || typed(known.typing, &line) {
            return None;
        }
        let moved = |piece: &Range<usize>| {
            piece.start - range.start + line.start..piece.end - range.start + line.start
        };
        let mut pieces = pieces.clone();
        for piece in &mut pieces {
            let (Piece::Text { range, .. } | Piece::Chip { range, .. }) = piece;
            *range = moved(range);
        }
        Some(Block::Line {
            kind: *kind,
            pieces,
            range: line,
        })
    })
}

/// Cuts a text, asking `reuse` for each line that is not of a code block.
fn cut(text: &str, known: &Known, reuse: &dyn Fn(Range<usize>) -> Option<Block>) -> Vec<Block> {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in text.split('\n') {
        lines.push(at..at + line.len());
        at += line.len() + 1;
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        match code_at(text, &lines[at..]) {
            Some((language, last)) => {
                let end = lines[at + last].clone();
                out.push(Block::Code {
                    range: lines[at].start..end.end,
                    language,
                    body: lines[at].end + 1..end.start - 1,
                });
                at += last + 1;
            }
            None => {
                let range = lines[at].clone();
                out.push(reuse(range.clone()).unwrap_or_else(|| line(text, range, known)));
                at += 1;
            }
        }
    }
    out
}

/// The language and the number of the last line of the code block these lines start with. A
/// block without a line between its fences is not one: there would be nowhere to type.
fn code_at(text: &str, lines: &[Range<usize>]) -> Option<(String, usize)> {
    let language = opening(&text[lines.first()?.clone()])?;
    let last = lines
        .iter()
        .skip(1)
        .position(|line| &text[line.clone()] == FENCE)?
        + 1;
    (last > 1).then(|| (language.to_owned(), last))
}

fn line(text: &str, range: Range<usize>, known: &Known) -> Block {
    let mut chips = Vec::new();
    let mut at = range.start;
    while at < range.end {
        let starts_word = at == range.start
            || text[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        let chip = starts_word
            .then(|| chip_at(&text[..range.end], at, known))
            .flatten();
        match chip {
            Some(chip) => {
                at = chip.range().end;
                chips.push(chip);
            }
            None => at += text[at..].chars().next().map_or(1, char::len_utf8),
        }
    }
    let own = &text[range.clone()];
    Block::Line {
        kind: line_kind(own).0,
        pieces: dress(own, range.start, chips),
        range,
    }
}

/// The parts of a line that starts at `start`: its chips, and the text around them cut where
/// it looks different.
fn dress(line: &str, start: usize, chips: Vec<Piece>) -> Vec<Piece> {
    let whole = |chip: &Piece| chip.range().start - start..chip.range().end - start;
    let atoms: Vec<Range<usize>> = chips.iter().map(whole).collect();
    let mut chips = chips.into_iter().peekable();
    let mut out = Vec::new();
    for (range, look) in looks(line, &atoms) {
        let mut from = start + range.start;
        let to = start + range.end;
        while let Some(chip) = chips.next_if(|chip| chip.range().start < to) {
            if from < chip.range().start {
                let range = from..chip.range().start;
                out.push(Piece::Text { range, look });
            }
            from = chip.range().end;
            out.push(chip);
        }
        // A chip can end in a part that comes later.
        let past = out.last().map_or(from, |piece| piece.range().end);
        let from = from.max(past);
        if from < to {
            out.push(Piece::Text {
                range: from..to,
                look,
            });
        }
    }
    out
}

fn chip_at(text: &str, at: usize, known: &Known) -> Option<Piece> {
    if known.typing == Some(at) {
        return None;
    }
    let word = &text[at..];
    match word.chars().next()? {
        '@' => file_chip(word, at, known),
        '$' => {
            let name = bare_word(&word[1..]);
            known.skills.contains(name).then(|| Piece::Chip {
                range: at..at + 1 + name.len(),
                kind: ChipKind::Skill,
                label: name.to_owned(),
            })
        }
        _ => None,
    }
}

fn file_chip(word: &str, at: usize, known: &Known) -> Option<Piece> {
    let (path, len) = match word.strip_prefix("@\"") {
        Some(quoted) => {
            let path = &quoted[..quoted.find(['"', '\n'])?];
            // A quote that no line closes is not a path.
            quoted[path.len()..].starts_with('"').then_some(())?;
            (path, path.len() + 3)
        }
        None => {
            let path = bare_word(&word[1..]);
            (path, path.len() + 1)
        }
    };
    let looks_like_one = path.contains('/') || path.trim_matches('.').contains('.');
    if path.is_empty() || !(looks_like_one || known.paths.contains(path)) {
        return None;
    }
    let is_folder = path.ends_with('/');
    let name = path.trim_end_matches('/').rsplit('/').next()?;
    Some(Piece::Chip {
        range: at..at + len,
        kind: if is_folder {
            ChipKind::Folder
        } else {
            ChipKind::File
        },
        label: if name.is_empty() { path } else { name }.to_owned(),
    })
}

/// A word up to the next space, without the punctuation and the marks that end a sentence.
fn bare_word(text: &str) -> &str {
    let word = &text[..text.find(char::is_whitespace).unwrap_or(text.len())];
    word.trim_end_matches([
        '.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\'', '*', '`', '~',
    ])
}

/// A change of the text, and where it leaves the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edited {
    pub text: String,
    pub caret: usize,
}

/// Grows a range so that it holds the chips it touches whole.
pub fn whole_chips(blocks: &[Block], range: Range<usize>) -> Range<usize> {
    let mut out = range.clone();
    for piece in pieces(blocks) {
        if let Piece::Chip { range: chip, .. } = piece
            && chip.start < range.end
            && range.start < chip.end
        {
            out = out.start.min(chip.start)..out.end.max(chip.end);
        }
    }
    out
}

fn pieces(blocks: &[Block]) -> impl Iterator<Item = &Piece> {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Line { pieces, .. } => Some(pieces.as_slice()),
            Block::Code { .. } => None,
        })
        .flatten()
}

/// The code block whose body holds the position.
pub fn code_around(blocks: &[Block], at: usize) -> Option<&Block> {
    blocks.iter().find(
        |block| matches!(block, Block::Code { body, .. } if body.start <= at && at <= body.end),
    )
}

/// Puts `with` in place of a range. A code block cut by one end of the range is left whole:
/// what stays of its head remains code, what stays of its tail becomes text.
pub fn splice(text: &str, blocks: &[Block], range: Range<usize>, with: &str) -> Edited {
    let range = whole_chips(blocks, range);
    let body_of = |at| match code_around(blocks, at) {
        Some(Block::Code { range, body, .. }) => Some((range.clone(), body.clone())),
        _ => None,
    };
    let (first, last) = (body_of(range.start), body_of(range.end));
    let caret = range.start + with.len();
    if first == last {
        return Edited {
            text: format!("{}{with}{}", &text[..range.start], &text[range.end..]),
            caret,
        };
    }
    let mut out = format!("{}{with}", &text[..range.start]);
    if first.is_some() {
        out.push('\n');
        out.push_str(FENCE);
    }
    let (rest, after) = match last {
        Some((block, body)) => (&text[range.end..body.end], &text[block.end..]),
        None => (&text[range.end..], ""),
    };
    if first.is_some() && !(rest.is_empty() && after.is_empty()) && !rest.starts_with('\n') {
        out.push('\n');
    }
    out.push_str(rest);
    out.push_str(after);
    Edited { text: out, caret }
}

/// Backspace with nothing selected, where the browser alone would get it wrong: after a
/// chip, after the mark of a list item, at the start of a code block, or right under one.
pub fn backspace(text: &str, blocks: &[Block], caret: usize) -> Option<Edited> {
    if let Some(chip) = pieces(blocks)
        .find(|piece| matches!(piece, Piece::Chip { range, .. } if range.end == caret))
    {
        return Some(splice(text, blocks, chip.range().clone(), ""));
    }
    if is_plain(blocks, &(caret..caret))
        && let Some(edited) = lists::backspace(text, caret)
    {
        return Some(edited);
    }
    for (at, block) in blocks.iter().enumerate() {
        match block {
            // The fences go, the code stays as text.
            Block::Code { range, body, .. } if body.start == caret => {
                return Some(Edited {
                    text: format!(
                        "{}{}{}",
                        &text[..range.start],
                        &text[body.clone()],
                        &text[range.end..]
                    ),
                    caret: range.start,
                });
            }
            Block::Line { range, .. } if range.start == caret && at > 0 => {
                let Block::Code { body, .. } = &blocks[at - 1] else {
                    return None;
                };
                // An empty line under a block goes, with the line break before it.
                let text = if range.is_empty() {
                    format!("{}{}", &text[..caret - 1], &text[caret..])
                } else {
                    text.to_owned()
                };
                return Some(Edited {
                    text,
                    caret: body.end,
                });
            }
            _ => {}
        }
    }
    None
}

/// Delete with nothing selected, in the same places.
pub fn delete_forward(text: &str, blocks: &[Block], caret: usize) -> Option<Edited> {
    if let Some(chip) = pieces(blocks)
        .find(|piece| matches!(piece, Piece::Chip { range, .. } if range.start == caret))
    {
        return Some(splice(text, blocks, chip.range().clone(), ""));
    }
    let stay = |caret| {
        Some(Edited {
            text: text.to_owned(),
            caret,
        })
    };
    blocks
        .iter()
        .enumerate()
        .find_map(|(at, block)| match block {
            Block::Code { body, .. } if body.end == caret => stay(caret),
            Block::Line { range, .. } if range.end == caret => match blocks.get(at + 1)? {
                Block::Code { body, .. } => stay(body.start),
                Block::Line { .. } => None,
            },
            _ => None,
        })
}

/// Enter as a line break. After a line that opens a code block it closes the block and goes
/// inside; in a block it keeps the indentation, and a second blank line at the end leaves
/// it.
pub fn line_break(text: &str, blocks: &[Block], range: Range<usize>) -> Edited {
    if range.is_empty()
        && let Some(Block::Code {
            range: block, body, ..
        }) = code_around(blocks, range.start)
    {
        let before = &text[body.start..range.start];
        if range.start == body.end && (before.ends_with("\n\n") || before == "\n") {
            let kept = body.start + before.trim_end_matches('\n').len();
            let after = text[block.end..].strip_prefix('\n').unwrap_or_default();
            let head = format!("{}\n{FENCE}\n", &text[..kept]);
            return Edited {
                caret: head.len(),
                text: format!("{head}{after}"),
            };
        }
        let line = &before[before.rfind('\n').map_or(0, |at| at + 1)..];
        let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        return splice(text, blocks, range, &format!("\n{indent}"));
    }
    let line = &text[text[..range.start].rfind('\n').map_or(0, |at| at + 1)..range.start];
    let rest_is_free = text[range.end..].is_empty() || text[range.end..].starts_with('\n');
    if code_around(blocks, range.start).is_none() && rest_is_free && opening(line).is_some() {
        let head = format!("{}\n", &text[..range.start]);
        let after = text[range.end..].strip_prefix('\n').unwrap_or_default();
        return Edited {
            caret: head.len(),
            text: format!("{head}\n{FENCE}\n{after}"),
        };
    }
    let whole = whole_chips(blocks, range.clone());
    is_plain(blocks, &whole)
        .then(|| lists::line_break(text, whole))
        .flatten()
        .unwrap_or_else(|| splice(text, blocks, range, "\n"))
}

/// Whether both ends of a range are outside the code blocks.
fn is_plain(blocks: &[Block], range: &Range<usize>) -> bool {
    [range.start, range.end]
        .iter()
        .all(|at| code_around(blocks, *at).is_none())
}

/// Tab in a list. `None` where it is not for the text.
pub fn shift(
    text: &str,
    blocks: &[Block],
    range: Range<usize>,
    back: bool,
) -> Option<(String, Range<usize>)> {
    // What is in a block of code is no list, even when both ends are around it.
    let has_code = blocks.iter().any(|block| {
        matches!(block, Block::Code { range: code, .. } if code.start <= range.end && range.start <= code.end)
    });
    (!has_code)
        .then(|| lists::shift(text, range, back))
        .flatten()
}

/// Tab in a code block: indents the lines of the selection by two spaces, or takes as much
/// away. Gives the text and the new selection.
pub fn indent(text: &str, range: Range<usize>, back: bool) -> (String, Range<usize>) {
    if range.is_empty() && !back {
        let text = format!("{}  {}", &text[..range.start], &text[range.end..]);
        return (text, range.start + 2..range.start + 2);
    }
    let first = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let mut out = text[..first].to_owned();
    let (mut start, mut end) = (range.start, range.end);
    let mut at = first;
    for line in text[first..range.end].split_inclusive('\n') {
        let (kept, moved) = if back {
            let spaces = line.len() - line.trim_start_matches(' ').len();
            let gone = if line.starts_with('\t') {
                1
            } else {
                spaces.min(2)
            };
            (&line[gone..], -(gone as isize))
        } else {
            out.push_str("  ");
            (line, 2)
        };
        out.push_str(kept);
        let shift = |edge: usize, moved: isize| edge.saturating_add_signed(moved);
        if at == first {
            start = shift(start, moved).max(first);
        }
        end = shift(end, moved).max(first);
        at += line.len();
    }
    out.push_str(&text[range.end..]);
    (out, start..end.max(start))
}

/// Whether what is typed right after a chip needs a space first, not to glue to it.
pub fn needs_space(blocks: &[Block], caret: usize, typed: &str) -> bool {
    typed.chars().next().is_some_and(char::is_alphanumeric)
        && pieces(blocks)
            .any(|piece| matches!(piece, Piece::Chip { range, .. } if range.end == caret))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str) -> Vec<Block> {
        blocks(text, &Known::default())
    }

    /// Blocks as words, to compare at a glance.
    fn sketch(text: &str, known: &Known) -> Vec<String> {
        blocks(text, known)
            .iter()
            .map(|block| match block {
                Block::Code { language, body, .. } => {
                    format!("code({language}) {:?}", &text[body.clone()])
                }
                Block::Line { pieces, .. } => pieces
                    .iter()
                    .map(|piece| match piece {
                        Piece::Text { range, .. } => format!("{:?}", &text[range.clone()]),
                        Piece::Chip { label, .. } => format!("[{label}]"),
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
            })
            .collect()
    }

    fn plain(text: &str) -> Vec<String> {
        sketch(text, &Known::default())
    }

    /// The text with `|` where the caret is, taken out of it.
    fn marked(text: &str) -> (String, usize) {
        let caret = text.find('|').expect("a caret in the text");
        (text.replacen('|', "", 1), caret)
    }

    fn show(edited: &Edited) -> String {
        format!(
            "{}|{}",
            &edited.text[..edited.caret],
            &edited.text[edited.caret..]
        )
    }

    /// Every change of a part of a text by another gives the same blocks, cut again from
    /// what was there or from nothing, whatever word is being typed before and after.
    #[test]
    fn cutting_again_gives_the_same_blocks() {
        let text = "a @b/c\n```\nd\n```\n\né 🦀 **f**\n- g @h/i\n```x\n@j/k";
        let parts = ["", "x", "é", "\n", "```", "\n```\n", "@l/m ", "**", "- "];
        let edges: Vec<usize> = (0..=text.len())
            .filter(|at| text.is_char_boundary(*at))
            .collect();
        for &from in &edges {
            for &to in edges.iter().filter(|to| **to >= from).take(6) {
                for part in parts {
                    let next = format!("{}{part}{}", &text[..from], &text[to..]);
                    for (was, now) in [(None, None), (Some(2), None), (None, Some(from))] {
                        let before = Known {
                            typing: was,
                            ..Known::default()
                        };
                        let known = Known {
                            typing: now,
                            ..Known::default()
                        };
                        let old = blocks(text, &before);
                        let before = Before {
                            text,
                            blocks: &old,
                            typing: was,
                        };
                        assert_eq!(
                            reblocks(&next, &known, before),
                            blocks(&next, &known),
                            "{from}..{to} {part:?} {was:?} {now:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_text_is_cut_into_its_lines() {
        assert_eq!(plain(""), [""]);
        assert_eq!(plain("a\nb"), ["\"a\"", "\"b\""]);
        assert_eq!(plain("a\n"), ["\"a\"", ""]);
    }

    #[test]
    fn code_blocks_are_cut_out_with_the_lines_around_them() {
        assert_eq!(
            plain("see\n```rust\nfn é() {}\n```\nend"),
            ["\"see\"", "code(rust) \"fn é() {}\"", "\"end\""]
        );
        // Alone, and one after the other.
        assert_eq!(plain("```\n\n```"), ["code() \"\""]);
        assert_eq!(
            plain("```\na\n```\n```c++\nb\n```"),
            ["code() \"a\"", "code(c++) \"b\""]
        );
        // An empty line between or after them is a line to type in.
        assert_eq!(
            plain("```\na\n```\n\n```\nb\n```\n"),
            ["code() \"a\"", "", "code() \"b\"", ""]
        );
    }

    #[test]
    fn a_fence_that_is_not_one_stays_text() {
        for text in ["```rust", "```\na", "```\n```", "x```\na\n```", "```a b\nc"] {
            let all = cut(text);
            assert_eq!(all.len(), text.split('\n').count(), "{text:?}");
            let is_line = |block: &Block| matches!(block, Block::Line { .. });
            assert!(all.iter().all(is_line), "{text:?}");
        }
    }

    #[test]
    fn blocks_cover_the_text_with_one_break_between_them() {
        for text in [
            "",
            "\n",
            "a",
            "a\n```\nb\n```",
            "```\n\n\n```\n\n",
            "é\n```x\n🦀\n```\nz\n",
        ] {
            let all = cut(text);
            assert_eq!(all[0].range().start, 0);
            assert_eq!(all[all.len() - 1].range().end, text.len());
            for pair in all.windows(2) {
                assert_eq!(pair[0].range().end + 1, pair[1].range().start, "{text:?}");
            }
        }
    }

    #[test]
    fn words_that_name_a_file_become_chips() {
        assert_eq!(
            plain("read @src/main.rs, now"),
            ["\"read \" [main.rs] \", now\""]
        );
        assert_eq!(plain("@\"my notes.md\" x"), ["[my notes.md] \" x\""]);
        assert_eq!(plain("@src/"), ["[src]"]);
        assert_eq!(plain("@é/🦀.md."), ["[🦀.md] \".\""]);
        // Addresses, bare names, dots and open quotes are text.
        for text in ["me@a.b", "@someone", "@", "@...", "@\"a/b", "$skill", "$5"] {
            assert_eq!(plain(text), [format!("{text:?}")]);
        }
    }

    #[test]
    fn marks_cut_a_line_around_its_chips() {
        assert_eq!(
            plain("- **é @a/_b_.rs** c"),
            ["\"- \" \"**\" \"é \" [_b_.rs] \"**\" \" c\""]
        );
        assert_eq!(
            plain("**see @a/_b_.rs now** c"),
            ["\"**\" \"see \" [_b_.rs] \" now\" \"**\" \" c\""]
        );
        // One that starts in the marks of a span of code.
        assert_eq!(plain("` @a/b `"), ["\"`\" \" \" [b] \" \" \"`\""]);
        for text in ["` @a/b` c", "``  @a/b.c``", "@a/b", "**@a/b**"] {
            let all = cut(text);
            let ends: Vec<_> = pieces(&all).map(|piece| piece.range().clone()).collect();
            assert_eq!(ends[0].start, 0, "{text:?}");
            assert_eq!(ends[ends.len() - 1].end, text.len(), "{text:?}");
            assert!(
                ends.windows(2).all(|two| two[0].end == two[1].start),
                "{text:?}: {ends:?}"
            );
        }
    }

    #[test]
    fn a_list_goes_on_but_not_in_code_nor_over_it() {
        let enter = |text: &str| {
            let (text, caret) = marked(text);
            show(&line_break(&text, &cut(&text), caret..caret))
        };
        assert_eq!(enter("- a|"), "- a\n- |");
        assert_eq!(enter("```\n- a|\n```"), "```\n- a\n|\n```");
        assert_eq!(enter("1. @a/b|"), "1. @a/b\n2. |");
        let text = "- a\n```\n- b\n```\n- c";
        let all = cut(text);
        assert_eq!(shift(text, &all, 2..text.len(), false), None);
        assert!(shift(text, &all, 2..2, false).is_some());
        assert_eq!(shift(text, &all, 9..9, false), None);
    }

    #[test]
    fn picked_names_and_skills_become_chips_too() {
        let known = Known {
            paths: ["Makefile".to_owned()].into(),
            skills: ["review".to_owned()].into(),
            typing: None,
        };
        assert_eq!(
            sketch("$review @Makefile $other", &known),
            ["[review] \" \" [Makefile] \" $other\""]
        );
    }

    #[test]
    fn the_word_being_typed_is_text_until_the_caret_leaves() {
        let known = Known {
            typing: Some(2),
            ..Known::default()
        };
        assert_eq!(sketch("a @b/c @b/d", &known), ["\"a @b/c \" [d]"]);
    }

    #[test]
    fn a_range_takes_the_chips_it_touches_whole() {
        let text = "a @b/c d";
        let all = cut(text);
        assert_eq!(whole_chips(&all, 4..7), 2..7);
        assert_eq!(whole_chips(&all, 0..2), 0..2);
        assert_eq!(whole_chips(&all, 6..6), 6..6);
        assert_eq!(show(&splice(text, &all, 5..8, "x")), "a x|");
    }

    #[test]
    fn a_selection_that_cuts_a_block_leaves_it_whole() {
        let text = "ab\n```\ncode\n```\nend";
        let all = cut(text);
        // From the text into the code: what is left of the code is text.
        assert_eq!(show(&splice(text, &all, 1..9, "")), "a|de\nend");
        // From the code to the text after it: the block closes.
        assert_eq!(
            show(&splice(text, &all, 9..17, "")),
            "ab\n```\nco|\n```\nnd"
        );
        // To the very end.
        assert_eq!(show(&splice(text, &all, 9..19, "")), "ab\n```\nco|\n```");
        // The whole block, and a change inside it.
        assert_eq!(show(&splice(text, &all, 2..16, "")), "ab|end");
        assert_eq!(
            show(&splice(text, &all, 8..10, "é")),
            "ab\n```\ncé|e\n```\nend"
        );
        // From one block into another.
        let text = "```\nab\n```\n```x\ncd\n```\nend";
        let all = cut(text);
        let from = text.find('b').unwrap();
        let to = text.find('d').unwrap();
        assert_eq!(
            show(&splice(text, &all, from..to, "")),
            "```\na|\n```\nd\nend"
        );
    }

    #[test]
    fn backspace_takes_a_chip_whole_and_opens_a_block() {
        let back = |text: &str| {
            let (text, caret) = marked(text);
            backspace(&text, &cut(&text), caret).map(|edited| show(&edited))
        };
        assert_eq!(back("a @b/c| d").as_deref(), Some("a | d"));
        assert_eq!(back("ab|"), None);
        assert_eq!(back("|"), None);
        assert_eq!(back("a\n```\n|b\n```\nc").as_deref(), Some("a\n|b\nc"));
        assert_eq!(back("```\n|\n```").as_deref(), Some("|"));
        // Under a block: the empty line goes, a full one stays.
        assert_eq!(back("```\nb\n```\n|").as_deref(), Some("```\nb|\n```"));
        assert_eq!(back("```\nb\n```\n|c").as_deref(), Some("```\nb|\n```\nc"));
    }

    #[test]
    fn delete_goes_into_a_block_without_breaking_it() {
        let delete = |text: &str| {
            let (text, caret) = marked(text);
            delete_forward(&text, &cut(&text), caret).map(|edited| show(&edited))
        };
        assert_eq!(delete("|@b/c d").as_deref(), Some("| d"));
        assert_eq!(
            delete("a|\n```\nb\n```").as_deref(),
            Some("a\n```\n|b\n```")
        );
        assert_eq!(
            delete("```\nb|\n```\nc").as_deref(),
            Some("```\nb|\n```\nc")
        );
        assert_eq!(delete("a|b"), None);
        assert_eq!(delete("ab|"), None);
    }

    #[test]
    fn enter_after_a_fence_opens_a_block() {
        let enter = |text: &str| {
            let (text, caret) = marked(text);
            show(&line_break(&text, &cut(&text), caret..caret))
        };
        assert_eq!(enter("```rust|"), "```rust\n|\n```\n");
        assert_eq!(enter("a\n```|\nb"), "a\n```\n|\n```\nb");
        // Not at the end of the line, or not a fence.
        assert_eq!(enter("```| x"), "```\n| x");
        assert_eq!(enter("a|"), "a\n|");
        assert_eq!(enter("|"), "\n|");
    }

    #[test]
    fn enter_in_a_block_keeps_the_indentation_and_two_blank_lines_leave_it() {
        let enter = |text: &str| {
            let (text, caret) = marked(text);
            show(&line_break(&text, &cut(&text), caret..caret))
        };
        assert_eq!(enter("```\n  a|\n```"), "```\n  a\n  |\n```");
        assert_eq!(enter("```\na\n\n|\n```"), "```\na\n```\n|");
        assert_eq!(enter("```\na\n\n|\n```\nb"), "```\na\n```\n|b");
        assert_eq!(enter("```\na\n|\n```"), "```\na\n\n|\n```");
        // An empty block is left the same way.
        assert_eq!(enter("```\n\n|\n```"), "```\n\n```\n|");
        // Blank lines in the middle are just lines.
        assert_eq!(enter("```\n\n\n|b\n```"), "```\n\n\n\n|b\n```");
    }

    #[test]
    fn tab_moves_the_lines_of_the_selection() {
        assert_eq!(indent("ab", 1..1, false), ("a  b".into(), 3..3));
        assert_eq!(indent("a\nb", 0..3, false), ("  a\n  b".into(), 2..7));
        assert_eq!(indent("  a\n b", 0..6, true), ("a\nb".into(), 0..3));
        assert_eq!(indent("\ta", 2..2, true), ("a".into(), 1..1));
        // Nothing to take away.
        assert_eq!(indent("é", 2..2, true), ("é".into(), 2..2));
        assert_eq!(indent("", 0..0, true), (String::new(), 0..0));
    }

    #[test]
    fn a_letter_after_a_chip_gets_a_space() {
        let text = "@a/b x";
        let all = cut(text);
        assert!(needs_space(&all, 4, "y"));
        assert!(!needs_space(&all, 4, ","));
        assert!(!needs_space(&all, 5, "y"));
        assert!(!needs_space(&all, 4, ""));
    }
}
