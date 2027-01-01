//! The screen of a terminal: what the program printed, and what of it is in view.

use super::charset::Charset;
use super::palette::{Palette, Rgb, Style, report, resolve};
use super::paths::{Link, link_in};
use super::selection::{Point, Selection, Unit, word};
use std::num::NonZeroU16;
use vt100::{Callbacks, CursorStyle, Parser, Screen};

/// Lines kept above the screen, as on the server.
const HISTORY: usize = 5_000;

/// Rows an address goes over at most, before and after the one that is pressed.
const LINK_ROWS: u64 = 20;

/// Places a search finds at most.
const FOUND: usize = 5_000;

/// The columns that `text` covers in a row of cells, without regard to case. The second
/// half of a wide character is an empty cell.
fn occurrences<'a>(cells: impl Iterator<Item = &'a str>, text: &str) -> Vec<(u16, u16)> {
    let folded = |c: char| c.to_lowercase();
    let wanted: Vec<char> = text.chars().flat_map(folded).collect();
    let mut letters: Vec<(char, u16)> = Vec::new();
    let mut end = 0;
    for (col, cell) in (0u16..).zip(cells) {
        letters.extend(cell.chars().flat_map(folded).map(|c| (c, col)));
        end = col + 1;
    }
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut at = 0;
    while at + wanted.len() <= letters.len() {
        let here = &letters[at..at + wanted.len()];
        if here.iter().map(|(c, _)| c).eq(&wanted) {
            // Up to the next character, which skips the second half of a wide one.
            let after = letters.get(at + wanted.len()).map_or(end, |(_, col)| *col);
            found.push((here[0].1, after.max(here[0].1 + 1)));
            at += wanted.len();
        } else {
            at += 1;
        }
    }
    found
}

/// Answers the questions programs ask their terminal.
#[derive(Debug, Default)]
struct Host {
    answers: Vec<u8>,
    /// Lines that left the history for good.
    lost: u64,
    text: Rgb,
    background: Rgb,
}

impl Host {
    fn answer(&mut self, text: &str) {
        self.answers.extend_from_slice(text.as_bytes());
    }
}

impl Callbacks for Host {
    fn on_scroll(&mut self, _: vt100::capture::RowContents<'_>, alternate_screen: bool) {
        if !alternate_screen {
            self.lost += 1;
        }
    }

    fn unhandled_csi(
        &mut self,
        screen: &mut Screen,
        first: Option<u8>,
        second: Option<u8>,
        params: &[&[u16]],
        end: char,
    ) {
        let param = params.first().and_then(|p| p.first()).copied().unwrap_or(0);
        match (first, second, end, param) {
            (None, None, 'n', 5) => self.answer("\x1b[0n"),
            (None, None, 'n', 6) => {
                let (row, col) = screen.cursor_position();
                // The cursor may wait behind the last column.
                let col = col.min(screen.size().1.get() - 1);
                self.answer(&format!("\x1b[{};{}R", row + 1, col + 1));
            }
            // A VT220 with colours.
            (None, None, 'c', 0) => self.answer("\x1b[?62;22c"),
            (Some(b'>'), None, 'c', 0) => self.answer("\x1b[>0;10;1c"),
            // Asks whether a mode is known: none beyond those the emulator handles.
            (Some(b'?'), Some(b'$'), 'p', mode) => self.answer(&format!("\x1b[?{mode};0$y")),
            _ => {}
        }
    }

    fn unhandled_osc(&mut self, _: &mut Screen, params: &[&[u8]]) {
        let (number, colour) = match params {
            [b"10", b"?"] => (10, self.text),
            [b"11", b"?"] => (11, self.background),
            _ => return,
        };
        self.answer(&format!("\x1b]{number};{}\x1b\\", report(colour)));
    }
}

/// One cell ready to paint.
#[derive(Clone, Debug, PartialEq)]
pub struct Painted {
    pub col: u16,
    /// 2 for a wide character.
    pub width: u16,
    pub text: String,
    pub colour: Rgb,
    pub background: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    /// The terminal does not have the focus.
    Hollow,
    Bar,
    Underline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub col: u16,
    pub width: u16,
    pub shape: CursorShape,
}

