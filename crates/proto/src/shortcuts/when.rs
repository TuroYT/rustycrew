//! Conditions of shortcuts: `rightPanelOpen && !terminalFocus`.

use rustycrew_i18n::t;
use std::fmt;

/// The situation a shortcut is pressed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// The focus is inside an element marked `data-keys="terminal"`.
    pub terminal_focus: bool,
    /// The focus is inside an element marked `data-keys="find"`, which has a search of its own.
    pub find_focus: bool,
    /// The focus is inside an element marked `data-keys="browser"`: the keys are for the page
    /// in it.
    pub browser_focus: bool,
    /// The terminal drawer shows.
    pub terminal_open: bool,
    /// The focus is in an element marked `data-keys="composer"`.
    pub composer_focus: bool,
    pub composer_empty: bool,
    /// Text is selected in the composer.
    pub composer_selection: bool,
    /// The focus is in something one types in, the composer included.
    pub editable_focus: bool,
    pub model_picker_open: bool,
    /// The options of a question show: Alt and a digit pick one.
    pub question_open: bool,
    pub right_panel_open: bool,
    /// A thread shows, and no settings or usage over it.
    pub thread_open: bool,
    /// The form of a new thread shows.
    pub draft_thread_route: bool,
    /// The turn of the open thread is running.
    pub turn_running: bool,
    pub usage_page_open: bool,
    /// Settings or usage show over the thread.
    pub modal_open: bool,
    pub is_mac: bool,
    /// Runs as an app of its own, where the browser keeps no shortcut for itself.
    pub is_desktop: bool,
}

impl Context {
    /// Nothing one types in has the focus: single keys are free for the page.
    pub fn is_on_page(&self) -> bool {
        !self.editable_focus && !self.terminal_focus && !self.browser_focus
    }
}

/// The names conditions may use, for the settings.
pub const NAMES: &[&str] = &[
    "terminalFocus",
    "findFocus",
    "browserFocus",
    "terminalOpen",
    "composerFocus",
    "composerEmpty",
    "composerSelection",
    "editableFocus",
    "modelPickerOpen",
    "questionOpen",
    "rightPanelOpen",
    "threadOpen",
    "draftThreadRoute",
    "turnRunning",
    "usagePageOpen",
    "modalOpen",
    "isMac",
    "isDesktop",
    "isWeb",
];

impl Context {
    fn get(&self, name: &str) -> Option<bool> {
        Some(match name {
            "terminalFocus" => self.terminal_focus,
            "findFocus" => self.find_focus,
            "browserFocus" => self.browser_focus,
            "terminalOpen" => self.terminal_open,
            "composerFocus" => self.composer_focus,
            "composerEmpty" => self.composer_empty,
            "composerSelection" => self.composer_selection,
            "editableFocus" => self.editable_focus,
            "modelPickerOpen" => self.model_picker_open,
            "questionOpen" => self.question_open,
            "rightPanelOpen" => self.right_panel_open,
            "threadOpen" => self.thread_open,
            "draftThreadRoute" => self.draft_thread_route,
            "turnRunning" => self.turn_running,
            "usagePageOpen" => self.usage_page_open,
            "modalOpen" => self.modal_open,
            "isMac" => self.is_mac,
            "isDesktop" => self.is_desktop,
            "isWeb" => !self.is_desktop,
            "true" => true,
            "false" => false,
            _ => return None,
        })
    }
}

/// A condition that was read. An empty text always holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum When {
    Always,
    Name(String),
    Not(Box<When>),
    All(Vec<When>),
    Any(Vec<When>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhenError {
    Unknown(String),
    /// What was found where a name should be. Empty at the end of the text.
    Expected(String),
    /// Something is left after the end of the condition.
    Trailing(String),
    Unclosed,
    TooDeep,
}

impl fmt::Display for WhenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(name) => f.write_str(&t!(
                format!("{name} is not a condition"),
                format!("{name} n’est pas une condition")
            )),
            Self::Expected(found) if found.is_empty() => f.write_str(t!(
                "The condition is not finished",
                "La condition n’est pas terminée"
            )),
            Self::Expected(found) => f.write_str(&t!(
                format!("Write a condition instead of {found}"),
                format!("Écrivez une condition à la place de {found}")
            )),
            Self::Trailing(found) => f.write_str(&t!(
                format!("Write && or || before {found}"),
                format!("Écrivez && ou || avant {found}")
            )),
            Self::Unclosed => f.write_str(t!("Close the parenthesis", "Fermez la parenthèse")),
            Self::TooDeep => {
                f.write_str(t!("Use fewer parentheses", "Mettez moins de parenthèses"))
            }
        }
    }
}

