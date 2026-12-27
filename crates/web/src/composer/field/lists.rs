//! Lists and quotes that go on by themselves, free of the browser: what a new line, Tab and
//! Backspace do in them. The numbers that follow stay in order.

use super::layout::Edited;
use crate::composer::markup::{Bullet, Item, item_of, quote_of};
use std::ops::Range;

/// The highest number Markdown takes.
const LAST: u32 = 999_999_999;

/// A text as lines, to change the start of some of them. The places of the selection are
/// counted from the end of their line, which such changes leave alone.
struct Lines {
    all: Vec<String>,
    ends: [(usize, usize); 2],
}

impl Lines {
    fn new(text: &str, selection: &Range<usize>) -> Self {
        let place = |at: usize| {
            let line = text[..at].matches('\n').count();
            let rest = &text[at..];
            (line, rest.find('\n').unwrap_or(rest.len()))
        };
        Self {
            all: text.split('\n').map(str::to_owned).collect(),
            ends: [place(selection.start), place(selection.end)],
        }
    }

    fn text(&self) -> (String, Range<usize>) {
        let at = |(line, from_end): (usize, usize)| {
            let before: usize = self.all[..line].iter().map(|line| line.len() + 1).sum();
            before + self.all[line].len().saturating_sub(from_end)
        };
        let [start, end] = self.ends.map(at);
        (self.all.join("\n"), start..end)
    }

    fn item(&self, at: usize) -> Option<Item<'_>> {
        item_of(self.all.get(at)?)
    }

    /// How deep a line of a list stands: the spaces before its words or its sign. `None` for a
    /// line that ends the list `at` is in.
    fn depth(&self, line: usize, quote: &str) -> Option<usize> {
        let line = self.all.get(line)?;
        let own = quote_of(line);
        if own.trim_end() != quote.trim_end() {
            return None;
        }
        let rest = &line[own.len()..];
        let words = rest.trim_start_matches([' ', '\t']);
        let depth = rest.len() - words.len();
        (!words.is_empty() && (depth > 0 || item_of(line).is_some())).then_some(depth)
    }

    /// The closest item above, in the same list, that stands at `depth` or less.
    fn above(&self, at: usize, depth: usize) -> Option<usize> {
        let quote = quote_of(&self.all[at]);
        (0..at)
            .rev()
            .map_while(|line| Some((line, self.depth(line, quote)?)))
            .find(|(line, its)| *its <= depth && self.item(*line).is_some())
            .map(|(line, _)| line)
    }

    /// The item before this one in its list.
    fn sibling_above(&self, at: usize) -> Option<usize> {
        let depth = self.item(at)?.indent.len();
        self.above(at, depth).filter(|above| {
            self.item(*above)
                .is_some_and(|item| item.indent.len() == depth)
        })
    }

    /// The numbered items that follow one in its list.
    fn siblings_below(&self, at: usize) -> Vec<usize> {
        let Some(Item {
            quote,
            indent,
            bullet: Bullet::Number(_, sign),
            ..
        }) = self.item(at)
        else {
            return Vec::new();
        };
        (at + 1..self.all.len())
            .map_while(|line| {
                let depth = self.depth(line, quote)?;
                if depth > indent.len() {
                    return Some(None);
                }
                let same = depth == indent.len()
                    && matches!(self.item(line)?.bullet, Bullet::Number(_, own) if own == sign);
                same.then_some(Some(line))
            })
            .flatten()
            .collect()
    }

    /// Gives an item the sign of another one.
    fn take_bullet(&mut self, at: usize, from: usize) {
        let (Some(own), Some(other)) = (self.item(at), self.item(from)) else {
            return;
        };
        let start = own.quote.len() + own.indent.len();
        let (old, new) = (own.bullet.to_string(), other.bullet.to_string());
        self.all[at].replace_range(start..start + old.len(), &new);
    }

    fn number(&self, at: usize) -> Option<u32> {
        match self.item(at)?.bullet {
            Bullet::Number(number, _) => Some(number),
            Bullet::Sign(_) => None,
        }
    }

    fn set_number(&mut self, at: usize, number: u32) {
        let Some(old) = self.number(at) else {
            return;
        };
        let number = number.min(LAST);
        if old == number {
            return;
        }
        // Nothing before it holds a digit.
        self.all[at] = self.all[at].replacen(&old.to_string(), &number.to_string(), 1);
    }

    /// Whether the numbers around an item are all the same, which Markdown takes too.
    fn is_even(&self, at: usize) -> bool {
        self.is_even_without(at, &(0..0))
    }

    /// The same, the lines of `apart` left out: they only just came.
    fn is_even_without(&self, at: usize, apart: &Range<usize>) -> bool {
        let own = self.number(at);
        let above = self.sibling_above(at).filter(|line| !apart.contains(line));
        let below = self.siblings_below(at);
        let below = below.into_iter().find(|line| !apart.contains(line));
        own.is_some()
            && [above, below]
                .into_iter()
                .flatten()
                .any(|other| self.number(other) == own)
    }

    /// Has the items after one count on from it.
    fn count_on(&mut self, at: usize) {
        let Some(number) = self.number(at) else {
            return;
        };
        for (line, number) in self.siblings_below(at).into_iter().zip(number + 1..) {
            self.set_number(line, number);
        }
    }
}

