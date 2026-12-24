//! The colours that the pictures of the appearance page are drawn with. They repeat the
//! main values of `styles/palettes.css` because a palette only applies to the whole page,
//! so a preview cannot ask the stylesheet for the colours of another one.

use crate::prefs::Palette;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swatch {
    pub background: &'static str,
    pub sidebar: &'static str,
    pub card: &'static str,
    pub text: &'static str,
    pub muted: &'static str,
    pub primary: &'static str,
}

impl Swatch {
    /// As custom properties for the preview, which `settings.css` reads.
    pub fn style(self) -> String {
        format!(
            "--w-bg: {}; --w-side: {}; --w-card: {}; --w-text: {}; --w-muted: {}; --w-primary: {};",
            self.background, self.sidebar, self.card, self.text, self.muted, self.primary
        )
    }
}

const fn swatch(
    background: &'static str,
    sidebar: &'static str,
    card: &'static str,
    text: &'static str,
    muted: &'static str,
    primary: &'static str,
) -> Swatch {
    Swatch {
        background,
        sidebar,
        card,
        text,
        muted,
        primary,
    }
}

pub fn of(palette: Palette, dark: bool) -> Swatch {
    match (palette, dark) {
        (Palette::Standard, false) => swatch(
            "#fcfcfc", "#fafafa", "#ffffff", "#18181b", "#71717b", "#1b4ed8",
        ),
        (Palette::Standard, true) => swatch(
            "#000000", "#000000", "#111111", "#f5f5f5", "#a1a1a1", "#346bf1",
        ),
        (Palette::Orchid, false) => swatch(
            "#fdf7fd", "#f2e1f4", "#faf3fb", "#501854", "#8d1255", "#db2777",
        ),
        (Palette::Orchid, true) => swatch(
            "#1f1a24", "#171018", "#29232d", "#f9f8fb", "#e7d0dd", "#a3004c",
        ),
        (Palette::Grove, false) => swatch(
            "#f3f7f4", "#e2ede7", "#f3f7f4", "#241523", "#6e696f", "#1b7d50",
        ),
        (Palette::Grove, true) => swatch(
            "#1b2821", "#21362b", "#1b2821", "#fffaff", "#9da5a2", "#69d69a",
        ),
        (Palette::Ocean, false) => swatch(
            "#f5f7f8", "#e4ecf2", "#f5f7f8", "#241523", "#6f6873", "#2672af",
        ),
        (Palette::Ocean, true) => swatch(
            "#17212b", "#1e2d3b", "#17212b", "#fffaff", "#969ca6", "#70b9ee",
        ),
        (Palette::Ember, false) => swatch(
            "#f9f7f5", "#f3eae5", "#f9f7f5", "#241523", "#74686f", "#ae552a",
        ),
        (Palette::Ember, true) => swatch(
            "#291e1a", "#39281f", "#291e1a", "#fffaff", "#a59996", "#f09a64",
        ),
        (Palette::Iris, false) => swatch(
            "#f8f7f9", "#edeaf4", "#f8f7f9", "#241523", "#726874", "#7253b9",
        ),
        (Palette::Iris, true) => swatch(
            "#1d1929", "#272139", "#1d1929", "#fffaff", "#9690a1", "#9d7df2",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_hex(text: &str) -> bool {
        text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
    }

    #[test]
    fn every_palette_has_both_modes_with_valid_colours() {
        for palette in Palette::ALL {
            for dark in [false, true] {
                let swatch = of(*palette, dark);
                for colour in [
                    swatch.background,
                    swatch.sidebar,
                    swatch.card,
                    swatch.text,
                    swatch.muted,
                    swatch.primary,
                ] {
                    assert!(is_hex(colour), "{palette:?} {colour}");
                }
            }
        }
    }

    #[test]
    fn the_two_modes_of_a_palette_differ() {
        for palette in Palette::ALL {
            assert_ne!(of(*palette, false), of(*palette, true), "{palette:?}");
        }
    }

    #[test]
    fn the_style_names_every_colour() {
        let style = of(Palette::Standard, true).style();
        for name in [
            "--w-bg",
            "--w-side",
            "--w-card",
            "--w-text",
            "--w-muted",
            "--w-primary",
        ] {
            assert!(style.contains(name));
        }
    }
}
