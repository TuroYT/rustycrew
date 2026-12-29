//! Whether the message can go, and why not.

use super::blocker::Link;
use rustycrew_i18n::{one, t};
use rustycrew_proto::MAX_MESSAGE_CHARS;

/// Everything that decides whether Send works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    /// Something in the way that the notice above the field explains.
    pub blocked: bool,
    /// The call for a message is on its way.
    pub sending: bool,
    /// Nothing to send: no text, no file, no comment. A file on its way counts: the message
    /// then waits for it.
    pub empty: bool,
    /// Characters past the limit.
    pub over: usize,
    pub failed: usize,
    pub link: Link,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gate {
    pub can_send: bool,
    /// What to say next to the button, when the reason is not obvious.
    pub why: Option<String>,
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

pub fn gate(state: State, link_note: Option<&str>) -> Gate {
    let no = |why: Option<String>| Gate {
        can_send: false,
        why,
    };
    if state.blocked || state.sending {
        return no(None);
    }
    if state.over > 0 {
        let over = match state.over {
            1 => t!("1 character", "1 caractère").to_owned(),
            n => t!(
                format!("{} characters", group_digits(n)),
                format!("{} caractères", group_digits(n))
            ),
        };
        return no(Some(t!(
            format!(
                "The message is {over} over the limit of {}. Shorten it, or attach the long part as a file.",
                group_digits(MAX_MESSAGE_CHARS),
            ),
            format!(
                "Le message dépasse de {over} la limite de {}. Raccourcissez-le, ou joignez la partie longue en fichier.",
                group_digits(MAX_MESSAGE_CHARS),
            )
        )));
    }
    if state.failed > 0 {
        let failed = state.failed;
        let words = t!(
            {
                let files = plural(failed, "file did", "files did");
                format!("{files} not upload. Try again, or remove it.")
            },
            if one(failed) {
                format!("{failed} fichier n’a pas été envoyé. Réessayez, ou retirez-le.")
            } else {
                format!("{failed} fichiers n’ont pas été envoyés. Réessayez, ou retirez-les.")
            }
        );
        return no(Some(words));
    }
    if state.empty {
        return no(None);
    }
    if state.link != Link::Up {
        return no(link_note.map(str::to_owned));
    }
    Gate {
        can_send: true,
        why: None,
    }
}

/// `120000` as `120,000`.
pub fn group_digits(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(t!(',', '\u{202f}'));
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> State {
        State {
            blocked: false,
            sending: false,
            empty: false,
            over: 0,
            failed: 0,
            link: Link::Up,
        }
    }

    #[test]
    fn a_ready_message_goes() {
        assert_eq!(
            gate(ready(), None),
            Gate {
                can_send: true,
                why: None
            }
        );
    }

    #[test]
    fn what_is_obvious_is_not_explained() {
        for state in [
            State {
                blocked: true,
                over: 5,
                ..ready()
            },
            State {
                sending: true,
                ..ready()
            },
            State {
                empty: true,
                ..ready()
            },
        ] {
            assert_eq!(
                gate(state, Some("x")),
                Gate {
                    can_send: false,
                    why: None
                }
            );
        }
    }

    #[test]
    fn the_limits_are_explained_in_order() {
        let over = gate(
            State {
                over: 1,
                failed: 1,
                ..ready()
            },
            None,
        );
        assert!(
            over.why
                .unwrap()
                .starts_with("The message is 1 character over")
        );
        let failed = gate(
            State {
                failed: 1,
                ..ready()
            },
            None,
        );
        assert_eq!(
            failed.why.unwrap(),
            "1 file did not upload. Try again, or remove it."
        );
        let failed = gate(
            State {
                failed: 2,
                ..ready()
            },
            None,
        );
        assert_eq!(
            failed.why.unwrap(),
            "2 files did not upload. Try again, or remove it."
        );
    }

    #[test]
    fn a_lost_connection_is_explained_only_when_there_is_something_to_send() {
        let down = State {
            link: Link::Down,
            ..ready()
        };
        let said = gate(down, Some("Offline."));
        assert_eq!(
            (said.can_send, said.why.as_deref()),
            (false, Some("Offline."))
        );
        let nothing = State {
            empty: true,
            ..down
        };
        assert_eq!(gate(nothing, Some("Offline.")).why, None);
    }

    #[test]
    fn numbers_are_grouped_by_three() {
        for (number, text) in [
            (0, "0"),
            (999, "999"),
            (1000, "1,000"),
            (120_000, "120,000"),
            (1_234_567, "1,234,567"),
        ] {
            assert_eq!(group_digits(number), text);
        }
    }
}