/// The line that holds a position: where it starts, and its text.
fn line_at(text: &str, at: usize) -> (usize, &str) {
    let start = text[..at].rfind('\n').map_or(0, |at| at + 1);
    let end = text[at..].find('\n').map_or(text.len(), |end| at + end);
    (start, &text[start..end])
}

/// A new line in a list or a quote starts the next item; on an item without words it ends
/// the list, or the list inside the list. `None` where a line is just a line.
pub fn line_break(text: &str, range: Range<usize>) -> Option<Edited> {
    let (start, line) = line_at(text, range.start);
    let column = range.start - start;
    let item = item_of(line);
    let head = item.as_ref().map_or(quote_of(line).len(), |item| item.head);
    if head == 0 || column < head {
        return None;
    }
    if range.is_empty() && line[head..].trim().is_empty() {
        if item.as_ref().is_some_and(|item| !item.indent.is_empty()) {
            let (text, caret) = shift(text, range, true)?;
            return Some(Edited {
                text,
                caret: caret.end,
            });
        }
        let kept = item.map_or("", |item| item.quote);
        return Some(Edited {
            text: format!("{}{kept}{}", &text[..start], &text[start + line.len()..]),
            caret: start + kept.len(),
        });
    }
    let mark = match &item {
        None => line[..head].to_owned(),
        Some(item) => {
            let made = if item.has_box { "[ ] " } else { "" };
            format!("{}{}{} {made}", item.quote, item.indent, item.bullet)
        }
    };
    let is_even = item.is_some_and(|_| {
        let lines = Lines::new(text, &range);
        lines.is_even(lines.ends[0].0)
    });
    let caret = range.start + 1 + mark.len();
    let rest = text[range.end..].trim_start_matches(' ');
    let text = format!("{}\n{mark}{rest}", &text[..range.start]);
    let mut lines = Lines::new(&text, &(caret..caret));
    let at = lines.ends[0].0;
    if !is_even && let Some(number) = lines.number(at) {
        lines.set_number(at, number + 1);
        lines.count_on(at);
    }
    let (text, caret) = lines.text();
    Some(Edited {
        text,
        caret: caret.end,
    })
}

/// Tab in a list puts the items of the selection, with what is in them, one level deeper, or
/// back. `None` where there is no list, or nothing to go back to.
pub fn shift(text: &str, range: Range<usize>, back: bool) -> Option<(String, Range<usize>)> {
    let mut lines = Lines::new(text, &range);
    let [(first, _), (mut last, _)] = lines.ends;
    // A selection that stops at the start of a line does not hold it.
    if last > first && text[..range.end].ends_with('\n') {
        last -= 1;
    }
    let first = (first..=last).find(|line| lines.item(*line).is_some())?;
    let item = lines.item(first)?;
    let (from, quote) = (item.indent.len(), item.quote.to_owned());
    let target = if back {
        if from == 0 {
            return None;
        }
        let parent = lines.above(first, from - 1);
        parent.map_or(0, |parent| {
            lines.item(parent).map_or(0, |item| item.indent.len())
        })
    } else {
        match lines.above(first, from).and_then(|above| lines.item(above)) {
            Some(above) if above.indent.len() == from => above.inner_indent(),
            None if from == 0 => item.inner_indent(),
            // It is already as deep as it can be.
            _ => return Some((text.to_owned(), range)),
        }
    };
    let depth = lines.depth(last, &quote).unwrap_or(from);
    let inside = (last + 1..lines.all.len())
        .take_while(|line| lines.depth(*line, &quote).is_some_and(|its| its > depth));
    let last = last + inside.count();
    let before = lines.sibling_above(first);
    for line in first..=last {
        lines.move_by(line, from, target);
    }
    if back && let Some(above) = lines.sibling_above(first) {
        lines.take_bullet(first, above);
    }
    lines.number_again(first, last, before, from);
    Some(lines.text())
}

