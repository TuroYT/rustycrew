//! Puts the look the user chose on the root element, where the stylesheets read it.
//! `index.html` does the same before the first paint.

use super::{ChatWidth, DiffColors, Motion, Palette, PrefsData};
use leptos::prelude::*;
use wasm_bindgen::{JsCast, closure::Closure};

/// Everything of the preferences that stylesheets depend on.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    dark: bool,
    palette: Palette,
    /// Custom properties. `None` leaves the default of `tokens.css`.
    properties: Vec<(&'static str, Option<String>)>,
    crisp_fonts: bool,
    diff_colors: DiffColors,
    motion: Motion,
}

impl Look {
    /// `dark` and `still`: whether the system asks for dark pages, and for no movement.
    pub fn of(prefs: &PrefsData, dark: bool, still: bool) -> Self {
        let default = PrefsData::default();
        let size = |value: u16, default: u16| {
            // In rem, to grow with the size of the interface.
            (value != default).then(|| format!("{}rem", f64::from(value) / 16.0))
        };
        let font = |family: &str| {
            let family = clean_family(family);
            (!family.is_empty()).then_some(family)
        };
        let over = prefs.contrast.saturating_sub(100);
        let contrast = prefs.contrast != default.contrast;
        let properties = vec![
            (
                "font-size",
                (prefs.interface_size != default.interface_size)
                    .then(|| format!("{}%", f64::from(prefs.interface_size) / 16.0 * 100.0)),
            ),
            (
                "--contrast-base",
                contrast.then(|| format!("{}%", prefs.contrast.min(100))),
            ),
            ("--contrast-boost", contrast.then(|| format!("{over}%"))),
            (
                "--contrast-line-boost",
                contrast.then(|| format!("{}%", f64::from(over) / 4.0)),
            ),
            (
                "--glass-opacity",
                (prefs.glass != default.glass).then(|| format!("{}%", prefs.glass)),
            ),
            (
                "--text-prompt",
                size(prefs.prompt_size, default.prompt_size),
            ),
            ("--text-code", size(prefs.code_size, default.code_size)),
            ("--user-sans", font(&prefs.interface_font)),
            ("--user-prompt", font(&prefs.prompt_font)),
            ("--user-mono", font(&prefs.code_font)),
            ("--user-terminal", font(&prefs.terminal_font)),
            (
                "--chat-width",
                match prefs.chat_width {
                    ChatWidth::Comfortable => None,
                    ChatWidth::Wide => Some("72rem".to_owned()),
                    ChatWidth::Full => Some("100%".to_owned()),
                },
            ),
        ];
        Self {
            dark,
            palette: prefs.palette(dark),
            properties,
            crisp_fonts: prefs.font_smoothing,
            diff_colors: prefs.diff_colors,
            motion: if still { Motion::Off } else { prefs.motion },
        }
    }

    pub fn apply(&self) {
        let Some(root) = document()
            .document_element()
            .and_then(|root| root.dyn_into::<web_sys::HtmlElement>().ok())
        else {
            return;
        };
        hold_transitions(&root);
        let attribute = |name: &str, value: Option<&str>| {
            let _ = match value {
                Some(value) => root.set_attribute(name, value),
                None => root.remove_attribute(name),
            };
        };
        attribute("data-theme", Some(if self.dark { "dark" } else { "light" }));
        attribute("data-palette", slug(self.palette));
        attribute("data-font-smoothing", (!self.crisp_fonts).then_some("off"));
        attribute(
            "data-diff-colors",
            (self.diff_colors == DiffColors::BlueOrange).then_some("blue-orange"),
        );
        attribute(
            "data-motion",
            match self.motion {
                Motion::Full => None,
                Motion::Reduced => Some("reduced"),
                Motion::Off => Some("off"),
            },
        );
        let style = root.style();
        for (name, value) in &self.properties {
            let _ = match value {
                Some(value) => style.set_property(name, value),
                None => style.remove_property(name).map(|_| ()),
            };
        }
        follow_theme_color(&root);
        if let Some(phone) = crate::phone::get() {
            phone.look(self.dark);
        }
    }
}

/// The value of `data-palette`. The standard one is what `tokens.css` says.
fn slug(palette: Palette) -> Option<&'static str> {
    match palette {
        Palette::Standard => None,
        Palette::Orchid => Some("orchid"),
        Palette::Grove => Some("grove"),
        Palette::Ocean => Some("ocean"),
        Palette::Ember => Some("ember"),
        Palette::Iris => Some("iris"),
    }
}

