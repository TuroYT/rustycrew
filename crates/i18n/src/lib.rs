//! The languages of the interface.
//!
//! A text is written in every language where it is used, so one cannot lack a
//! translation without failing to compile:
//!
//! ```
//! use rustycrew_i18n::{Text, one, t, text};
//!
//! let name = "main";
//! assert_eq!(t!("Cancel", "Annuler"), "Cancel");
//! assert_eq!(t!(format!("Open {name}"), format!("Ouvrir {name}")), "Open main");
//!
//! const SEND: Text = text!("Send", "Envoyer");
//! assert_eq!(SEND.get(), "Send");
//!
//! let files = 2;
//! let noun = if one(files) { t!("file", "fichier") } else { t!("files", "fichiers") };
//! assert_eq!(noun, "files");
//! ```
//!
//! The language is one value for the whole program, set before anything is shown.
//! Changing it means starting the screen again.

pub mod common;

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    En,
    Fr,
}

impl Lang {
    /// The language of a locale such as `fr-FR` or `fr_CA.UTF-8`. English for every
    /// language there is no text in.
    pub fn from_tag(tag: &str) -> Self {
        let primary = tag.split(['-', '_', '.', '@']).next().unwrap_or_default();
        if primary.eq_ignore_ascii_case("fr") {
            Self::Fr
        } else {
            Self::En
        }
    }

    /// The language of a Unix program, from its environment: `var` reads one variable.
    /// `LC_ALL`, then `LC_MESSAGES`, then `LANG` name the locale, empty ones counting as
    /// unset. Unless that is the `C` locale, the list in `LANGUAGE` comes first, as in gettext.
    pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Self {
        let set = |name: &str| var(name).filter(|value| !value.is_empty());
        let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(set) else {
            return Self::En;
        };
        if matches!(locale.split('.').next(), Some("C" | "POSIX")) {
            return Self::En;
        }
        match set("LANGUAGE") {
            // The first of its languages there is a text in.
            Some(list) => {
                list.split(':')
                    .find_map(|tag| match Self::from_tag(tag) {
                        Self::Fr => Some(Self::Fr),
                        Self::En => (tag.split(['-', '_', '.', '@']).next() == Some("en"))
                            .then_some(Self::En),
                    })
                    .unwrap_or_default()
            }
            None => Self::from_tag(&locale),
        }
    }

    /// The code of the language, as in `<html lang>`.
    pub fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Fr => "fr",
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

/// The language to write in. English until [`set`] says otherwise.
pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::Fr,
        _ => Lang::En,
    }
}

pub fn set(lang: Lang) {
    LANG.store(lang as u8, Ordering::Relaxed);
}

/// Whether a count takes the singular: 1 in English, 0 and 1 in French.
pub fn one(count: impl TryInto<u64>) -> bool {
    one_in(lang(), count.try_into().unwrap_or(u64::MAX))
}

fn one_in(lang: Lang, count: u64) -> bool {
    match lang {
        Lang::En => count == 1,
        Lang::Fr => count < 2,
    }
}

/// A text in every language, for constants. Elsewhere [`t!`] is enough.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Text {
    pub en: &'static str,
    pub fr: &'static str,
}

impl Text {
    pub fn get(self) -> &'static str {
        match lang() {
            Lang::En => self.en,
            Lang::Fr => self.fr,
        }
    }
}

/// The English expression or the French one. Only the chosen one is evaluated.
#[macro_export]
macro_rules! t {
    ($en:expr, $fr:expr $(,)?) => {
        match $crate::lang() {
            $crate::Lang::En => $en,
            $crate::Lang::Fr => $fr,
        }
    };
}

/// [`t!`] for a text with values in it: `tf!("Open {name}", "Ouvrir {name}")`.
#[macro_export]
macro_rules! tf {
    ($en:literal, $fr:literal $(, $($arg:tt)*)?) => {
        match $crate::lang() {
            $crate::Lang::En => ::std::format!($en $(, $($arg)*)?),
            $crate::Lang::Fr => ::std::format!($fr $(, $($arg)*)?),
        }
    };
}