/// More parentheses than anyone writes, and few enough for the stack.
const DEEPEST: usize = 32;

fn tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let end = if rest.starts_with("&&") || rest.starts_with("||") {
            2
        } else if "()!&|".contains(first) {
            1
        } else {
            rest.find(|c: char| c.is_whitespace() || "()!&|".contains(c))
                .unwrap_or(rest.len())
        };
        out.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    out
}

struct Parser<'a> {
    tokens: std::iter::Peekable<std::vec::IntoIter<&'a str>>,
    depth: usize,
}

impl Parser<'_> {
    fn series(&mut self, operator: &str) -> Result<When, WhenError> {
        let mut parts = Vec::new();
        loop {
            parts.push(match operator {
                "||" => self.series("&&")?,
                _ => self.one()?,
            });
            if self.tokens.next_if(|token| *token == operator).is_none() {
                break;
            }
        }
        Ok(match (parts.len(), operator) {
            (1, _) => parts.remove(0),
            (_, "||") => When::Any(parts),
            _ => When::All(parts),
        })
    }

    fn one(&mut self) -> Result<When, WhenError> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err(WhenError::TooDeep);
        }
        let parsed = match self.tokens.next() {
            Some("!") => When::Not(Box::new(self.one()?)),
            Some("(") => {
                let inner = self.series("||")?;
                self.tokens
                    .next_if(|token| *token == ")")
                    .ok_or(WhenError::Unclosed)?;
                inner
            }
            Some(name) if Context::default().get(name).is_some() => When::Name(name.to_owned()),
            Some(name) if name.chars().all(char::is_alphanumeric) => {
                return Err(WhenError::Unknown(name.to_owned()));
            }
            found => return Err(WhenError::Expected(found.unwrap_or_default().to_owned())),
        };
        self.depth -= 1;
        Ok(parsed)
    }
}

impl std::str::FromStr for When {
    type Err = WhenError;

    fn from_str(text: &str) -> Result<Self, WhenError> {
        let tokens = tokens(text);
        if tokens.is_empty() {
            return Ok(Self::Always);
        }
        let mut parser = Parser {
            tokens: tokens.into_iter().peekable(),
            depth: 0,
        };
        let parsed = parser.series("||")?;
        match parser.tokens.next() {
            Some(rest) => Err(WhenError::Trailing(rest.to_owned())),
            None => Ok(parsed),
        }
    }
}

impl When {
    /// The same condition where `names` never hold, as short as that makes it. `false` when it
    /// cannot hold any more.
    pub fn without(self, names: &[&str]) -> Self {
        match self {
            Self::Name(name) if names.contains(&name.as_str()) => never(),
            Self::Name(name) if name == "true" => Self::Always,
            Self::Not(inner) => match inner.without(names) {
                Self::Always => never(),
                inner if inner == never() => Self::Always,
                Self::Not(inner) => *inner,
                inner => Self::Not(Box::new(inner)),
            },
            Self::All(parts) => {
                let mut parts: Vec<_> = parts.into_iter().map(|p| p.without(names)).collect();
                parts.retain(|part| *part != Self::Always);
                match parts.len() {
                    _ if parts.contains(&never()) => never(),
                    0 => Self::Always,
                    1 => parts.remove(0),
                    _ => Self::All(parts),
                }
            }
            Self::Any(parts) => {
                let mut parts: Vec<_> = parts.into_iter().map(|p| p.without(names)).collect();
                parts.retain(|part| *part != never());
                match parts.len() {
                    _ if parts.contains(&Self::Always) => Self::Always,
                    0 => never(),
                    1 => parts.remove(0),
                    _ => Self::Any(parts),
                }
            }
            other => other,
        }
    }

    pub fn is_never(&self) -> bool {
        *self == never()
    }

    pub fn holds(&self, context: &Context) -> bool {
        match self {
            Self::Always => true,
            Self::Name(name) => context.get(name).unwrap_or(false),
            Self::Not(inner) => !inner.holds(context),
            Self::All(parts) => parts.iter().all(|part| part.holds(context)),
            Self::Any(parts) => parts.iter().any(|part| part.holds(context)),
        }
    }
}

