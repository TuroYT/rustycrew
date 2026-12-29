//! What the page may ask of its window. Anything else is ignored.

use rustycrew_i18n::Lang;
use serde::{Deserialize, Serialize};

/// From `page.js` and the pages of `local.rs`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    /// The look the page has now.
    Look {
        choice: Choice,
        /// A CSS colour, `rgb(…)` or `#rrggbb`.
        background: String,
        #[serde(default)]
        language: LanguageChoice,
    },
    Zoom {
        to: Zoom,
    },
    Reload,
    Fullscreen,
    /// Shows the menu bar, or hides it.
    Menu,
    /// The user clicked a notification.
    Raise,
    Close,
    /// Only from a page of our own: starts the server again.
    Retry,
    /// Only from a page of our own.
    OpenLogs,
}

impl Message {
    /// Whether the page of a server has no business with it.
    pub fn is_ours_alone(&self) -> bool {
        matches!(self, Self::Retry | Self::OpenLogs)
    }
}

/// The theme chosen in the preferences of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    System,
    Light,
    Dark,
}

/// The language chosen in the preferences of the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageChoice {
    #[default]
    System,
    English,
    French,
}

impl LanguageChoice {
    /// The language to write in on a computer whose own is `system`.
    pub fn lang(self, system: Lang) -> Lang {
        match self {
            Self::System => system,
            Self::English => Lang::En,
            Self::French => Lang::Fr,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Zoom {
    In,
    Out,
    Reset,
}

const MAX_BYTES: usize = 1024;

pub fn parse(text: &str) -> Option<Message> {
    if text.len() > MAX_BYTES {
        return None;
    }
    serde_json::from_str(text).ok()
}

/// Red, green and blue of a computed CSS colour. `None` when it is see-through or unknown.
pub fn colour(css: &str) -> Option<(u8, u8, u8)> {
    if let Some(hex) = css.strip_prefix('#') {
        if hex.len() != 6 {
            return None;
        }
        let part = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
        return Some((part(0)?, part(2)?, part(4)?));
    }
    let parts = css.strip_prefix("rgb(")?.strip_suffix(')')?;
    let mut parts = parts.split(',').map(|part| part.trim().parse().ok());
    let colour = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(colour)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_messages_pass() {
        assert_eq!(parse(r#"{"type":"reload"}"#), Some(Message::Reload));
        assert_eq!(
            parse(r#"{"type":"zoom","to":"in"}"#),
            Some(Message::Zoom { to: Zoom::In })
        );
        for wrong in [
            "",
            "reload",
            "{}",
            r#"{"type":"run","command":"ls"}"#,
            r#"{"type":"zoom"}"#,
            r#"{"type":"zoom","to":"9"}"#,
        ] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
        let padded = |length: usize| format!("{:length$}", r#"{"type":"reload"}"#);
        assert!(parse(&padded(MAX_BYTES)).is_some());
        assert!(parse(&padded(MAX_BYTES + 1)).is_none());
    }

    #[test]
    fn a_look_may_name_a_language() {
        let look = |end: &str| {
            let text =
                format!(r##"{{"type":"look","choice":"dark","background":"#000000"{end}}}"##);
            match parse(&text) {
                Some(Message::Look { language, .. }) => Some(language),
                _ => None,
            }
        };
        assert_eq!(look(""), Some(LanguageChoice::System));
        assert_eq!(
            look(r#","language":"french""#),
            Some(LanguageChoice::French)
        );
        assert_eq!(look(r#","language":"german""#), None);
        assert_eq!(LanguageChoice::System.lang(Lang::Fr), Lang::Fr);
        assert_eq!(LanguageChoice::English.lang(Lang::Fr), Lang::En);
        assert_eq!(LanguageChoice::French.lang(Lang::En), Lang::Fr);
    }

    #[test]
    fn colours_are_read_or_refused() {
        assert_eq!(colour("#0a0B0c"), Some((10, 11, 12)));
        assert_eq!(colour("rgb(1, 2, 255)"), Some((1, 2, 255)));
        for wrong in [
            "",
            "#fff",
            "#éaaaa",
            "#ggggggg",
            "rgb(1, 2)",
            "rgb(1, 2, 256)",
            "rgb(1, 2, 3, 4)",
            "rgba(0, 0, 0, 0)",
            "red",
        ] {
            assert_eq!(colour(wrong), None, "{wrong}");
        }
    }
}
