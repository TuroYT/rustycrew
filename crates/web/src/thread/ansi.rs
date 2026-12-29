//! What a command printed, with its colours.

use leptos::prelude::*;

/// Colour of a run of output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    /// One of the 16 colours a theme defines.
    Theme(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<Colour>,
    pub bg: Option<Colour>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub inverse: bool,
}

/// Widest line kept. Progress bars that move the cursor stay far below.
const WIDEST: usize = 20_000;

/// Splits output into runs of one style. Carriage returns and backspaces overwrite, as
/// on a terminal; every other control sequence is dropped.
pub fn runs(text: &str) -> Vec<(Style, String)> {
    let mut screen = Screen::default();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => screen.escape(&mut chars),
            '\n' => screen.new_line(),
            '\r' => screen.column = 0,
            '\u{8}' => screen.column = screen.column.saturating_sub(1),
            '\t' => screen.write(c),
            c if c.is_control() => {}
            c => screen.write(c),
        }
    }
    screen.flush();
    screen.out
}

#[derive(Default)]
struct Screen {
    out: Vec<(Style, String)>,
    line: Vec<(Style, char)>,
    column: usize,
    style: Style,
}

impl Screen {
    fn write(&mut self, c: char) {
        let cell = (self.style, c);
        if let Some(old) = self.line.get_mut(self.column) {
            *old = cell;
        } else if self.line.len() < WIDEST {
            self.line.push(cell);
        } else {
            return;
        }
        self.column += 1;
    }

    fn flush(&mut self) {
        for (style, c) in self.line.drain(..) {
            match self.out.last_mut() {
                Some((last, run)) if *last == style => run.push(c),
                _ => self.out.push((style, c.into())),
            }
        }
        self.column = 0;
    }

    fn new_line(&mut self) {
        self.flush();
        match self.out.last_mut() {
            Some((_, run)) => run.push('\n'),
            None => self.out.push((Style::default(), "\n".into())),
        }
    }

    fn escape(&mut self, chars: &mut std::iter::Peekable<std::str::Chars>) {
        match chars.next() {
            Some('[') => {
                let mut parameters = String::new();
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        return self.control(c, &parameters);
                    }
                    parameters.push(c);
                }
            }
            // A title or a link: up to a bell or `ESC \`.
            Some(']' | 'P' | '_' | '^') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        return;
                    }
                    if c == '\u{1b}' {
                        chars.next_if_eq(&'\\');
                        return;
                    }
                }
            }
            Some('(' | ')' | '#' | '%') => {
                chars.next();
            }
            _ => {}
        }
    }

    fn control(&mut self, kind: char, parameters: &str) {
        match kind {
            'm' => self.graphics(parameters),
            'K' => match parameters {
                "" | "0" => self.line.truncate(self.column),
                "2" => {
                    self.line.clear();
                    self.column = 0;
                }
                _ => {}
            },
            'G' => {
                let column = parameters.parse().unwrap_or(1_usize).saturating_sub(1);
                self.column = column.min(self.line.len());
            }
            _ => {}
        }
    }

    fn graphics(&mut self, parameters: &str) {
        let mut codes = parameters.split([';', ':']).map(|code| {
            if code.is_empty() {
                Some(0)
            } else {
                code.parse::<u8>().ok()
            }
        });
        while let Some(code) = codes.next() {
            let style = &mut self.style;
            match code {
                Some(0) => *style = Style::default(),
                Some(1) => style.bold = true,
                Some(2) => style.dim = true,
                Some(3) => style.italic = true,
                Some(4) => style.underline = true,
                Some(7) => style.inverse = true,
                Some(9) => style.strike = true,
                Some(22) => (style.bold, style.dim) = (false, false),
                Some(23) => style.italic = false,
                Some(24) => style.underline = false,
                Some(27) => style.inverse = false,
                Some(29) => style.strike = false,
                Some(code @ 30..=37) => style.fg = Some(Colour::Theme(code - 30)),
                Some(38) => style.fg = extended(&mut codes).or(style.fg),
                Some(39) => style.fg = None,
                Some(code @ 40..=47) => style.bg = Some(Colour::Theme(code - 40)),
                Some(48) => style.bg = extended(&mut codes).or(style.bg),
                Some(49) => style.bg = None,
                Some(code @ 90..=97) => style.fg = Some(Colour::Theme(code - 82)),
                Some(code @ 100..=107) => style.bg = Some(Colour::Theme(code - 92)),
                _ => {}
            }
        }
    }
}