fn never() -> When {
    When::Name("false".to_owned())
}

/// What [`When::from_str`](std::str::FromStr) reads back. Empty for [`When::Always`].
impl fmt::Display for When {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let join = |f: &mut fmt::Formatter<'_>, parts: &[Self], operator: &str| {
            for (at, part) in parts.iter().enumerate() {
                if at > 0 {
                    write!(f, " {operator} ")?;
                }
                match part {
                    Self::All(_) | Self::Any(_) => write!(f, "({part})")?,
                    _ => write!(f, "{part}")?,
                }
            }
            Ok(())
        };
        match self {
            Self::Always => Ok(()),
            Self::Name(name) => f.write_str(name),
            Self::Not(inner) => match **inner {
                Self::All(_) | Self::Any(_) => write!(f, "!({inner})"),
                _ => write!(f, "!{inner}"),
            },
            Self::All(parts) => join(f, parts, "&&"),
            Self::Any(parts) => join(f, parts, "||"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(text: &str, context: Context) -> bool {
        text.parse::<When>().expect(text).holds(&context)
    }

    #[test]
    fn and_binds_tighter_than_or() {
        let context = Context {
            terminal_focus: true,
            ..Context::default()
        };
        assert!(holds("terminalFocus || turnRunning && isMac", context));
        assert!(!holds("(terminalFocus || turnRunning) && isMac", context));
        assert!(holds("terminalFocus&&!isMac", context));
        assert!(holds("!!terminalFocus", context));
        assert!(!holds("!(terminalFocus || isMac)", context));
    }

    #[test]
    fn nothing_written_always_holds() {
        assert!(holds("", Context::default()));
        assert!(holds("  ", Context::default()));
        assert!(holds("true", Context::default()));
        assert!(!holds("false", Context::default()));
    }

    #[test]
    fn every_listed_name_is_known() {
        for name in NAMES {
            assert!(name.parse::<When>().is_ok(), "{name}");
        }
        assert!(holds("isWeb", Context::default()));
    }

    #[test]
    fn mistakes_say_what_to_change() {
        let error = |text: &str| text.parse::<When>().unwrap_err();
        assert_eq!(error("nope"), WhenError::Unknown("nope".into()));
        assert_eq!(error("isMac &&"), WhenError::Expected(String::new()));
        assert_eq!(error("&& isMac"), WhenError::Expected("&&".into()));
        assert_eq!(error("isMac & isWeb"), WhenError::Trailing("&".into()));
        assert_eq!(error("isMac isWeb"), WhenError::Trailing("isWeb".into()));
        assert_eq!(error("(isMac"), WhenError::Unclosed);
        assert_eq!(error("isMac)"), WhenError::Trailing(")".into()));
        assert_eq!(error("é"), WhenError::Unknown("é".into()));
        assert_eq!(error("é-🦀"), WhenError::Expected("é-🦀".into()));
        assert_eq!(error(&"(".repeat(5000)), WhenError::TooDeep);
        assert_eq!(error(&"!".repeat(5000)), WhenError::TooDeep);
    }

    #[test]
    fn names_that_never_hold_leave_the_condition() {
        let without = |text: &str| {
            let when: When = text.parse().expect(text);
            when.without(&["modalOpen"]).to_string()
        };
        for (text, left) in [
            ("", ""),
            ("modalOpen", "false"),
            ("!modalOpen", ""),
            ("!terminalFocus && !modalOpen", "!terminalFocus"),
            ("terminalFocus && modalOpen", "false"),
            ("terminalFocus || modalOpen", "terminalFocus"),
            ("terminalFocus || !modalOpen", ""),
            ("!(modalOpen || isMac)", "!isMac"),
            ("!!isMac", "isMac"),
            (
                "isMac && (isWeb || turnRunning)",
                "isMac && (isWeb || turnRunning)",
            ),
            ("!(isMac && isWeb)", "!(isMac && isWeb)"),
        ] {
            assert_eq!(without(text), left, "{text}");
            assert!(left.parse::<When>().is_ok(), "{left}");
        }
        assert!(
            "modalOpen"
                .parse::<When>()
                .unwrap()
                .without(&["modalOpen"])
                .is_never()
        );
    }

    #[test]
    fn many_conditions_side_by_side_are_not_deep() {
        let long = vec!["!(isWeb)"; 100].join(" || ");
        assert!(!holds(&long, Context::default()));
    }
}