/// A row on screen. Equal pictures look the same, so only the others are painted again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowPicture {
    /// Without the cells that show nothing.
    pub cells: Vec<Painted>,
    pub cursor: Option<Cursor>,
}

pub struct Emulator {
    parser: Parser<Host>,
    charset: Charset,
    pub selection: Option<Selection>,
}

fn size(cols: u16, rows: u16) -> (NonZeroU16, NonZeroU16) {
    let at_least_one = |n: u16| NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN);
    (at_least_one(rows), at_least_one(cols))
}

fn fresh(cols: u16, rows: u16) -> Parser<Host> {
    let (rows, cols) = size(cols, rows);
    Parser::new_with_callbacks(rows, cols, HISTORY, Host::default())
}

impl Emulator {
    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            parser: fresh(cols, rows),
            charset: Charset::default(),
            selection: None,
        }
    }

    pub fn screen(&self) -> &Screen {
        self.parser.screen()
    }

    /// Columns and rows.
    pub fn size(&self) -> (u16, u16) {
        let (rows, cols) = self.screen().size();
        (cols.get(), rows.get())
    }

    /// Starts over with everything printed so far.
    pub fn replay(&mut self, cols: u16, rows: u16, bytes: &[u8], palette: &Palette) {
        *self = Self::new(cols, rows);
        self.set_colours(palette);
        self.print(bytes);
    }

    /// The colours to name when a program asks.
    pub fn set_colours(&mut self, palette: &Palette) {
        let host = self.parser.callbacks_mut();
        (host.text, host.background) = (palette.text, palette.background);
    }

    pub fn print(&mut self, bytes: &[u8]) {
        let alternate = self.screen().alternate_screen();
        let bytes = self.charset.translate(bytes);
        self.parser.process(&bytes);
        if self.screen().alternate_screen() != alternate {
            self.selection = None;
        }
    }

    /// What to send back to the program since the last call.
    pub fn take_answers(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.parser.callbacks_mut().answers)
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        if (cols, rows) != self.size() {
            let (rows, cols) = size(cols, rows);
            self.parser.set_size(rows, cols);
            self.selection = None;
        }
    }

    /// Lines above the first one in view, and how many are kept above the screen.
    pub fn scrolled(&self) -> (usize, usize) {
        let kept = self.screen().scrollback_len();
        (kept - self.screen().scrollback().min(kept), kept)
    }

    /// Moves the view up (negative) or down.
    pub fn scroll(&mut self, rows: isize) {
        let now = self.screen().scrollback();
        self.parser
            .screen_mut()
            .set_scrollback(now.saturating_add_signed(rows.saturating_neg()));
    }

    pub fn scroll_to_end(&mut self) {
        self.parser.screen_mut().set_scrollback(0);
    }

    /// Number of the first line of the screen itself.
    fn screen_line(&self) -> u64 {
        self.parser.callbacks().lost + self.screen().scrollback_len() as u64
    }

    /// Number of the line in a row of the view.
    pub fn line_at(&self, row: u16) -> u64 {
        self.screen_line() - self.screen().scrollback() as u64 + u64::from(row)
    }

    /// The link written at a place of the view, also when it goes over several rows. Files
    /// are links when the `root` of the workspace is given.
    pub fn link_at(&mut self, row: u16, col: u16, root: Option<&str>) -> Option<Link> {
        let line = self.line_at(row);
        let mut first = line;
        while line - first < LINK_ROWS && first > 0 && self.goes_on(first - 1) {
            first -= 1;
        }
        let mut text = String::new();
        // Where the place is in the text.
        let mut at = None;
        for next in first..=line + LINK_ROWS {
            for (index, cell) in self.cells(next).into_iter().enumerate() {
                if next == line && index == usize::from(col) {
                    at = Some(text.len());
                }
                text.push_str(if cell.is_empty() { " " } else { &cell });
            }
            if !self.goes_on(next) {
                break;
            }
        }
        link_in(&text, at?, root)
    }

    /// Whether a line had no room and goes on in the next one.
    fn goes_on(&mut self, line: u64) -> bool {
        self.with_line(line, |screen, row| screen.row_wrapped(row))
            .unwrap_or(false)
    }

    /// Runs `read` with the line in view, and its row. `None` when it is no longer kept.
    fn with_line<T>(&mut self, line: u64, read: impl FnOnce(&Screen, u16) -> T) -> Option<T> {
        let (first, screen) = (self.parser.callbacks().lost, self.screen_line());
        if line < first || line >= screen + u64::from(self.size().1) {
            return None;
        }
        let before = self.screen().scrollback();
        let above = screen.saturating_sub(line) as usize;
        self.parser.screen_mut().set_scrollback(above);
        let row = line.saturating_sub(screen) as u16;
        let value = read(self.parser.screen(), row);
        self.parser.screen_mut().set_scrollback(before);
        Some(value)
    }

    fn cells(&mut self, line: u64) -> Vec<String> {
        let cols = self.size().0;
        let read = |screen: &Screen, row| {
            let mut cells: Vec<String> = Vec::with_capacity(usize::from(cols));
            for col in 0..cols {
                let cell = screen.cell(row, col);
                let second_half = cell.is_some_and(vt100::Cell::is_wide_continuation);
                cells.push(match cell {
                    // Belongs to the same word as the first half.
                    Some(_) if second_half => cells.last().cloned().unwrap_or_default(),
                    Some(cell) => cell.contents().to_owned(),
                    None => String::new(),
                });
            }
            cells
        };
        self.with_line(line, read).unwrap_or_default()
    }

    /// What `unit` covers at a cell. `boundary` is the closest gap between two cells.
    fn unit_at(&mut self, unit: Unit, line: u64, col: u16, boundary: u16) -> (Point, Point) {
        let cols = self.size().0;
        let columns = match unit {
            Unit::Cell => boundary..boundary,
            Unit::Word => word(&self.cells(line), col),
            Unit::Line => 0..cols,
        };
        let point = |col| Point { line, col };
        (point(columns.start), point(columns.end))
    }

    pub fn select(&mut self, unit: Unit, line: u64, col: u16, boundary: u16) {
        let from = self.unit_at(unit, line, col, boundary);
        self.selection = Some(Selection::new(unit, from));
    }

    pub fn extend_selection(&mut self, line: u64, col: u16, boundary: u16) {
        if let Some(mut selection) = self.selection {
            let to = self.unit_at(selection.unit, line, col, boundary);
            selection.extend(to);
            self.selection = Some(selection);
        }
    }

    pub fn select_all(&mut self) {
        let (cols, rows) = self.size();
        let start = Point {
            line: self.parser.callbacks().lost,
            col: 0,
        };
        let end = Point {
            line: self.screen_line() + u64::from(rows) - 1,
            col: cols,
        };
        self.selection = Some(Selection::new(Unit::Line, (start, end)));
    }

    /// The selected text. Lines the terminal wrapped are joined again.
    pub fn selected_text(&mut self) -> Option<String> {
        let selection = self.selection?;
        let (start, end) = selection.span()?;
        let cols = self.size().0;
        let mut text = String::new();
        let first = start.line.max(self.parser.callbacks().lost);
        for line in first..=end.line {
            let columns = selection.columns(line, cols);
            let read = self.with_line(line, |screen, row| {
                let mut part = String::new();
                for col in columns.clone() {
                    match screen.cell(row, col) {
                        Some(cell) if cell.is_wide_continuation() => {}
                        Some(cell) if cell.has_contents() => part.push_str(cell.contents()),
                        _ => part.push(' '),
                    }
                }
                (part, columns.end == cols && screen.row_wrapped(row))
            });
            let Some((part, wrapped)) = read else { break };
            if wrapped {
                text.push_str(&part);
            } else {
                text.push_str(part.trim_end_matches(' '));
                if line < end.line {
                    text.push('\n');
                }
            }
        }
        // Below the prompt of a fresh screen there is nothing but empty rows.
        let text = text.trim_end_matches('\n');
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// Where a text is, whatever its case, from the oldest line kept to the last.
    pub fn find(&mut self, text: &str) -> Vec<(Point, Point)> {
        let (cols, rows) = self.size();
        let first = self.parser.callbacks().lost;
        let mut found = Vec::new();
        for line in first..self.screen_line() + u64::from(rows) {
            let cells = self.with_line(line, |screen, row| {
                let cell = |col| match screen.cell(row, col) {
                    Some(cell) if cell.is_wide_continuation() => "",
                    Some(cell) if cell.has_contents() => cell.contents(),
                    _ => " ",
                };
                occurrences((0..cols).map(cell), text)
            });
            let point = |col| Point { line, col };
            let columns = cells.unwrap_or_default().into_iter();
            found.extend(columns.map(|(start, end)| (point(start), point(end))));
            if found.len() >= FOUND {
                found.truncate(FOUND);
                break;
            }
        }
        found
    }

    /// Selects a place that [`Emulator::find`] gave, and brings it in view.
    pub fn reveal(&mut self, place: (Point, Point)) {
        self.selection = Some(Selection::new(Unit::Cell, place));
        let rows = u64::from(self.size().1);
        let first = self.line_at(0);
        if (first..first + rows).contains(&place.0.line) {
            return;
        }
        // In the middle of the view, as far as there is something above and below.
        let above = self.screen_line() + rows / 2;
        let above = above.saturating_sub(place.0.line) as usize;
        self.parser.screen_mut().set_scrollback(above);
    }

    /// Every row in view.
    pub fn picture(&self, palette: &Palette, focused: bool, show_cursor: bool) -> Vec<RowPicture> {
        let (cols, rows) = self.size();
        let cursor = (show_cursor && !self.screen().hide_cursor())
            .then(|| self.cursor(focused))
            .flatten();
        (0..rows)
            .map(|row| RowPicture {
                cells: self.painted(row, cols, palette),
                cursor: cursor
                    .filter(|(at, _)| *at == row)
                    .map(|(_, cursor)| cursor),
            })
            .collect()
    }

    fn painted(&self, row: u16, cols: u16, palette: &Palette) -> Vec<Painted> {
        let screen = self.screen();
        let selected = self
            .selection
            .map_or(0..0, |selection| selection.columns(self.line_at(row), cols));
        let mut painted = Vec::new();
        for col in 0..cols {
            let Some(cell) = screen.cell(row, col).filter(|c| !c.is_wide_continuation()) else {
                continue;
            };
            let width = if cell.is_wide() { 2 } else { 1 };
            let mut style = Style {
                text: cell.fgcolor(),
                background: cell.bgcolor(),
                bold: cell.bold(),
                dim: cell.dim(),
                inverse: cell.inverse(),
            };
            if selected.contains(&col) {
                let (r, g, b) = palette.selection;
                style.background = vt100::Color::Rgb(r, g, b);
                style.inverse = false;
            }
            let (colour, background) = resolve(style, palette);
            let text = cell.contents().trim_end();
            if text.is_empty() && background.is_none() && !cell.underline() {
                continue;
            }
            painted.push(Painted {
                col,
                width,
                text: text.to_owned(),
                colour,
                background,
                bold: cell.bold(),
                italic: cell.italic(),
                underline: cell.underline(),
            });
        }
        painted
    }

    /// The cursor and its row in the view, unless it is scrolled out.
    fn cursor(&self, focused: bool) -> Option<(u16, Cursor)> {
        let screen = self.screen();
        let (cols, rows) = self.size();
        let (row, col) = screen.cursor_position();
        let row = usize::from(row) + screen.scrollback();
        let row = u16::try_from(row).ok().filter(|row| *row < rows)?;
        let col = col.min(cols - 1);
        let wide = screen.cell(row, col).is_some_and(vt100::Cell::is_wide);
        let shape = match screen.cursor_style() {
            _ if !focused => CursorShape::Hollow,
            CursorStyle::BlinkVerticalBar | CursorStyle::SteadyVerticalBar => CursorShape::Bar,
            CursorStyle::BlinkUnderline | CursorStyle::SteadyUnderline => CursorShape::Underline,
            _ => CursorShape::Block,
        };
        let cursor = Cursor {
            col,
            width: if wide { 2 } else { 1 },
            shape,
        };
        Some((row, cursor))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        Palette {
            named: [(180, 180, 180); 16],
            text: (230, 230, 230),
            background: (10, 10, 10),
            cursor: (230, 230, 230),
            selection: (40, 60, 60),
        }
    }

    fn printed(cols: u16, rows: u16, text: &str) -> Emulator {
        let mut emulator = Emulator::new(cols, rows);
        emulator.print(text.as_bytes());
        emulator
    }

    fn drag(emulator: &mut Emulator, from: (u64, u16), to: (u64, u16)) -> Option<String> {
        emulator.select(Unit::Cell, from.0, from.1, from.1);
        emulator.extend_selection(to.0, to.1, to.1);
        emulator.selected_text()
    }

    #[test]
    fn an_address_is_found_under_the_pointer() {
        fn url(emulator: &mut Emulator, row: u16, col: u16) -> Option<String> {
            match emulator.link_at(row, col, None)? {
                Link::Url(url) => Some(url),
                Link::File(_) => None,
            }
        }
        let mut one = printed(60, 3, "  Local: http://localhost:5173/ ready\r\nsrc/a.rs:1");
        assert_eq!(
            url(&mut one, 0, 9).as_deref(),
            Some("http://localhost:5173/")
        );
        assert_eq!(
            url(&mut one, 0, 30).as_deref(),
            Some("http://localhost:5173/")
        );
        assert_eq!(url(&mut one, 0, 8), None);
        assert_eq!(url(&mut one, 0, 31), None);
        assert_eq!(url(&mut one, 0, 59), None);
        assert_eq!(url(&mut one, 1, 2), None);
        assert_eq!(url(&mut one, 2, 0), None);
        // Broken over rows, pressed on any of them, with letters of more than one byte before.
        let mut long = printed(10, 6, "é日 http://localhost:5173/abc end");
        for (row, col) in [(0, 4), (1, 0), (1, 9), (2, 8)] {
            let link = url(&mut long, row, col);
            assert_eq!(
                link.as_deref(),
                Some("http://localhost:5173/abc"),
                "{row} {col}"
            );
        }
        assert_eq!(url(&mut long, 0, 0), None);
        assert_eq!(url(&mut long, 3, 0), None);
        // A line that ends at the border is not one with the next.
        let mut full = printed(10, 3, "http://a.b\r\nc.d");
        assert_eq!(url(&mut full, 0, 0).as_deref(), Some("http://a.b"));
    }

    #[test]
    fn a_file_is_found_over_rows_and_up_to_the_last_column() {
        let file = |line| {
            Some(Link::File(crate::thread::markdown::links::FileRef {
                path: "src/é.rs".into(),
                line,
            }))
        };
        // Ten columns: the path starts after two wide characters and wraps.
        let mut terminal = printed(10, 4, "日本 src/é.rs:12:5,");
        for (row, col) in [(0, 5), (0, 9), (1, 0), (1, 7)] {
            let found = terminal.link_at(row, col, Some("/w"));
            assert_eq!(found, file(Some(12)), "{row} {col}");
        }
        assert_eq!(terminal.link_at(0, 0, Some("/w")), None);
        assert_eq!(terminal.link_at(1, 9, Some("/w")), None);
        let mut exact = printed(10, 2, "  src/é.rs");
        assert_eq!(exact.link_at(0, 9, Some("/w")), file(None));
    }

    #[test]
    fn a_text_is_found_whatever_its_case() {
        let found = |cells: &str, text| {
            let cells: Vec<String> = cells.chars().map(|c| c.to_string()).collect();
            occurrences(cells.iter().map(String::as_str), text)
        };
        assert_eq!(found("an Error, errors", "error"), [(3, 8), (10, 15)]);
        assert_eq!(found("aaaa", "aa"), [(0, 2), (2, 4)]);
        assert_eq!(found("été", "É"), [(0, 1), (2, 3)]);
        assert_eq!(found("abc", "abc"), [(0, 3)]);
        assert_eq!(found("abc", "abcd"), []);
        assert_eq!(found("abc", ""), []);
        assert_eq!(found("", "a"), []);
        // A wide character covers two cells, the second one empty.
        let wide = ["日", "", "本", "", " "];
        assert_eq!(occurrences(wide.into_iter(), "日"), [(0, 2)]);
        assert_eq!(occurrences(wide.into_iter(), "本"), [(2, 4)]);
        assert_eq!(occurrences(wide[..4].iter().copied(), "本"), [(2, 4)]);
    }

    #[test]
    fn a_match_far_above_comes_in_view() {
        let lines: String = (0..50).map(|n| format!("line {n}\r\n")).collect();
        let mut emulator = printed(20, 10, &lines);
        let places = emulator.find("line 4");
        assert_eq!(places.len(), 11);
        emulator.reveal(places[0]);
        assert_eq!(emulator.selected_text().as_deref(), Some("line 4"));
        let first = emulator.line_at(0);
        assert!((first..first + 10).contains(&4));
        // Already in view: nothing moves.
        emulator.scroll_to_end();
        let end = emulator.line_at(0);
        emulator.reveal(places[10]);
        assert_eq!(emulator.line_at(0), end);
    }

    #[test]
    fn programs_get_answers_once() {
        let mut emulator = printed(80, 24, "ab\x1b[6n\x1b[c\x1b[5n\x1b[?2026$p");
        let answers = String::from_utf8(emulator.take_answers()).unwrap();
        assert_eq!(answers, "\x1b[1;3R\x1b[?62;22c\x1b[0n\x1b[?2026;0$y");
        assert!(emulator.take_answers().is_empty());
    }

    #[test]
    fn the_background_colour_is_told() {
        let mut emulator = Emulator::new(80, 24);
        emulator.set_colours(&palette());
        emulator.print(b"\x1b]11;?\x1b\\");
        assert_eq!(emulator.take_answers(), b"\x1b]11;rgb:0a0a/0a0a/0a0a\x1b\\");
    }

    #[test]
    fn a_cursor_behind_the_last_column_is_reported_on_it() {
        let mut emulator = printed(3, 2, "abc\x1b[6n");
        assert_eq!(emulator.take_answers(), b"\x1b[1;3R");
        assert_eq!(emulator.cursor(true).unwrap().1.col, 2);
    }

    #[test]
    fn selections_join_wrapped_lines_and_drop_padding() {
        let mut emulator = printed(5, 4, "abcdefg\r\nx\r\n");
        assert_eq!(
            drag(&mut emulator, (0, 1), (2, 5)).as_deref(),
            Some("bcdefg\nx")
        );
        assert_eq!(
            drag(&mut emulator, (2, 5), (0, 1)).as_deref(),
            Some("bcdefg\nx")
        );
        assert_eq!(drag(&mut emulator, (0, 2), (0, 2)), None);
        assert_eq!(drag(&mut emulator, (3, 0), (3, 5)), None);
    }

    #[test]
    fn wide_characters_are_copied_and_painted_once() {
        let mut emulator = printed(10, 2, "a漢🦀b e\u{301}");
        assert_eq!(
            drag(&mut emulator, (0, 0), (0, 10)).as_deref(),
            Some("a漢🦀b e\u{301}")
        );
        emulator.selection = None;
        let row = emulator.picture(&palette(), true, false).remove(0);
        let cells: Vec<_> = row
            .cells
            .iter()
            .map(|cell| (cell.col, cell.width, cell.text.as_str()))
            .collect();
        let expected = [
            (0, 1, "a"),
            (1, 2, "漢"),
            (3, 2, "🦀"),
            (5, 1, "b"),
            (7, 1, "e\u{301}"),
        ];
        assert_eq!(cells, expected);
        emulator.select(Unit::Word, 0, 2, 2);
        assert_eq!(emulator.selected_text().as_deref(), Some("a漢"));
    }

    #[test]
    fn the_selection_stays_on_its_text_while_more_is_printed() {
        let mut emulator = printed(10, 2, "one\r\ntwo\r\n");
        emulator.select(Unit::Word, 1, 0, 0);
        assert_eq!(emulator.selected_text().as_deref(), Some("two"));
        for _ in 0..HISTORY - 10 {
            emulator.print(b"more\r\n");
        }
        assert_eq!(emulator.selected_text().as_deref(), Some("two"));
        // Pushed out of the history, it is gone, and nothing else takes its place.
        for _ in 0..20 {
            emulator.print(b"more\r\n");
        }
        assert_eq!(emulator.selected_text(), None);
    }

    #[test]
    fn everything_can_be_selected() {
        let mut emulator = printed(10, 2, "1\r\n2\r\n3\r\n4");
        emulator.select_all();
        assert_eq!(emulator.selected_text().as_deref(), Some("1\n2\n3\n4"));
        assert_eq!(emulator.screen().scrollback(), 0);
        let mut empty = Emulator::new(10, 2);
        empty.select_all();
        assert_eq!(empty.selected_text(), None);
    }

    #[test]
    fn scrolling_stops_at_both_ends_and_moves_the_cursor_out() {
        let mut emulator = printed(10, 2, "1\r\n2\r\n3\r\n4");
        assert_eq!(emulator.scrolled(), (2, 2));
        emulator.scroll(-1);
        assert_eq!((emulator.scrolled(), emulator.line_at(0)), ((1, 2), 1));
        assert_eq!(emulator.cursor(true), None);
        emulator.scroll(-100);
        assert_eq!(emulator.line_at(0), 0);
        emulator.scroll(isize::MAX);
        assert_eq!(emulator.screen().scrollback(), 0);
        emulator.scroll(isize::MIN);
        assert_eq!(emulator.scrolled(), (0, 2));
    }

    #[test]
    fn selected_cells_change_their_background() {
        let mut emulator = printed(4, 1, "ab");
        emulator.select(Unit::Line, 0, 0, 0);
        let row = emulator.picture(&palette(), false, true).remove(0);
        assert_eq!(row.cells.len(), 4);
        assert!(row.cells.iter().all(|c| c.background == Some((40, 60, 60))));
        assert_eq!(row.cursor.unwrap().shape, CursorShape::Hollow);
    }

    #[test]
    fn styles_reach_the_picture() {
        let emulator = printed(
            9,
            1,
            "\x1b[1ma\x1b[0;3mb\x1b[0;4mc \x1b[0m \x1b[7m \x1b[0m\x1b[38;2;200;1;2mr",
        );
        let row = emulator.picture(&palette(), true, true).remove(0);
        assert!(row.cells[0].bold && row.cells[1].italic && row.cells[2].underline);
        // An underlined and an inverted space show, a plain one does not.
        let cols: Vec<u16> = row.cells.iter().map(|cell| cell.col).collect();
        assert_eq!(cols, [0, 1, 2, 3, 5, 6]);
        assert_eq!(row.cells[4].background, Some((230, 230, 230)));
        assert_eq!(row.cursor.unwrap().shape, CursorShape::Block);
    }

    #[test]
    fn replaying_starts_over() {
        let mut emulator = printed(10, 2, "old\x1b[?1049h\x1b(0");
        emulator.replay(20, 3, b"new q", &palette());
        assert_eq!(emulator.size(), (20, 3));
        assert_eq!(emulator.screen().contents(), "new q");
        assert!(!emulator.screen().alternate_screen());
    }

    #[test]
    fn odd_sizes_and_changes_of_size_are_survived() {
        let mut emulator = Emulator::new(0, 0);
        assert_eq!(emulator.size(), (1, 1));
        for text in ["漢", "\x1b[?1049h漢", "a\r\nb\r\nc"] {
            emulator.print(text.as_bytes());
            for (cols, rows) in [(1, 1), (200, 60), (2, 1), (1, 50), (80, 24)] {
                emulator.resize(cols, rows);
                emulator.picture(&palette(), true, true);
                emulator.select_all();
                emulator.selected_text();
            }
        }
    }

    #[test]
    fn output_may_be_cut_inside_a_character() {
        let mut emulator = Emulator::new(10, 1);
        for byte in "é🦀\x1b[1mx".bytes() {
            emulator.print(&[byte]);
        }
        assert_eq!(emulator.screen().contents(), "é🦀x");
    }
}
