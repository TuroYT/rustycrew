//! What the user wrote: text, files and review comments. Styles: `styles/thread.css`.

use super::chat::Chat;
use crate::composer::files::format_size;
use crate::net::http::attachment_url;
use crate::ui::{Dialog, Glyph, Icon, IconButton, copy};
use leptos::prelude::*;
use rustycrew_proto::{Attachment, ReviewComment};

/// Beyond either, a message is clipped until opened.
const LONG_LINES: usize = 24;
const LONG_CHARS: usize = 2_000;

fn is_long(text: &str) -> bool {
    text.lines().nth(LONG_LINES).is_some() || text.chars().nth(LONG_CHARS).is_some()
}

/// `src/a.rs:3` or `src/a.rs:3-9`.
pub fn lines_of(comment: &ReviewComment) -> String {
    let (path, start, end) = (&comment.path, comment.start_line, comment.end_line);
    if end > start {
        format!("{path}:{start}-{end}")
    } else {
        format!("{path}:{start}")
    }
}

/// A message of the user, in the conversation.
#[component]
pub fn Said(
    /// Remembers whether a long message is open.
    id: String,
    text: String,
    attachments: Vec<Attachment>,
    comments: Vec<ReviewComment>,
    /// It reached the agent while it was working.
    steered: bool,
) -> impl IntoView {
    let chat = Chat::expect();
    let long = is_long(&text);
    let fold = chat.fold(format!("said {id}"), !long);
    let has_text = !text.trim().is_empty();
    let copied = StoredValue::new(text.clone());
    view! {
        <article class="item said" aria-label="You">
            {steered.then(|| view! { <p class="aside">"Sent while the agent was working"</p> })}
            {has_text.then(|| view! {
                <p class="said-text" class:clipped=move || !fold.open.get() dir="auto">
                    <super::markdown::Linked text/>
                </p>
            })}
            {long.then(|| view! {
                <button type="button" class="more" aria-expanded=move || fold.expanded() on:click=move |_| fold.toggle()>
                    {move || if fold.open.get() { "Show less" } else { "Show all" }}
                </button>
            })}
            <Enclosed attachments comments/>
            {has_text.then(|| view! {
                <span class="said-copy">
                    <IconButton
                        icon=Icon::Copy label="Copy message"
                        on:click=move |_| copy(chat.app, copied.get_value(), "Message")
                    />
                </span>
            })}
        </article>
    }
}

/// The files and comments that came with a message.
#[component]
pub fn Enclosed(attachments: Vec<Attachment>, comments: Vec<ReviewComment>) -> impl IntoView {
    let chat = Chat::expect();
    let has_files = !attachments.is_empty();
    let files = attachments
        .into_iter()
        .map(|file| view! { <File file/> })
        .collect_view();
    let comments = comments
        .into_iter()
        .map(|comment| {
            let place = lines_of(&comment);
            let path = comment.path.clone();
            let open = move |_| chat.open_file(&path, Some(comment.start_line));
            view! {
                <blockquote class="remark">
                    {if chat.app.shell.full_access() {
                        view! { <button type="button" class="file-link mono" on:click=open>{place}</button> }.into_any()
                    } else {
                        view! { <span class="mono">{place}</span> }.into_any()
                    }}
                    {(!comment.excerpt.is_empty()).then(|| view! { <pre>{comment.excerpt}</pre> })}
                    <p dir="auto">{comment.text}</p>
                </blockquote>
            }
        })
        .collect_view();
    view! {
        {has_files.then(|| view! { <ul class="enclosed">{files}</ul> })}
        {comments}
    }
}

#[component]
fn File(file: Attachment) -> impl IntoView {
    let url = attachment_url(&file.id);
    let name = file.name.clone();
    if !file.is_image() {
        let saved_as = name.clone();
        return view! {
            <li>
                <a class="enclosed-file" href=url download=saved_as>
                    <Glyph icon=Icon::File/>
                    <span class="enclosed-name">{name}</span>
                    <small>{format_size(file.size)}</small>
                </a>
            </li>
        }
        .into_any();
    }
    let open = RwSignal::new(false);
    let large = StoredValue::new(url.clone());
    let title = StoredValue::new(name.clone());
    let label = format!("Show {name}");
    view! {
        <li>
            <button type="button" class="enclosed-image" aria-label=label on:click=move |_| open.set(true)>
                <img src=url alt=name loading="lazy"/>
            </button>
            {move || open.get().then(|| view! {
                <Dialog title=title.get_value() size="large" on_close=move |()| open.set(false)>
                    <img class="enclosed-large" src=large.get_value() alt=title.get_value()/>
                </Dialog>
            })}
        </li>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_messages_are_clipped() {
        assert!(!is_long(""));
        assert!(!is_long(&"é".repeat(LONG_CHARS)));
        assert!(is_long(&"é".repeat(LONG_CHARS + 1)));
        assert!(!is_long(&"a\n".repeat(LONG_LINES)));
        assert!(is_long(&"a\n".repeat(LONG_LINES + 1)));
    }

    #[test]
    fn comments_name_their_lines() {
        let mut comment = ReviewComment {
            path: "src/é.rs".into(),
            start_line: 3,
            end_line: 3,
            excerpt: String::new(),
            text: String::new(),
        };
        assert_eq!(lines_of(&comment), "src/é.rs:3");
        comment.end_line = 9;
        assert_eq!(lines_of(&comment), "src/é.rs:3-9");
    }
}