/// The colour after a 38 or a 48.
fn extended(codes: &mut impl Iterator<Item = Option<u8>>) -> Option<Colour> {
    match codes.next()?? {
        5 => Some(indexed(codes.next()??)),
        2 => Some(Colour::Rgb(codes.next()??, codes.next()??, codes.next()??)),
        _ => None,
    }
}

/// The 256-colour palette: 16 of the theme, a 6 by 6 by 6 cube, 24 greys.
fn indexed(index: u8) -> Colour {
    match index {
        0..=15 => Colour::Theme(index),
        16..=231 => {
            let index = index - 16;
            let part = |value: u8| if value == 0 { 0 } else { 55 + value * 40 };
            Colour::Rgb(part(index / 36), part(index / 6 % 6), part(index % 6))
        }
        232..=255 => {
            let grey = 8 + (index - 232) * 10;
            Colour::Rgb(grey, grey, grey)
        }
    }
}

/// The last `lines` lines, without the empty end. The second value says whether
/// something was left out.
pub fn tail(text: &str, lines: usize) -> (&str, bool) {
    let text = text.trim_end();
    match text.rmatch_indices('\n').nth(lines.saturating_sub(1)) {
        Some((at, _)) => (&text[at + 1..], true),
        None => (text, false),
    }
}

/// The first `lines` lines, and whether something was left out.
pub fn head(text: &str, lines: usize) -> (&str, bool) {
    let text = text.trim_end();
    match text.match_indices('\n').nth(lines.saturating_sub(1)) {
        Some((at, _)) => (&text[..at], true),
        None => (text, false),
    }
}

/// How a run looks. The 16 colours of a theme become the ones of this page, which read
/// well on its surfaces; the others are pulled towards the text for the same reason.
fn css(style: Style) -> String {
    let (fg, bg) = if style.inverse {
        (style.bg, Some(style.fg.unwrap_or(Colour::Theme(7))))
    } else {
        (style.fg, style.bg)
    };
    let name = |colour| match colour {
        Colour::Theme(index) => match index % 8 {
            1 => "var(--destructive-foreground)".to_owned(),
            2 => "var(--success-foreground)".to_owned(),
            3 => "var(--syntax-number)".to_owned(),
            4 => "var(--syntax-function)".to_owned(),
            5 => "var(--syntax-keyword)".to_owned(),
            6 => "var(--syntax-type)".to_owned(),
            _ if index == 15 => "var(--foreground)".to_owned(),
            _ => "var(--muted-foreground)".to_owned(),
        },
        Colour::Rgb(r, g, b) => {
            // A CSS colour, not translated.
            format!("color-mix(in srgb, rgb({r} {g} {b}) 45%, var(--foreground))")
        }
    };
    let mut out = String::new();
    let mut add = |rule: &str| {
        out.push_str(rule);
        out.push(';');
    };
    if let Some(fg) = fg {
        add(&format!("color:{}", name(fg)));
    } else if style.dim {
        add("color:var(--muted-foreground)");
    }
    if let Some(bg) = bg {
        add(&format!(
            "background:color-mix(in srgb, {} 14%, transparent)",
            name(bg)
        ));
    }
    if style.bold {
        add("font-weight:700");
    }
    if style.italic {
        add("font-style:italic");
    }
    match (style.underline, style.strike) {
        (true, true) => add("text-decoration:underline line-through"),
        (true, false) => add("text-decoration:underline"),
        (false, true) => add("text-decoration:line-through"),
        (false, false) => {}
    }
    out
}

