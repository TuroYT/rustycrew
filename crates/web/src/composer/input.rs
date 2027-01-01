//! What a key does in the message field, and what a typed command means.

use crate::prefs::SendKey;
use rustycrew_i18n::{Text, text};
use rustycrew_proto::rpc::Delivery;
use rustycrew_proto::{Attachment, MessageInput, ReviewComment};

/// The part of a key press the field looks at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Press {
    pub key: String,
    pub ctrl: bool,
    pub meta: bool,
    pub alt: bool,
    pub shift: bool,
    /// An input method is composing text, so Enter belongs to it.
    pub composing: bool,
    /// `keyCode`. Safari reports 229 for the Enter that ends a composition, after
    /// `isComposing` has already turned false.
    pub key_code: u32,
    /// The key is held down and repeats.
    pub repeat: bool,
    /// It comes from a keyboard on the screen, which has no Shift+Enter.
    pub on_screen: bool,
}

impl Press {
    pub fn from_event(event: &web_sys::KeyboardEvent) -> Self {
        Self {
            key: event.key(),
            ctrl: event.ctrl_key(),
            meta: event.meta_key(),
            alt: event.alt_key(),
            shift: event.shift_key(),
            composing: event.is_composing(),
            key_code: event.key_code(),
            repeat: event.repeat(),
            // Such a key names no place on a keyboard.
            on_screen: event.code().is_empty() && touch(),
        }
    }
}

/// Whether fingers are the main way to use this device.
pub fn touch() -> bool {
    leptos::prelude::window()
        // not translated
        .match_media("(hover: none) and (pointer: coarse)")
        .ok()
        .flatten()
        .is_some_and(|query| query.matches())
}

/// Which way of delivering a message a key asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// The one chosen in the preferences.
    Usual,
    /// The other one.
    Other,
}

/// Which send an Enter key asks for in the field, if any. `mac` says whether Cmd, not Ctrl,
/// is the primary modifier. The rest of the keys that send are commands of the catalog.
///
/// - `SendKey::Enter`: Enter sends, Shift+Enter starts a line.
/// - `SendKey::ModEnter`: Mod+Enter sends, Enter starts a line.
/// - Alt+Enter sends the other way in both cases.
pub fn send_of(press: &Press, send_key: SendKey, mac: bool) -> Option<Which> {
    let is_enter = press.key == "Enter" && !press.composing && press.key_code != 229;
    if !is_enter || press.repeat {
        return None;
    }
    let (primary, stray) = if mac {
        (press.meta, press.ctrl)
    } else {
        (press.ctrl, press.meta)
    };
    if stray || press.shift {
        return None;
    }
    match (send_key, primary, press.alt) {
        (SendKey::Enter, false, false) if !press.on_screen => Some(Which::Usual),
        (SendKey::ModEnter, true, false) => Some(Which::Usual),
        (_, false, true) => Some(Which::Other),
        _ => None,
    }
}

/// How a message is handed over.
///
/// Nothing runs, so nothing is steered: `Queue`. During a turn the preference decides,
/// and `Which::Other` takes the opposite. An agent that cannot steer, and a message
/// that is a command, always wait their turn.
pub fn delivery(
    which: Which,
    running: bool,
    preferred: Delivery,
    can_steer: bool,
    is_command: bool,
) -> Delivery {
    if !running || is_command || !can_steer {
        return Delivery::Queue;
    }
    match (which, preferred) {
        (Which::Usual, chosen) => chosen,
        (Which::Other, Delivery::Queue) => Delivery::Steer,
        (Which::Other, Delivery::Steer) => Delivery::Queue,
    }
}

/// What is asked beside a thread. Empty opens a conversation where nothing is asked yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ask {
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub comments: Vec<ReviewComment>,
}

impl Ask {
    pub fn message(&self) -> Option<MessageInput> {
        let message = MessageInput {
            text: self.text.clone(),
            attachments: self.attachments.iter().map(|a| a.id.clone()).collect(),
            comments: self.comments.clone(),
            fresh: false,
        };
        (!message.is_empty()).then_some(message)
    }

    /// The command that asks this again.
    pub fn typed(&self) -> String {
        format!("/side {}", self.text).trim_end().to_owned()
    }
}

