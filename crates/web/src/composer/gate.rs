//! Whether the message can go, and what to tell about the keys.

use super::blocker::Link;
use crate::prefs::SendKey;
use rustycrew_proto::MAX_MESSAGE_CHARS;
use rustycrew_proto::rpc::Delivery;

/// Everything that decides whether Send works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    /// Something in the way that the notice above the field explains.
    pub blocked: bool,
    /// The call for a message is on its way.
    pub sending: bool,
    /// Nothing to send: no text, no finished file, no comment.
    pub empty: bool,
    /// Characters past the limit.
    pub over: usize,
    pub uploading: usize,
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
            1 => "1 character".to_owned(),
            n => format!("{} characters", group_digits(n)),
        };
        return no(Some(format!(
            "The message is {over} over the limit of {}. Shorten it, or attach the long part as a file.",
            group_digits(MAX_MESSAGE_CHARS),
        )));
    }
    if state.uploading > 0 {
        let files = plural(state.uploading, "file is", "files are");
        return no(Some(format!("{files} still uploading. Send when done.")));
    }
    if state.failed > 0 {
        let files = plural(state.failed, "file did", "files did");
        return no(Some(format!(
            "{files} not upload. Try again, or remove it."
        )));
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
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The counter, shown from 80% of the limit on so that it does not nag.
pub fn count_label(chars: usize) -> Option<String> {
    (chars * 5 >= MAX_MESSAGE_CHARS * 4).then(|| {
        format!(
            "{} / {}",
            group_digits(chars),
            group_digits(MAX_MESSAGE_CHARS)
        )
    })
}

/// The keys as written on screen.
fn keys(send_key: SendKey, mac: bool) -> (String, String, String) {
    let primary = if mac { "Cmd" } else { "Ctrl" };
    match send_key {
        SendKey::Enter => (
            "Enter".into(),
            format!("{primary}+Enter"),
            "Shift+Enter".into(),
        ),
        SendKey::ModEnter => (
            format!("{primary}+Enter"),
            format!("{primary}+Shift+Enter"),
            "Enter".into(),
        ),
    }
}

/// One line about the keys, for under the field.
pub fn hint(
    send_key: SendKey,
    mac: bool,
    running: bool,
    can_steer: bool,
    preferred: Delivery,
) -> String {
    let (usual, other, newline) = keys(send_key, mac);
    if !running {
        return format!("{usual} sends, {newline} adds a line");
    }
    if !can_steer {
        return format!("{usual} sends after this turn, {newline} adds a line");
    }
    let (first, second) = match preferred {
        Delivery::Queue => ("after this turn", "right now"),
        Delivery::Steer => ("right now", "after this turn"),
    };
    format!("{usual} sends {first}, {other} sends {second}")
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
            uploading: 0,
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
                uploading: 2,
                ..ready()
            },
            None,
        );
        assert!(
            over.why
                .unwrap()
                .starts_with("The message is 1 character over")
        );
        let uploading = gate(
            State {
                uploading: 1,
                failed: 1,
                ..ready()
            },
            None,
        );
        assert_eq!(
            uploading.why.unwrap(),
            "1 file is still uploading. Send when done."
        );
        let uploading = gate(
            State {
                uploading: 3,
                ..ready()
            },
            None,
        );
        assert_eq!(
            uploading.why.unwrap(),
            "3 files are still uploading. Send when done."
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
    fn a_file_still_uploading_explains_itself_even_with_no_text() {
        let state = State {
            empty: true,
            uploading: 1,
            ..ready()
        };
        assert!(gate(state, None).why.is_some());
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

    #[test]
    fn the_counter_appears_at_eighty_percent_exactly() {
        let at = MAX_MESSAGE_CHARS * 4 / 5;
        assert_eq!(count_label(at - 1), None);
        assert_eq!(count_label(at).unwrap(), "96,000 / 120,000");
        assert_eq!(
            count_label(MAX_MESSAGE_CHARS + 1).unwrap(),
            "120,001 / 120,000"
        );
        assert_eq!(count_label(0), None);
    }

    #[test]
    fn the_hint_follows_the_keys_and_the_turn() {
        let said = |key, running, steer, preferred| hint(key, false, running, steer, preferred);
        assert_eq!(
            said(SendKey::Enter, false, true, Delivery::Queue),
            "Enter sends, Shift+Enter adds a line"
        );
        assert_eq!(
            said(SendKey::ModEnter, false, true, Delivery::Queue),
            "Ctrl+Enter sends, Enter adds a line"
        );
        assert_eq!(
            said(SendKey::Enter, true, true, Delivery::Queue),
            "Enter sends after this turn, Ctrl+Enter sends right now"
        );
        assert_eq!(
            said(SendKey::Enter, true, true, Delivery::Steer),
            "Enter sends right now, Ctrl+Enter sends after this turn"
        );
        assert_eq!(
            said(SendKey::Enter, true, false, Delivery::Steer),
            "Enter sends after this turn, Shift+Enter adds a line"
        );
        assert_eq!(
            hint(SendKey::ModEnter, true, true, true, Delivery::Queue),
            "Cmd+Enter sends after this turn, Cmd+Shift+Enter sends right now"
        );
    }
}
