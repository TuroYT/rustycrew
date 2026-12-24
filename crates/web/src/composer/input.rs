//! What a key does in the message field, and what a typed command means.

use crate::prefs::SendKey;
use rustycrew_proto::rpc::Delivery;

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
        }
    }
}

/// Which way of delivering a message a key asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// The one chosen in the preferences.
    Usual,
    /// The other one.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Send(Which),
    /// The key is plain text for the field.
    Type,
}

/// Reads an Enter key. `mac` says whether Cmd, not Ctrl, is the primary modifier.
///
/// - `SendKey::Enter`: Enter sends, Shift+Enter starts a line. Mod+Enter and Alt+Enter send
///   the other way.
/// - `SendKey::ModEnter`: Mod+Enter sends, Enter starts a line. Mod+Shift+Enter and
///   Alt+Enter send the other way.
pub fn classify(press: &Press, send_key: SendKey, mac: bool) -> Action {
    if press.key != "Enter" || press.composing || press.key_code == 229 {
        return Action::Type;
    }
    let primary = if mac { press.meta } else { press.ctrl };
    let stray = if mac { press.ctrl } else { press.meta };
    if stray {
        return Action::Type;
    }
    match (send_key, primary, press.shift, press.alt) {
        (SendKey::Enter, false, false, false) => Action::Send(Which::Usual),
        (SendKey::Enter, true, false, false) => Action::Send(Which::Other),
        (SendKey::Enter, false, false, true) => Action::Send(Which::Other),
        (SendKey::ModEnter, true, false, false) => Action::Send(Which::Usual),
        (SendKey::ModEnter, true, true, false) => Action::Send(Which::Other),
        (SendKey::ModEnter, false, false, true) => Action::Send(Which::Other),
        _ => Action::Type,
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

/// A command of the app itself, typed at the start of a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppCommand {
    /// A new thread in the same project.
    New,
    /// A new thread holding the conversation so far.
    Fork,
    /// Plan first, or not.
    Plan,
    /// Pick a model. `/model name` picks it by name.
    Model(Option<String>),
}

impl AppCommand {
    /// The commands in the order the `/` menu lists them: name, what it does.
    pub const ALL: [(&'static str, &'static str); 4] = [
        ("new", "Start a new thread in this project"),
        ("fork", "Continue the conversation so far in a new thread"),
        ("plan", "Plan first, or not"),
        ("model", "Choose the model"),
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
            ("plan", "") => Some(Self::Plan),
            ("model", "") => Some(Self::Model(None)),
            ("model", argument) => Some(Self::Model(Some(argument.to_owned()))),
            _ => None,
        }
    }
}

/// Whether a message starts with a slash, which makes it a command for the agent.
pub fn is_command(text: &str) -> bool {
    text.trim_start().starts_with('/')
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
        let key = SendKey::Enter;
        assert_eq!(
            classify(&enter(false, false, false), key, false),
            Action::Send(Which::Usual)
        );
        assert_eq!(
            classify(&enter(false, true, false), key, false),
            Action::Type
        );
        assert_eq!(
            classify(&enter(true, false, false), key, false),
            Action::Send(Which::Other)
        );
        assert_eq!(
            classify(&enter(false, false, true), key, false),
            Action::Send(Which::Other)
        );
        assert_eq!(
            classify(&enter(true, true, false), key, false),
            Action::Type
        );
    }

    #[test]
    fn with_mod_enter_enter_starts_a_line() {
        let key = SendKey::ModEnter;
        assert_eq!(
            classify(&enter(false, false, false), key, false),
            Action::Type
        );
        assert_eq!(
            classify(&enter(false, true, false), key, false),
            Action::Type
        );
        assert_eq!(
            classify(&enter(true, false, false), key, false),
            Action::Send(Which::Usual)
        );
        assert_eq!(
            classify(&enter(true, true, false), key, false),
            Action::Send(Which::Other)
        );
        assert_eq!(
            classify(&enter(false, false, true), key, false),
            Action::Send(Which::Other)
        );
    }

    #[test]
    fn cmd_is_the_primary_key_on_a_mac_and_the_other_one_is_ignored() {
        let cmd = Press {
            key: "Enter".into(),
            meta: true,
            ..Press::default()
        };
        assert_eq!(
            classify(&cmd, SendKey::ModEnter, true),
            Action::Send(Which::Usual)
        );
        assert_eq!(classify(&cmd, SendKey::ModEnter, false), Action::Type);
        let ctrl = enter(true, false, false);
        assert_eq!(classify(&ctrl, SendKey::Enter, true), Action::Type);
    }

    #[test]
    fn a_composing_input_method_keeps_its_enter() {
        let composing = Press {
            composing: true,
            ..enter(false, false, false)
        };
        assert_eq!(classify(&composing, SendKey::Enter, false), Action::Type);
        // Safari: the Enter after a composition is already "not composing", with code 229.
        let safari = Press {
            key_code: 229,
            ..enter(false, false, false)
        };
        assert_eq!(classify(&safari, SendKey::Enter, false), Action::Type);
        let other = Press {
            key: "a".into(),
            ..Press::default()
        };
        assert_eq!(classify(&other, SendKey::Enter, false), Action::Type);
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
        assert_eq!(AppCommand::parse("/plan"), Some(AppCommand::Plan));
        assert_eq!(AppCommand::parse("/model"), Some(AppCommand::Model(None)));
        assert_eq!(
            AppCommand::parse("/model  claude opus "),
            Some(AppCommand::Model(Some("claude opus".into())))
        );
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
    fn commands_start_with_a_slash() {
        assert!(is_command("/compact"));
        assert!(is_command("  /compact"));
        assert!(!is_command("look at /tmp"));
        assert!(!is_command(""));
    }
}