/// Output as elements, for a `<pre>`.
pub fn view(text: &str) -> AnyView {
    runs(text)
        .into_iter()
        .map(|(style, run)| match css(style) {
            plain if plain.is_empty() => run.into_any(),
            css => view! { <span style=css>{run}</span> }.into_any(),
        })
        .collect_view()
        .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> String {
        runs(text).into_iter().map(|(_, run)| run).collect()
    }

    fn fg(colour: Colour) -> Style {
        Style {
            fg: Some(colour),
            ..Style::default()
        }
    }

    #[test]
    fn colours_split_the_text() {
        assert_eq!(
            runs("a\x1b[32mé\x1b[1m🦀\x1b[0m\nb"),
            [
                (Style::default(), "a".into()),
                (fg(Colour::Theme(2)), "é".into()),
                (
                    Style {
                        bold: true,
                        ..fg(Colour::Theme(2))
                    },
                    "🦀\n".into()
                ),
                (Style::default(), "b".into()),
            ]
        );
    }

    #[test]
    fn every_form_of_colour_is_read() {
        for (codes, expected) in [
            ("91", Colour::Theme(9)),
            ("38;5;9", Colour::Theme(9)),
            ("38;5;16", Colour::Rgb(0, 0, 0)),
            ("38;5;231", Colour::Rgb(255, 255, 255)),
            ("38;5;232", Colour::Rgb(8, 8, 8)),
            ("38;5;255", Colour::Rgb(238, 238, 238)),
            ("38;2;1;2;3", Colour::Rgb(1, 2, 3)),
            ("1;22;38:2:1:2:3", Colour::Rgb(1, 2, 3)),
        ] {
            assert_eq!(
                runs(&format!("\x1b[{codes}mx")),
                [(fg(expected), "x".into())],
                "{codes}"
            );
        }
        for codes in ["38;5", "38;2;1;2", "38", "999", ";", "38;5;999", "38;9;1"] {
            assert_eq!(plain(&format!("\x1b[{codes}mx")), "x", "{codes}");
        }
        assert_eq!(runs("\x1b[31;49;39mx"), [(Style::default(), "x".into())]);
    }

    #[test]
    fn the_cursor_overwrites() {
        assert_eq!(plain("10%\r20%\r100%\n"), "100%\n");
        assert_eq!(plain("été\rab"), "abé");
        assert_eq!(plain("été\r\x1b[Kab"), "ab");
        assert_eq!(plain("abc\x1b[2Kd"), "d");
        assert_eq!(plain("abc\x08\x08d"), "adc");
        assert_eq!(plain("\x08\x08a\r\nb"), "a\nb");
        assert_eq!(plain("abc\x1b[2Gx\x1b[99Gy"), "axcy");
    }

    #[test]
    fn other_sequences_disappear() {
        assert_eq!(
            plain("\x1b]0;title\x07a\x1b]8;;http://x\x1b\\b\x1b(Bc\x1b[2Jd\x1b[?25l"),
            "abcd"
        );
        for cut in [
            "\x1b",
            "\x1b[",
            "\x1b[3",
            "\x1b]0;x",
            "\x1b]0;x\x1b",
            "\x1b(",
        ] {
            assert_eq!(plain(&format!("a{cut}")), "a", "{cut:?}");
        }
        assert_eq!(plain(""), "");
        assert_eq!(plain("\n\n"), "\n\n");
        assert_eq!(plain("\0\u{7}a\u{9b}"), "a");
    }

    #[test]
    fn endless_lines_are_bounded() {
        let long = "é".repeat(WIDEST + 5);
        assert_eq!(plain(&long).chars().count(), WIDEST);
        assert_eq!(plain(&format!("{long}\nb")).lines().last(), Some("b"));
    }

    #[test]
    fn tails_start_at_a_line() {
        assert_eq!(tail("a\né\nc\n\n", 2), ("é\nc", true));
        assert_eq!(tail("a\nb", 2), ("a\nb", false));
        assert_eq!(tail("a\nb", 1), ("b", true));
        assert_eq!(tail("", 3), ("", false));
        assert_eq!(tail("\n\n", 3), ("", false));
        assert_eq!(tail("a\nb", 0), ("b", true));
    }

    #[test]
    fn the_start_and_the_end_of_a_long_output() {
        assert_eq!(head("a\né\nc\n", 2), ("a\né", true));
        assert_eq!(head("a\né\n\n", 2), ("a\né", false));
        assert_eq!(head("", 1), ("", false));
        assert_eq!(tail("a\né\nc\n", 2), ("é\nc", true));
        assert_eq!(tail("é\nc", 2), ("é\nc", false));
    }

    #[test]
    fn colours_come_from_the_page() {
        assert_eq!(css(Style::default()), "");
        let red = Style {
            fg: Some(Colour::Theme(9)),
            bold: true,
            ..Style::default()
        };
        assert_eq!(
            css(red),
            "color:var(--destructive-foreground);font-weight:700;"
        );
        let swapped = Style {
            inverse: true,
            ..Style::default()
        };
        assert!(css(swapped).starts_with("background:"));
    }
}
