//! Selected text of a terminal.

use std::ops::Range;

/// Between two cells. Lines are numbered since the terminal started, so that a point
/// stays on its text while more is printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub line: u64,
    /// Number of cells before it.
    pub col: u16,
}

/// What a click picks and a drag extends by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Cell,
    Word,
    Line,
}

impl Unit {
    /// From the number of clicks in a row.
    pub fn of_clicks(clicks: i32) -> Self {
        match clicks {
            2 => Self::Word,
            3.. => Self::Line,
            _ => Self::Cell,
        }
    }
}

type Span = (Point, Point);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub unit: Unit,
    /// The unit first pressed on. Stays selected whichever way the drag goes.
    from: Span,
    to: Span,
}

impl Selection {
    pub fn new(unit: Unit, from: Span) -> Self {
        Self {
            unit,
            from,
            to: from,
        }
    }

    pub fn extend(&mut self, to: Span) {
        self.to = to;
    }

    /// Start and end, or `None` when nothing is between them.
    pub fn span(&self) -> Option<Span> {
        let start = self.from.0.min(self.to.0);
        let end = self.from.1.max(self.to.1);
        (start < end).then_some((start, end))
    }

    /// The selected cells of a line of `cols` cells.
    pub fn columns(&self, line: u64, cols: u16) -> Range<u16> {
        let Some((start, end)) = self.span() else {
            return 0..0;
        };
        if line < start.line || line > end.line {
            return 0..0;
        }
        let from = if line == start.line { start.col } else { 0 };
        let to = if line == end.line { end.col } else { cols };
        from.min(cols)..to.min(cols)
    }
}

/// Paths, addresses and options are picked whole.
fn class(cell: &str) -> u8 {
    match cell.chars().next() {
        None => 0,
        Some(c) if c.is_whitespace() => 0,
        Some(c) if c.is_alphanumeric() || "_-./~:@%+#?&=".contains(c) => 1,
        Some(_) => 2,
    }
}

/// The word around a cell: cells of one kind next to each other.
pub fn word(cells: &[String], col: u16) -> Range<u16> {
    let at = usize::from(col).min(cells.len().saturating_sub(1));
    let Some(kind) = cells.get(at).map(|cell| class(cell)) else {
        return 0..0;
    };
    let start = cells[..at].iter().rev().take_while(|c| class(c) == kind);
    let end = cells[at..].iter().take_while(|c| class(c) == kind);
    (at - start.count()) as u16..(at + end.count()) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: u64, col: u16) -> Point {
        Point { line, col }
    }

    fn drag(from: Point, to: Point) -> Selection {
        let mut selection = Selection::new(Unit::Cell, (from, from));
        selection.extend((to, to));
        selection
    }

    #[test]
    fn dragging_either_way_selects_the_same() {
        let (a, b) = (at(3, 7), at(5, 2));
        assert_eq!(drag(a, b).span(), Some((a, b)));
        assert_eq!(drag(b, a).span(), Some((a, b)));
        assert_eq!(drag(a, a).span(), None);
    }

    #[test]
    fn middle_lines_are_whole() {
        let selection = drag(at(3, 7), at(5, 2));
        assert_eq!(selection.columns(2, 10), 0..0);
        assert_eq!(selection.columns(3, 10), 7..10);
        assert_eq!(selection.columns(4, 10), 0..10);
        assert_eq!(selection.columns(5, 10), 0..2);
        assert_eq!(selection.columns(6, 10), 0..0);
        // The terminal became narrower.
        assert_eq!(selection.columns(3, 5), 5..5);
        assert!(drag(at(3, 1), at(3, 1)).columns(3, 10).is_empty());
    }

    #[test]
    fn the_first_word_stays_selected() {
        let mut selection = Selection::new(Unit::Word, (at(1, 4), at(1, 8)));
        selection.extend((at(1, 0), at(1, 2)));
        assert_eq!(selection.span(), Some((at(1, 0), at(1, 8))));
        selection.extend((at(2, 0), at(2, 3)));
        assert_eq!(selection.span(), Some((at(1, 4), at(2, 3))));
    }

    fn cells(text: &str) -> Vec<String> {
        text.chars()
            .map(|c| {
                if c == ' ' {
                    String::new()
                } else {
                    c.to_string()
                }
            })
            .collect()
    }

    #[test]
    fn words_hold_paths_and_accents() {
        let line = cells("(src/é.rs:12)  ok");
        assert_eq!(word(&line, 5), 1..12);
        assert_eq!(word(&line, 0), 0..1);
        assert_eq!(word(&line, 13), 13..15);
        assert_eq!(word(&line, 16), 15..17);
        assert_eq!(word(&line, 99), 15..17);
        assert_eq!(word(&[], 0), 0..0);
    }

    #[test]
    fn clicks_choose_the_unit() {
        let units = [0, 1, 2, 3, 4].map(Unit::of_clicks);
        assert_eq!(
            units,
            [Unit::Cell, Unit::Cell, Unit::Word, Unit::Line, Unit::Line]
        );
    }
}
