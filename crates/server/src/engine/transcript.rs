//! A bounded copy of the conversation, for an agent that was not there: after a revert,
//! a fork or a change of agent.

use super::{Reply, limits::cut_middle, message::comments};
use crate::{Shared, util::internal};
use rustycrew_proto::*;

/// About 16,000 tokens.
const BUDGET: usize = 64 * 1024;
/// Most bytes of one message, so that a single one cannot push out all others.
const MESSAGE: usize = 8 * 1024;

const INTRO: &str = "The conversation so far, held with another agent session in this same folder. \
Files are in the state it left them. Use it as context and do not answer it again.";

const MAIN: &str = "The main thread so far. Its last answer may be unfinished. Use it as \
context and do not answer it again.";

/// What was said before `turn`. `None` when nothing was.
pub(super) async fn before(
    app: &Shared,
    thread: &ThreadId,
    turn: &TurnId,
) -> Reply<Option<String>> {
    Ok(own(app, thread, turn).await?.0)
}

/// The same, and whether the user asked for a new session meanwhile.
pub(super) async fn own(
    app: &Shared,
    thread: &ThreadId,
    turn: &TurnId,
) -> Reply<(Option<String>, bool)> {
    let mut messages = app.store.messages(thread).await.map_err(internal)?;
    messages.retain(|item| item.turn_id.as_ref() != Some(turn) && item.parent_id.is_none());
    let fresh = messages.iter().any(starts_session);
    Ok((render(session(&messages), BUDGET), fresh))
}

/// What was said in the thread that a side conversation is about.
pub(super) async fn of_main(app: &Shared, thread: &ThreadId) -> Reply<Option<String>> {
    let mut messages = app.store.messages(thread).await.map_err(internal)?;
    messages.retain(|item| item.parent_id.is_none());
    let said = excerpt(session(&messages), BUDGET);
    Ok(said.map(|said| format!("<main_thread>\n{MAIN}\n\n{said}\n</main_thread>")))
}

fn starts_session(item: &Item) -> bool {
    matches!(item.body, ItemBody::User { fresh: true, .. })
}

/// The messages since the user last asked for a new session.
fn session(messages: &[Item]) -> &[Item] {
    let first = messages.iter().rposition(starts_session).unwrap_or(0);
    &messages[first..]
}

fn render(messages: &[Item], budget: usize) -> Option<String> {
    let said = excerpt(messages, budget)?;
    Some(format!(
        "<earlier_conversation>\n{INTRO}\n\n{said}\n</earlier_conversation>"
    ))
}

/// The first message and as many of the newest as fit. `None` when nothing was said.
pub(super) fn excerpt(messages: &[Item], budget: usize) -> Option<String> {
    let messages: Vec<String> = messages.iter().filter_map(message).collect();
    let (first, rest) = messages.split_first()?;
    // The first message says what the work is about. Then the newest matter most.
    let mut left = budget.saturating_sub(first.len());
    let kept = rest
        .iter()
        .rev()
        .take_while(|text| {
            let fits = text.len() <= left;
            left = left.saturating_sub(text.len());
            fits
        })
        .count();
    let omitted = rest.len() - kept;
    let mut parts = vec![first.clone()];
    if omitted > 0 {
        parts.push(format!("[messages left out: {omitted}]"));
    }
    parts.extend_from_slice(&rest[omitted..]);
    Some(parts.join("\n\n"))
}

fn message(item: &Item) -> Option<String> {
    let (who, mut text, attachments) = match &item.body {
        // It went back to the queue, and is told again from there.
        ItemBody::User {
            state: MessageState::Cancelled,
            ..
        } => return None,
        ItemBody::User {
            text, attachments, ..
        } => ("User", text.trim().to_owned(), attachments.as_slice()),
        ItemBody::Assistant { text, .. } => ("Assistant", text.trim().to_owned(), [].as_slice()),
        _ => return None,
    };
    if let ItemBody::User {
        comments: notes, ..
    } = &item.body
        && !notes.is_empty()
    {
        text = format!("{text}\n{}", comments(notes));
    }
    let mut message = cut_middle(&text, MESSAGE).unwrap_or(text);
    for attachment in attachments {
        message.push_str(&format!("\n[attached: {}]", attachment.name));
    }
    (!message.is_empty()).then(|| format!("{who}: {}", message.trim_start()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(user: bool, text: &str) -> Item {
        let text = text.to_owned();
        Item {
            id: "i".into(),
            turn_id: None,
            parent_id: None,
            ordinal: 0,
            created_at: 0,
            ended_at: None,
            body: if user {
                ItemBody::User {
                    text,
                    attachments: Vec::new(),
                    comments: Vec::new(),
                    state: MessageState::Sent,
                    fresh: false,
                }
            } else {
                ItemBody::Assistant {
                    text,
                    streaming: false,
                }
            },
        }
    }

    #[test]
    fn a_new_session_knows_nothing_of_the_one_before() {
        let fresh = |text| {
            let mut item = item(true, text);
            if let ItemBody::User { fresh, .. } = &mut item.body {
                *fresh = true;
            }
            item
        };
        let first = |messages: &[Item]| {
            let kept = session(messages);
            (kept.len(), kept.first().and_then(message))
        };
        assert_eq!(first(&[]), (0, None));
        let old = [item(true, "a"), item(false, "b")];
        assert_eq!(first(&old), (2, Some("User: a".into())));
        let [a, b] = old;
        let all = [a, fresh("c"), b, fresh("d"), item(false, "e")];
        assert_eq!(first(&all), (2, Some("User: d".into())));
        assert_eq!(first(&all[..1]), (1, Some("User: a".into())));
        assert_eq!(first(&all[..2]), (1, Some("User: c".into())));
    }

    #[test]
    fn nothing_said_is_no_transcript() {
        assert_eq!(render(&[], BUDGET), None);
        assert_eq!(render(&[item(false, "  ")], BUDGET), None);
    }

    #[test]
    fn a_message_made_of_comments_is_kept() {
        let mut message = item(true, "");
        if let ItemBody::User { comments, .. } = &mut message.body {
            comments.push(ReviewComment {
                path: "a.rs".into(),
                start_line: 2,
                end_line: 2,
                excerpt: "let x;".into(),
                text: "Why?".into(),
            });
        }
        let text = render(&[message], BUDGET).unwrap();
        assert!(text.contains("User: Review comments:\n\na.rs, line 2:\n> let x;\nWhy?"));
    }

    #[test]
    fn one_message_is_kept_even_over_budget() {
        let text = render(&[item(true, "hello")], 1).unwrap();
        assert!(text.contains("User: hello\n</earlier"));
    }

    #[test]
    fn the_first_and_the_newest_messages_stay() {
        let messages = [
            item(true, "goal"),
            item(false, "old"),
            item(true, "é"),
            item(false, "new"),
        ];
        // "User: goal" 10, "User: é" 8, "Assistant: new" 14.
        let all = render(&messages, 10 + 8 + 14 + 14).unwrap();
        assert!(all.contains("old") && !all.contains("left out"));
        let some = render(&messages, 10 + 8 + 14 + 13).unwrap();
        assert!(some.contains("goal\n\n[messages left out: 1]\n\nUser: é\n\nAssistant: new"));
        let few = render(&messages, 10 + 8 + 13).unwrap();
        assert!(few.contains("[messages left out: 2]"));
    }
}