impl Lines {
    /// Moves a line along with an item that goes from one depth to another.
    fn move_by(&mut self, at: usize, from: usize, to: usize) {
        let line = &mut self.all[at];
        let start = quote_of(line).len();
        if line[start..].is_empty() {
            return;
        }
        if to > from {
            line.insert_str(start, &" ".repeat(to - from));
        } else {
            let spaces = line[start..].len() - line[start..].trim_start_matches([' ', '\t']).len();
            line.replace_range(start..start + spaces.min(from - to), "");
        }
    }

    /// Puts the numbers in order after the lines from `first` to `last` left the depth `from`,
    /// where `before` was the item before them.
    fn number_again(&mut self, first: usize, last: usize, before: Option<usize>, from: usize) {
        if self.number(first).is_some() {
            let above = self.sibling_above(first);
            let number = above.map_or(Some(1), |above| {
                let step = u32::from(!self.is_even_without(above, &(first..last + 1)));
                self.number(above).map(|number| number + step)
            });
            if let Some(number) = number {
                self.set_number(first, number);
            }
            self.count_on(first);
        }
        // What stays behind counts on from the item before, or anew in the one that left.
        if let Some(before) = before.filter(|before| !self.is_even(*before)) {
            self.count_on(before);
        }
        let next = last + 1;
        let is_left = self
            .item(next)
            .is_some_and(|item| item.indent.len() == from && self.sibling_above(next).is_none());
        if is_left {
            self.set_number(next, 1);
            self.count_on(next);
        }
    }
}