/// A list of font families that cannot break out of the declaration it goes in.
fn clean_family(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric() || " ,-_'\"".contains(*c))
        .collect::<String>()
        .trim_matches([' ', ','])
        .to_owned()
}

/// Colours of a new theme show at once instead of fading in one after the other.
fn hold_transitions(root: &web_sys::HtmlElement) {
    let _ = root.set_attribute("data-switching", "");
    let root = root.clone();
    request_animation_frame(move || {
        request_animation_frame(move || {
            let _ = root.remove_attribute("data-switching");
        });
    });
}

/// The bars a browser draws around the page take its colour.
fn follow_theme_color(root: &web_sys::HtmlElement) {
    let colour = window()
        .get_computed_style(root)
        .ok()
        .flatten()
        .and_then(|style| style.get_property_value("background-color").ok());
    let meta = document()
        .query_selector("meta[name=theme-color]")
        .ok()
        .flatten();
    if let (Some(colour), Some(meta)) = (colour.filter(|c| !c.is_empty()), meta) {
        let _ = meta.set_attribute("content", &colour);
    }
}

/// Whether the device asks for dark pages, kept up to date.
pub fn system_dark() -> RwSignal<bool> {
    system("(prefers-color-scheme: dark)")
}

/// Whether the device asks for no movement, kept up to date.
pub fn system_still() -> RwSignal<bool> {
    system("(prefers-reduced-motion: reduce)")
}

fn system(query: &str) -> RwSignal<bool> {
    let query = window().match_media(query).ok().flatten();
    let asked = RwSignal::new(query.as_ref().is_some_and(web_sys::MediaQueryList::matches));
    if let Some(query) = query {
        let changed = Closure::<dyn Fn(web_sys::MediaQueryListEvent)>::new(
            move |event: web_sys::MediaQueryListEvent| asked.set(event.matches()),
        );
        query.set_onchange(Some(changed.into_js_value().unchecked_ref()));
    }
    asked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn property(prefs: &PrefsData, name: &str) -> Option<String> {
        let look = Look::of(prefs, false, false);
        let found = look.properties.iter().find(|(known, _)| *known == name);
        found.expect("a property of the look").1.clone()
    }

    #[test]
    fn defaults_leave_the_stylesheet_alone() {
        let look = Look::of(&PrefsData::default(), true, false);
        assert!(look.properties.iter().all(|(_, value)| value.is_none()));
    }

    #[test]
    fn contrast_goes_both_ways() {
        let mut prefs = PrefsData {
            contrast: 60,
            ..PrefsData::default()
        };
        assert_eq!(property(&prefs, "--contrast-base").unwrap(), "60%");
        assert_eq!(property(&prefs, "--contrast-boost").unwrap(), "0%");
        prefs.contrast = 150;
        assert_eq!(property(&prefs, "--contrast-base").unwrap(), "100%");
        assert_eq!(property(&prefs, "--contrast-boost").unwrap(), "50%");
        assert_eq!(property(&prefs, "--contrast-line-boost").unwrap(), "12.5%");
    }

    #[test]
    fn each_mode_has_its_palette() {
        let prefs = PrefsData {
            palette_dark: Palette::Ocean,
            ..PrefsData::default()
        };
        assert_eq!(slug(Look::of(&prefs, true, false).palette), Some("ocean"));
        assert_eq!(slug(Look::of(&prefs, false, false).palette), None);
    }

    #[test]
    fn the_system_can_only_ask_for_less_movement() {
        let motion = |motion, still| {
            let prefs = PrefsData {
                motion,
                ..PrefsData::default()
            };
            Look::of(&prefs, false, still).motion
        };
        assert_eq!(motion(Motion::Full, false), Motion::Full);
        assert_eq!(motion(Motion::Reduced, false), Motion::Reduced);
        assert_eq!(motion(Motion::Full, true), Motion::Off);
        assert_eq!(motion(Motion::Reduced, true), Motion::Off);
    }

    #[test]
    fn a_font_name_stays_a_font_name() {
        assert_eq!(clean_family("Fira Code"), "Fira Code");
        assert_eq!(clean_family(" \"Été 2\", serif, "), "\"Été 2\", serif");
        assert_eq!(clean_family("x; } body { color: red"), "x  body  color red");
        assert_eq!(clean_family(" , "), "");
    }
}
