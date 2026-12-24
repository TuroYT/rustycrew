//! Colours of terminal cells.

/// Red, green and blue.
pub type Rgb = (u8, u8, u8);

/// The theme's part. Read from the style sheet by `view.rs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    /// The 16 named colours.
    pub named: [Rgb; 16],
    pub text: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    pub selection: Rgb,
}

/// Text closer than this to its background is moved away from it. Programs choose
/// colours for a dark window, and this one may be light.
const MIN_CONTRAST: f64 = 3.0;

/// One of the 256 numbered colours.
fn numbered(palette: &Palette, index: u8) -> Rgb {
    match index {
        0..=15 => palette.named[usize::from(index)],
        16..=231 => {
            let index = index - 16;
            let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
            (level(index / 36), level(index / 6 % 6), level(index % 6))
        }
        232..=255 => {
            let grey = 8 + 10 * (index - 232);
            (grey, grey, grey)
        }
    }
}

/// What a cell asks for, before it becomes colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub text: vt100::Color,
    pub background: vt100::Color,
    pub bold: bool,
    pub dim: bool,
    pub inverse: bool,
}

/// The colours to paint: text, and background when it is not the window's.
pub fn resolve(style: Style, palette: &Palette) -> (Rgb, Option<Rgb>) {
    let of = |colour: vt100::Color, default: Rgb| match colour {
        vt100::Color::Default => default,
        vt100::Color::Idx(index) => numbered(palette, index),
        vt100::Color::Rgb(r, g, b) => (r, g, b),
    };
    let bright = match style.text {
        // Bold text in one of the eight first colours has always been brighter too.
        vt100::Color::Idx(index @ 0..=7) if style.bold => vt100::Color::Idx(index + 8),
        other => other,
    };
    let mut text = of(bright, palette.text);
    let mut background = of(style.background, palette.background);
    let mut plain = style.background == vt100::Color::Default;
    if style.inverse {
        (text, background) = (background, text);
        plain = false;
    }
    // Text painted in its own background colour is hidden on purpose.
    if text != background {
        text = readable(text, background);
        if style.dim {
            text = mix(text, background, 0.4);
        }
    }
    (text, (!plain).then_some(background))
}

/// `a` with a share of `b` in it.
fn mix(a: Rgb, b: Rgb, share: f64) -> Rgb {
    let mix = |a: u8, b: u8| (f64::from(a) * (1.0 - share) + f64::from(b) * share).round() as u8;
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

fn luminance((r, g, b): Rgb) -> f64 {
    let linear = |value: u8| {
        let value = f64::from(value) / 255.0;
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// From 1, the same, to 21, black on white.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn readable(text: Rgb, background: Rgb) -> Rgb {
    if contrast(text, background) >= MIN_CONTRAST {
        return text;
    }
    let (black, white) = ((0, 0, 0), (255, 255, 255));
    let towards = if contrast(black, background) > contrast(white, background) {
        black
    } else {
        white
    };
    (1..=10)
        .map(|step| mix(text, towards, f64::from(step) / 10.0))
        .find(|colour| contrast(*colour, background) >= MIN_CONTRAST)
        .unwrap_or(towards)
}

pub fn css((r, g, b): Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Reads a computed colour: `rgb(1, 2, 3)`, `rgba(…)`, or `color(srgb 0.1 0.2 0.3)`, which
/// is how browsers write the result of `color-mix`.
pub fn parse(text: &str) -> Option<Rgb> {
    let (name, rest) = text.trim().split_once('(')?;
    let rest = rest.strip_suffix(')')?;
    let (rest, scale) = match name {
        "rgb" | "rgba" => (rest, 1.0),
        "color" => (rest.trim_start().strip_prefix("srgb ")?, 255.0),
        _ => return None,
    };
    let mut values = rest
        .split([',', ' ', '/'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let value: f64 = part.parse().ok()?;
            Some((value * scale).round().clamp(0.0, 255.0) as u8)
        });
    Some((values.next()??, values.next()??, values.next()??))
}

/// The answer to a program asking for a colour: `rgb:ffff/0000/8080`.
pub fn report((r, g, b): Rgb) -> String {
    format!("rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use vt100::Color;

    fn dark() -> Palette {
        let mut named = [(200, 200, 200); 16];
        named[1] = (200, 0, 0);
        named[9] = (255, 90, 90);
        Palette {
            named,
            text: (230, 230, 230),
            background: (10, 10, 10),
            cursor: (230, 230, 230),
            selection: (40, 60, 60),
        }
    }

    #[test]
    fn numbered_colours_match_xterm() {
        let palette = dark();
        for (index, expected) in [
            (1, (200, 0, 0)),
            (16, (0, 0, 0)),
            (17, (0, 0, 95)),
            (196, (255, 0, 0)),
            (231, (255, 255, 255)),
            (232, (8, 8, 8)),
            (255, (238, 238, 238)),
        ] {
            assert_eq!(numbered(&palette, index), expected, "{index}");
        }
    }

    #[test]
    fn plain_cells_have_no_background_of_their_own() {
        let palette = dark();
        let (text, background) = resolve(Style::default(), &palette);
        assert_eq!((text, background), (palette.text, None));
        let inverse = Style {
            inverse: true,
            ..Style::default()
        };
        let expected = (palette.background, Some(palette.text));
        assert_eq!(resolve(inverse, &palette), expected);
    }

    #[test]
    fn bold_brightens_the_first_eight_only() {
        let palette = dark();
        let bold = |text| Style {
            text,
            bold: true,
            ..Style::default()
        };
        assert_eq!(resolve(bold(Color::Idx(1)), &palette).0, (255, 90, 90));
        let exact = Color::Rgb(200, 100, 100);
        assert_eq!(resolve(bold(exact), &palette).0, (200, 100, 100));
    }

    #[test]
    fn unreadable_text_is_moved_and_hidden_text_is_not() {
        let mut light = dark();
        (light.text, light.background) = ((20, 20, 20), (240, 240, 240));
        let yellow = Style {
            text: Color::Rgb(255, 255, 150),
            ..Style::default()
        };
        let (text, _) = resolve(yellow, &light);
        assert!(contrast(text, light.background) >= MIN_CONTRAST);
        assert!(text.0 > text.2, "still yellowish: {text:?}");
        let hidden = Style {
            text: Color::Rgb(9, 9, 9),
            background: Color::Rgb(9, 9, 9),
            ..Style::default()
        };
        assert_eq!(resolve(hidden, &light), ((9, 9, 9), Some((9, 9, 9))));
    }

    #[test]
    fn dim_text_leans_towards_its_background() {
        let palette = dark();
        let dim = Style {
            dim: true,
            ..Style::default()
        };
        assert_eq!(resolve(dim, &palette).0, (142, 142, 142));
    }

    #[test]
    fn computed_colours_are_read_in_every_form() {
        assert_eq!(parse("rgb(1, 2, 3)"), Some((1, 2, 3)));
        assert_eq!(parse("rgba(1, 2, 3, 0.5)"), Some((1, 2, 3)));
        assert_eq!(parse("color(srgb 1 0.5 0)"), Some((255, 128, 0)));
        assert_eq!(parse("color(srgb 1 0.5 -0.01 / 0.4)"), Some((255, 128, 0)));
        for bad in ["", "red", "rgb(1, 2)", "rgb(a, b, c)", "color(lab 1 2 3)"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn colours_are_written_in_hex() {
        assert_eq!(css((0, 128, 255)), "#0080ff");
        assert_eq!(report((255, 0, 128)), "rgb:ffff/0000/8080");
    }
}