/// Backspace right after the mark of an item takes the whole mark.
pub fn backspace(text: &str, caret: usize) -> Option<Edited> {
    let (start, line) = line_at(text, caret);
    let item = item_of(line).filter(|item| start + item.head == caret)?;
    let kept = item.quote;
    Some(Edited {
        text: format!("{}{kept}{}", &text[..start], &text[caret..]),
        caret: start + kept.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text with `|` where the selection starts and ends, taken out of it.
    fn marked(text: &str) -> (String, Range<usize>) {
        let start = text.find('|').expect("a caret in the text");
        let text = text.replacen('|', "", 1);
        let end = text.find('|').unwrap_or(start);
        (text.replacen('|', "", 1), start..end)
    }

    fn enter(text: &str) -> Option<String> {
        let (text, range) = marked(text);
        line_break(&text, range).map(|edited| {
            let mut text = edited.text;
            text.insert(edited.caret, '|');
            text
        })
    }

    fn tab(text: &str, back: bool) -> Option<String> {
        let (text, range) = marked(text);
        shift(&text, range, back).map(|(mut text, range)| {
            if !range.is_empty() {
                text.insert(range.end, '|');
            }
            text.insert(range.start, '|');
            text
        })
    }

    #[track_caller]
    fn is(found: Option<String>, expected: &str) {
        assert_eq!(found.as_deref(), Some(expected));
    }

    #[test]
    fn a_new_line_starts_the_next_item() {
        is(enter("1. é|"), "1. é\n2. |");
        is(enter("9) a|"), "9) a\n10) |");
        is(enter("- a|"), "- a\n- |");
        is(enter("* 🦀|"), "* 🦀\n* |");
        is(enter("- [x] a|"), "- [x] a\n- [ ] |");
        is(enter("> a|"), "> a\n> |");
        is(enter("> 1. a|"), "> 1. a\n> 2. |");
        is(enter("  - a|\nb"), "  - a\n  - |\nb");
        // In the middle, and over a selection.
        is(enter("1. ab| cd"), "1. ab\n2. |cd");
        is(enter("1. a|b\nc|d"), "1. a\n2. |d");
        is(enter("1. |a"), "1. \n2. |a");
    }

    #[test]
    fn a_new_line_on_an_empty_item_ends_the_list() {
        is(enter("- a\n- |"), "- a\n|");
        is(enter("1. a\n2. |\nb"), "1. a\n|\nb");
        is(enter("- [ ] |"), "|");
        is(enter("> |"), "|");
        // One thing at a time.
        is(enter("> - |"), "> |");
        is(enter("1. a\n   - |"), "1. a\n2. |");
        is(enter("1. a\n   1. b\n   2. |"), "1. a\n   1. b\n2. |");
    }

    #[test]
    fn elsewhere_a_line_is_a_line() {
        for text in [
            "|", "a|", "|- a", "-| a", "-a|", "1.a|", "**a**|", "#12|", "# a|", "\n|\n- a",
        ] {
            assert_eq!(enter(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_items_after_a_new_one_count_on() {
        is(
            enter("1. a|\n2. b\n   - x\n   7. y\n3. c\n\n4. d"),
            "1. a\n2. |\n3. b\n   - x\n   7. y\n4. c\n\n4. d",
        );
        is(enter("9. a|\n10. b\ntext"), "9. a\n10. |\n11. b\ntext");
        // Another sign, another quote and another list are left alone.
        is(enter("1. a|\n2) b"), "1. a\n2. |\n2) b");
        is(enter("1. a|\n> 2. b"), "1. a\n2. |\n> 2. b");
        is(enter("1. a|\n- b\n2. c"), "1. a\n2. |\n- b\n2. c");
        // Numbers that are all the same stay so.
        is(enter("1. a\n1. b|\n1. c"), "1. a\n1. b\n1. |\n1. c");
        is(enter("1. a|\n1. b"), "1. a\n1. |\n1. b");
        // The last number there is.
        is(enter("999999999. a|"), "999999999. a\n999999999. |");
        is(enter("0. a|"), "0. a\n1. |");
    }

    #[test]
    fn tab_puts_an_item_in_the_one_above() {
        is(tab("- a\n- b|", false), "- a\n  - b|");
        is(tab("1. a\n2. é|\n3. c", false), "1. a\n   1. é|\n2. c");
        is(
            tab("1. a\n   1. x\n2. b|\n3. c", false),
            "1. a\n   1. x\n   2. b|\n2. c",
        );
        // With what is in it.
        is(
            tab("- a\n- |b\n  - c\n- d", false),
            "- a\n  - |b\n    - c\n- d",
        );
        // As deep as it can be; the first one goes one step.
        is(tab("- a\n  - b|", false), "- a\n  - b|");
        is(tab("- a|", false), "  - a|");
        is(tab("  - a|", false), "  - a|");
        is(tab("> - a\n> - b|", false), "> - a\n>   - b|");
        assert_eq!(tab("a|", false), None);
        assert_eq!(tab("|", false), None);
    }

    #[test]
    fn shift_tab_takes_an_item_out() {
        is(tab("- a\n  - b|", true), "- a\n- b|");
        is(
            tab("1. a\n   1. b\n   2. c|\n   3. d\n2. e", true),
            "1. a\n   1. b\n2. c|\n   1. d\n3. e",
        );
        is(tab("  - a|", true), "- a|");
        is(tab("\t- a|", true), "- a|");
        // It takes the sign of the list it joins.
        is(tab("1. a\n   - b|\n2. c", true), "1. a\n2. b|\n3. c");
        assert_eq!(tab("- a|", true), None);
        assert_eq!(tab("  a|", true), None);
    }

    #[test]
    fn tab_moves_all_the_items_selected() {
        is(
            tab("1. a\n2. |b\n3. c|\n4. d", false),
            "1. a\n   1. |b\n   2. c|\n2. d",
        );
        is(tab("- a\n- |b\n|- c", false), "- a\n  - |b\n|- c");
        is(tab("- a\n  - |b\n  - c|", true), "- a\n- |b\n- c|");
        // From the start of a line: the line keeps its start.
        is(tab("- a\n|- b|", false), "- a\n  |- b|");
    }

    #[test]
    fn backspace_takes_the_mark_whole() {
        let back = |text: &str| {
            let (text, range) = marked(text);
            backspace(&text, range.start).map(|edited| {
                let mut text = edited.text;
                text.insert(edited.caret, '|');
                text
            })
        };
        is(back("- a\n- |"), "- a\n|");
        is(back("  2. |é"), "|é");
        is(back("> - [ ] |a"), "> |a");
        assert_eq!(back("- a|"), None);
        assert_eq!(back("|- a"), None);
        assert_eq!(back("> |a"), None);
    }

    #[test]
    fn a_long_list_is_counted_once() {
        let items: String = (1..=5_000).map(|n| format!("{n}. a\n")).collect();
        let edited = line_break(&items, 4..4).unwrap();
        assert!(edited.text.starts_with("1. a\n2. \n3. a\n"));
        assert!(edited.text.ends_with("5001. a\n"));
    }
}