/// A command of the app itself, typed at the start of a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppCommand {
    /// A new thread in the same project.
    New,
    /// A new thread holding the conversation so far.
    Fork,
    /// A question about the thread, asked beside it. `/side question` asks it at once.
    Side(Ask),
    /// A new session of the agent, in the same thread.
    Clear,
    /// Plan first, or not.
    Plan,
    /// Pick a model. `/model name` picks it by name.
    Model(Option<String>),
    /// How much of the plan of the agent is used.
    UsageLimits,
}

impl AppCommand {
    /// The commands in the order the `/` menu lists them: name, what it does.
    pub const ALL: [(&'static str, Text); 7] = [
        (
            "new",
            text!(
                "Start a new thread in this project",
                "Démarrer un fil dans ce projet"
            ),
        ),
        (
            "fork",
            text!(
                "Fork from the last response",
                "Bifurquer depuis la dernière réponse"
            ),
        ),
        (
            "side",
            text!(
                "Ask about this thread without interrupting it",
                "Poser une question sur ce fil sans l’interrompre"
            ),
        ),
        (
            "clear",
            text!(
                "Start a fresh session; earlier messages stay visible",
                "Repartir d’une session neuve ; les messages restent visibles"
            ),
        ),
        (
            "plan",
            text!("Plan mode for this message", "Mode plan pour ce message"),
        ),
        (
            "model",
            text!(
                "Switch response model for this thread",
                "Changer de modèle de réponse pour ce fil"
            ),
        ),
        (
            "usage-limits",
            text!(
                "Show what is left of your usage limits",
                "Voir ce qui reste de vos limites d’utilisation"
            ),
        ),
    ];

    /// Reads a whole message. Anything else, `/new later` for instance, goes to the agent.
    pub fn parse(text: &str) -> Option<Self> {
        let body = text.trim().strip_prefix('/')?;
        let (name, argument) = match body.split_once(char::is_whitespace) {
            Some((name, rest)) => (name, rest.trim()),
            None => (body, ""),
        };
        match (name, argument) {
            ("new", "") => Some(Self::New),
            ("fork", "") => Some(Self::Fork),
            // `/btw` is its name in some agents.
            ("side" | "btw", question) => Some(Self::Side(Ask {
                text: question.to_owned(),
                ..Ask::default()
            })),
            ("clear", "") => Some(Self::Clear),
            ("plan", "") => Some(Self::Plan),
            ("usage-limits", "") => Some(Self::UsageLimits),
            ("model", "") => Some(Self::Model(None)),
            ("model", argument) => Some(Self::Model(Some(argument.to_owned()))),
            _ => None,
        }
    }
}

/// Whether a message is a command for the agent, such as `/compact` or `/review 12`. A path
/// such as `/src/a.ts` is not one.
pub fn is_command(text: &str) -> bool {
    let word = text.trim_start().split(char::is_whitespace).next();
    word.and_then(|word| word.strip_prefix('/'))
        .is_some_and(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '-'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(ctrl: bool, shift: bool, alt: bool) -> Press {
        Press {
            key: "Enter".into(),
            ctrl,
            shift,
            alt,
            ..Press::default()
        }
    }

    #[test]
    fn enter_sends_and_shift_enter_starts_a_line() {
        let sent = |ctrl, shift, alt| send_of(&enter(ctrl, shift, alt), SendKey::Enter, false);
        assert_eq!(sent(false, false, false), Some(Which::Usual));
        assert_eq!(sent(false, false, true), Some(Which::Other));
        assert_eq!(sent(false, true, false), None);
        // Commands of the catalog.
        assert_eq!(sent(true, false, false), None);
        assert_eq!(sent(true, true, false), None);
    }

    #[test]
    fn with_mod_enter_enter_starts_a_line() {
        let sent = |ctrl, shift, alt| send_of(&enter(ctrl, shift, alt), SendKey::ModEnter, false);
        assert_eq!(sent(true, false, false), Some(Which::Usual));
        assert_eq!(sent(false, false, true), Some(Which::Other));
        assert_eq!(sent(false, false, false), None);
        assert_eq!(sent(false, true, false), None);
        assert_eq!(sent(true, true, false), None);
    }

    #[test]
    fn cmd_is_the_primary_key_on_a_mac_and_the_other_one_is_ignored() {
        let cmd = Press {
            meta: true,
            ..enter(false, false, false)
        };
        assert_eq!(send_of(&cmd, SendKey::ModEnter, true), Some(Which::Usual));
        assert_eq!(send_of(&cmd, SendKey::ModEnter, false), None);
        let ctrl = enter(true, false, false);
        assert_eq!(send_of(&ctrl, SendKey::Enter, true), None);
    }

    #[test]
    fn some_enters_never_send() {
        let plain = enter(false, false, false);
        let composing = Press {
            composing: true,
            ..plain.clone()
        };
        // Safari: the Enter after a composition is already "not composing", with code 229.
        let safari = Press {
            key_code: 229,
            ..plain.clone()
        };
        let held = Press {
            repeat: true,
            ..plain.clone()
        };
        let on_screen = Press {
            on_screen: true,
            ..plain.clone()
        };
        let other = Press {
            key: "a".into(),
            ..plain
        };
        for press in [composing, safari, held, on_screen, other] {
            assert_eq!(send_of(&press, SendKey::Enter, false), None, "{press:?}");
        }
    }

    #[test]
    fn only_a_running_turn_that_can_be_steered_changes_the_delivery() {
        use Delivery::{Queue, Steer};
        use Which::{Other, Usual};
        // Idle: always a plain send.
        assert_eq!(delivery(Usual, false, Steer, true, false), Queue);
        assert_eq!(delivery(Other, false, Steer, true, false), Queue);
        // Running.
        assert_eq!(delivery(Usual, true, Queue, true, false), Queue);
        assert_eq!(delivery(Other, true, Queue, true, false), Steer);
        assert_eq!(delivery(Usual, true, Steer, true, false), Steer);
        assert_eq!(delivery(Other, true, Steer, true, false), Queue);
        // The agent cannot steer, or the message is a command.
        assert_eq!(delivery(Usual, true, Steer, false, false), Queue);
        assert_eq!(delivery(Other, true, Queue, false, false), Queue);
        assert_eq!(delivery(Usual, true, Steer, true, true), Queue);
        assert_eq!(delivery(Other, true, Queue, true, true), Queue);
    }

    #[test]
    fn app_commands_are_whole_messages() {
        assert_eq!(AppCommand::parse("/new"), Some(AppCommand::New));
        assert_eq!(AppCommand::parse("  /fork \n"), Some(AppCommand::Fork));
        assert_eq!(AppCommand::parse("/clear"), Some(AppCommand::Clear));
        assert_eq!(AppCommand::parse("/plan"), Some(AppCommand::Plan));
        assert_eq!(
            AppCommand::parse("/usage-limits"),
            Some(AppCommand::UsageLimits)
        );
        assert_eq!(AppCommand::parse("/model"), Some(AppCommand::Model(None)));
        assert_eq!(
            AppCommand::parse("/model  claude opus "),
            Some(AppCommand::Model(Some("claude opus".into())))
        );
        let asks = |text: &str| {
            AppCommand::Side(Ask {
                text: text.into(),
                ..Ask::default()
            })
        };
        assert_eq!(AppCommand::parse("/side"), Some(asks("")));
        assert_eq!(AppCommand::parse(" /btw\n"), Some(asks("")));
        assert_eq!(
            AppCommand::parse("/side  Pourquoi ?\nEt après ? "),
            Some(asks("Pourquoi ?\nEt après ?"))
        );
        assert_eq!(AppCommand::parse("/btw why"), Some(asks("why")));
        assert_eq!(AppCommand::parse("/sides why"), None);
        // Arguments the command does not take, other commands and plain text go to the agent.
        for text in [
            "/new later",
            "/compact",
            "new",
            "",
            "/",
            "say /new",
            "/Plan",
        ] {
            assert_eq!(AppCommand::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_question_beside_goes_with_its_files_and_comes_back_as_typed() {
        let empty = Ask::default();
        assert_eq!((empty.message(), empty.typed()), (None, "/side".into()));
        let ask = Ask {
            text: "why?".into(),
            ..Ask::default()
        };
        assert_eq!(ask.message().unwrap().text, "why?");
        assert_eq!(ask.typed(), "/side why?");
        assert_eq!(AppCommand::parse(&ask.typed()), Some(AppCommand::Side(ask)));
        // A note alone is something to ask about.
        let note = Ask {
            comments: vec![ReviewComment {
                path: "a.rs".into(),
                start_line: 1,
                end_line: 1,
                excerpt: String::new(),
                text: "Why?".into(),
            }],
            ..Ask::default()
        };
        assert_eq!(note.message().unwrap().comments, note.comments);
    }

    #[test]
    fn commands_start_with_a_slash() {
        assert!(is_command("/compact"));
        assert!(is_command("  /compact"));
        assert!(!is_command("look at /tmp"));
        assert!(!is_command(""));
    }
}
