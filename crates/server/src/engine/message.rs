//! What the user wrote: checking it, and turning it into a prompt.

use super::{Reply, invalid};
use crate::{
    Config, Shared,
    util::{first_chars, internal, new_id, now},
};
use rustycrew_agents::{Prompt, PromptImage};
use rustycrew_proto::*;
use std::fmt::Write;

/// The Claude API refuses images above 5 MB once they are base64. Larger ones are given
/// as a path only.
const MAX_INLINE_IMAGE: u64 = 3_700_000;
const MAX_EXCERPT_CHARS: usize = 4_000;

/// Checks a message and looks up its attachments.
pub(super) async fn check(app: &Shared, message: MessageInput) -> Reply<QueuedMessage> {
    if message.is_empty() {
        return invalid("Write a message first.");
    }
    check_length(&message.text)?;
    if message.attachments.len() > MAX_ATTACHMENTS {
        return invalid(format!(
            "A message can have at most {MAX_ATTACHMENTS} attachments."
        ));
    }
    let attachments = app
        .store
        .attachments(&message.attachments)
        .await
        .map_err(internal)?;
    if attachments.len() < message.attachments.len() {
        return invalid("An attachment is no longer on the server. Remove it and attach it again.");
    }
    Ok(QueuedMessage {
        id: new_id("msg").into(),
        text: message.text,
        attachments,
        comments: message.comments,
        fresh: message.fresh,
        created_at: now(),
    })
}

pub(super) fn check_length(text: &str) -> Reply<()> {
    let length = text.chars().count();
    if length > MAX_MESSAGE_CHARS {
        return invalid(format!(
            "This message has {length} characters. The limit is {MAX_MESSAGE_CHARS}. Attach the text as a file instead."
        ));
    }
    Ok(())
}

/// The prompt for a message. `earlier` is what a new agent has to know about the
/// conversation so far.
pub(super) async fn prompt(
    config: &Config,
    message: &QueuedMessage,
    images: bool,
    earlier: Option<String>,
) -> Prompt {
    let mut prompt = Prompt {
        text: text(config, message, earlier),
        images: Vec::new(),
    };
    if !images {
        return prompt;
    }
    for attachment in &message.attachments {
        if !attachment.is_image() || attachment.size > MAX_INLINE_IMAGE {
            continue;
        }
        match tokio::fs::read(config.attachment(&attachment.id)).await {
            Ok(data) => prompt.images.push(PromptImage {
                mime: attachment.mime.clone(),
                data,
            }),
            Err(error) => tracing::warn!(id = %attachment.id, "an image cannot be read: {error}"),
        }
    }
    prompt
}

/// The user's own words come first: agents look for their slash commands there.
fn text(config: &Config, message: &QueuedMessage, earlier: Option<String>) -> String {
    let mut parts = vec![message.text.clone()];
    if !message.comments.is_empty() {
        parts.push(comments(&message.comments));
    }
    if !message.attachments.is_empty() {
        parts.push(files(config, &message.attachments));
    }
    if let Some(earlier) = earlier {
        let is_command = message.text.starts_with('/');
        parts.insert(if is_command { 1 } else { 0 }, earlier);
    }
    parts.retain(|part| !part.trim().is_empty());
    parts.join("\n\n")
}

pub(super) fn comments(comments: &[ReviewComment]) -> String {
    let mut text = String::from("Review comments:\n");
    for comment in comments {
        let (first, last) = (comment.start_line, comment.end_line);
        let lines = if first == last {
            format!("line {first}")
        } else {
            format!("lines {first}-{last}")
        };
        // Writing to a string cannot fail.
        let _ = writeln!(text, "\n{}, {lines}:", comment.path);
        let excerpt = first_chars(&comment.excerpt, MAX_EXCERPT_CHARS);
        for line in excerpt.lines() {
            let _ = writeln!(text, "> {line}");
        }
        if excerpt.len() < comment.excerpt.len() {
            text.push_str("> […]\n");
        }
        let _ = writeln!(text, "{}", comment.text.trim());
    }
    text.truncate(text.trim_end().len());
    text
}

fn files(config: &Config, attachments: &[Attachment]) -> String {
    let mut text = String::from("Attached files:");
    for attachment in attachments {
        let path = config.attachment(&attachment.id);
        let path = std::path::absolute(&path).unwrap_or(path);
        let _ = write!(
            text,
            "\n- {} ({}, {})",
            path.display(),
            attachment.name,
            attachment.mime
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::new("/data".into(), ([127, 0, 0, 1], 0).into())
    }

    fn message(text: &str) -> QueuedMessage {
        QueuedMessage {
            id: "m".into(),
            text: text.into(),
            attachments: Vec::new(),
            comments: Vec::new(),
            fresh: false,
            created_at: 0,
        }
    }

    #[test]
    fn comments_and_files_follow_the_text() {
        let mut message = message("Fix these");
        message.comments = vec![
            ReviewComment {
                path: "src/a.rs".into(),
                start_line: 3,
                end_line: 4,
                excerpt: "let a = 1;\nlet é = 2;".into(),
                text: "Rename \n".into(),
            },
            ReviewComment {
                path: "b".into(),
                start_line: 9,
                end_line: 9,
                excerpt: String::new(),
                text: "Why?".into(),
            },
        ];
        message.attachments = vec![Attachment {
            id: "att_1".into(),
            name: "log.txt".into(),
            mime: "text/plain".into(),
            size: 3,
        }];
        let file = std::path::absolute(config().attachment(&"att_1".into())).unwrap();
        assert_eq!(
            text(&config(), &message, None),
            format!(
                "Fix these\n\nReview comments:\n\nsrc/a.rs, lines 3-4:\n> let a = 1;\n> let é = 2;\nRename\n\n\
             b, line 9:\nWhy?\n\nAttached files:\n- {} (log.txt, text/plain)",
                file.display()
            )
        );
    }

    #[test]
    fn long_excerpts_are_cut_between_characters() {
        let comment = |chars| ReviewComment {
            path: "a".into(),
            start_line: 1,
            end_line: 1,
            excerpt: "é".repeat(chars),
            text: "x".into(),
        };
        let cut = |chars| comments(&[comment(chars)]).contains("[…]");
        assert!(!cut(MAX_EXCERPT_CHARS));
        assert!(cut(MAX_EXCERPT_CHARS + 1));
    }

    #[test]
    fn earlier_conversation_never_hides_a_slash_command() {
        let earlier = || Some("EARLIER".to_owned());
        assert_eq!(text(&config(), &message("go"), earlier()), "EARLIER\n\ngo");
        assert_eq!(
            text(&config(), &message("/review a"), earlier()),
            "/review a\n\nEARLIER"
        );
    }

    #[test]
    fn length_is_counted_in_characters() {
        assert!(check_length(&"é".repeat(MAX_MESSAGE_CHARS)).is_ok());
        assert!(check_length(&"é".repeat(MAX_MESSAGE_CHARS + 1)).is_err());
    }
}