/// A text that depends on a count: the singular then the plural, in each language.
///
/// ```
/// let n = 2;
/// let files = rustycrew_i18n::plural!(n, ["{n} file", "{n} files"], ["{n} fichier", "{n} fichiers"]);
/// assert_eq!(files, "2 files");
/// ```
#[macro_export]
macro_rules! plural {
    ($count:expr, [$en:literal, $ens:literal], [$fr:literal, $frs:literal] $(,)?) => {
        if $crate::one($count) {
            $crate::tf!($en, $fr)
        } else {
            $crate::tf!($ens, $frs)
        }
    };
}

/// The count followed by its noun, when the noun is only known at run time.
pub fn counted(count: usize, singular: &str, plural: &str) -> String {
    let noun = if one(count) { singular } else { plural };
    format!("{count} {noun}")
}

/// A [`Text`] constant.
#[macro_export]
macro_rules! text {
    ($en:expr, $fr:expr $(,)?) => {
        $crate::Text { en: $en, fr: $fr }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_locales_read_french_and_all_others_english() {
        for tag in ["fr", "FR", "fr-FR", "fr_CA.UTF-8", "fr@euro", "fr.UTF-8"] {
            assert_eq!(Lang::from_tag(tag), Lang::Fr, "{tag}");
        }
        for tag in ["", "C", "POSIX", "en-US", "frr", "f", "de-FR", "-fr", "é"] {
            assert_eq!(Lang::from_tag(tag), Lang::En, "{tag}");
        }
    }

    #[test]
    fn the_environment_names_the_language_as_gettext_reads_it() {
        let from = |vars: &[(&str, &str)]| {
            Lang::from_env(|name| {
                let found = vars.iter().find(|(known, _)| *known == name);
                found.map(|(_, value)| (*value).to_owned())
            })
        };
        let french: &[&[(&str, &str)]] = &[
            &[("LANG", "fr_FR.UTF-8")],
            &[("LANG", "fr_CA.UTF-8@euro")],
            &[("LC_ALL", ""), ("LANG", "fr_FR")],
            &[("LC_ALL", ""), ("LC_MESSAGES", ""), ("LANG", "fr")],
            &[("LC_MESSAGES", "fr_FR"), ("LANG", "en_US")],
            &[("LC_ALL", "fr_FR"), ("LC_MESSAGES", "en_US")],
            &[("LANG", "en_US"), ("LANGUAGE", "fr:en")],
            &[("LANG", "en_US"), ("LANGUAGE", "de:fr_BE:en")],
            &[("LANG", "fr_FR"), ("LANGUAGE", "")],
        ];
        for vars in french {
            assert_eq!(from(vars), Lang::Fr, "{vars:?}");
        }
        let english: &[&[(&str, &str)]] = &[
            &[],
            &[("LANG", "")],
            &[("LANG", "C")],
            &[("LANG", "C.UTF-8"), ("LANGUAGE", "fr")],
            &[("LANG", "POSIX"), ("LANGUAGE", "fr")],
            &[("LC_ALL", "C"), ("LANG", "fr_FR")],
            &[("LC_MESSAGES", "en_GB"), ("LANG", "fr_FR")],
            &[("LANG", "fr_FR"), ("LANGUAGE", "en:fr")],
            &[("LANG", "fr_FR"), ("LANGUAGE", "de")],
            &[("LANG", "fr_FR"), ("LANGUAGE", ":")],
            &[("LANGUAGE", "fr")],
        ];
        for vars in english {
            assert_eq!(from(vars), Lang::En, "{vars:?}");
        }
    }

    #[test]
    fn french_counts_nothing_as_one() {
        assert!(!one_in(Lang::En, 0) && one_in(Lang::En, 1) && !one_in(Lang::En, 2));
        assert!(one_in(Lang::Fr, 0) && one_in(Lang::Fr, 1) && !one_in(Lang::Fr, 2));
        assert!(!one_in(Lang::Fr, u64::MAX));
    }
}
