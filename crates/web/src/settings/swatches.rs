//! The colours that the pictures of the appearance page are drawn with. They repeat the
//! main values of `styles/tokens.css` and `styles/palettes.css` because a palette only applies to the whole page,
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
            "#ffffff", "#e8ebed", "#eff1f3", "#171b1f", "#515a62", "#f56a2c",
        ),
        (Palette::Standard, true) => swatch(
            "#181b1f", "#0c0e10", "#1f2327", "#eef1f3", "#a7b0b8", "#ff7a3c",
        ),
        (Palette::Orchid, false) => swatch(
            "#fefcfe", "#eee6ed", "#f5f0f4", "#211a20", "#625763", "#de6aac",
        ),
        (Palette::Orchid, true) => swatch(
            "#1e191e", "#110d11", "#262026", "#f3eff3", "#b8acb7", "#e98ac0",
        ),
        (Palette::Grove, false) => swatch(
            "#fcfefd", "#e5ece8", "#eef3f0", "#171e1a", "#505f56", "#b5c63f",
        ),
        (Palette::Grove, true) => swatch(
            "#181d1a", "#0c100e", "#1f2522", "#eef3f0", "#a7b5ad", "#c3d354",
        ),
        (Palette::Ocean, false) => swatch(
            "#fcfeff", "#e4ebef", "#eef3f5", "#161d21", "#4f5e68", "#35acc4",
        ),
        (Palette::Ocean, true) => swatch(
            "#171c20", "#0b0f12", "#1e2429", "#edf2f5", "#a4b2bc", "#4fc3d9",
        ),
        (Palette::Ember, false) => swatch(
            "#fffdfc", "#efe8e4", "#f6f1ee", "#211b18", "#645852", "#eba02f",
        ),
        (Palette::Ember, true) => swatch(
            "#1f1a18", "#120e0c", "#272120", "#f4f0ee", "#b9aeaa", "#f0a63a",
        ),
        (Palette::Iris, false) => swatch(
            "#fdfdff", "#e8e8f0", "#f1f1f6", "#1a1a22", "#585868", "#9381ee",
        ),
        (Palette::Iris, true) => swatch(
            "#1a1a21", "#0e0e13", "#22222b", "#f0f0f5", "#adadbc", "#a99bf5",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rules of a palette in the stylesheets.
    fn sheet(palette: Palette) -> &'static str {
        let palettes = include_str!("../../styles/palettes.css");
        let rules = match palette {
            Palette::Standard => include_str!("../../styles/tokens.css"),
            _ => {
                let name = palette.label().to_lowercase();
                let start = palettes.find(&format!("[data-palette=\"{name}\"]"));
                &palettes[start.expect("a rule for every palette")..]
            }
        };
        &rules[..rules.find("\n}").expect("the end of the rule")]
    }

    #[test]
    fn previews_have_the_colours_of_the_stylesheets() {
        for palette in Palette::ALL {
            let (light, dark) = (of(*palette, false), of(*palette, true));
            for (name, light, dark) in [
                ("page", light.background, dark.background),
                ("list", light.sidebar, dark.sidebar),
                ("part", light.card, dark.card),
                ("ink", light.text, dark.text),
                ("ink-2", light.muted, dark.muted),
                ("turn", light.primary, dark.primary),
            ] {
                let rule = format!("--{name}: light-dark({light}, {dark});");
                assert!(sheet(*palette).contains(&rule), "{palette:?} {rule}");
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
