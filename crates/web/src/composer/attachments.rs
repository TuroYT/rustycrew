//! Files and review comments sent with a message. Styles: `styles/composer.css`.

use super::files::{FileEntry, FileState, format_size, short_name};
use crate::net::http::attachment_url;
use crate::ui::{Glyph, Icon, IconButton};
use leptos::prelude::*;
use rustycrew_proto::ReviewComment;

/// The files of the message: a thumbnail for each image and a chip for the others, with
/// the progress of its upload and a way to try again or remove it.
#[component]
pub fn Attachments(
    files: RwSignal<Vec<FileEntry>>,
    #[prop(into)] on_retry: Callback<u64>,
    #[prop(into)] on_remove: Callback<u64>,
) -> impl IntoView {
    let ids = move || files.with(|files| files.iter().map(|file| file.id).collect::<Vec<_>>());
    let none = move || files.with(Vec::is_empty);
    view! {
        <ul class="attachments" aria-label="Attached files" hidden=none>
            <For each=ids key=|id| *id let:id>
                <Attachment
                    entry=Memo::new(move |_| files.with(|files| files.iter().find(|f| f.id == id).cloned()))
                    on_retry on_remove
                />
            </For>
        </ul>
    }
}

fn source(file: &FileEntry) -> String {
    match (&file.preview, file.attachment()) {
        (Some(local), _) => local.clone(),
        (None, Some(attachment)) => attachment_url(&attachment.id),
        (None, None) => String::new(),
    }
}

#[component]
fn Attachment(
    entry: Memo<Option<FileEntry>>,
    on_retry: Callback<u64>,
    on_remove: Callback<u64>,
) -> impl IntoView {
    move || {
        let file = entry.get()?;
        let id = file.id;
        let name = file.name.clone();
        let size = format_size(file.size);
        let state = match &file.state {
            FileState::Uploading { sent } => {
                let share = ((*sent).min(file.size) * 100)
                    .checked_div(file.size)
                    .unwrap_or(0);
                view! {
                    <span class="attachment-state" role="status">{format!("Uploading, {share}%")}</span>
                    <span class="attachment-bar" aria-hidden="true">
                        <span style:width=format!("{share}%")></span>
                    </span>
                }
                .into_any()
            }
            FileState::Failed(message) => {
                let message = message.clone();
                view! {
                    <span class="attachment-state attachment-failed" role="alert" data-tip=message.clone()>
                        "Not uploaded"
                    </span>
                    <button type="button" class="attachment-retry" on:click=move |_| on_retry.run(id)>
                        "Try again"
                    </button>
                }
                .into_any()
            }
            FileState::Done(_) => {
                view! { <span class="attachment-state">{size.clone()}</span> }.into_any()
            }
        };
        let label = format!("Remove {name}");
        let body = if file.is_image() {
            let alt = format!("Image {name}");
            view! { <img class="attachment-thumb" src=source(&file) alt=alt/> }.into_any()
        } else {
            view! { <span class="attachment-icon"><Glyph icon=Icon::File/></span> }.into_any()
        };
        let named = view! {
            <span class="attachment-name" dir="auto" data-tip=name.clone()>{short_name(&name, 28)}</span>
        };
        let content = view! {
            {body}
            <span class="attachment-text">{named}{state}</span>
        };
        let finished = file
            .attachment()
            .map(|attachment| attachment_url(&attachment.id));
        Some(view! {
            <li class="attachment" class:attachment-image=file.is_image()>
                {match finished {
                    Some(url) => view! {
                        <a class="attachment-open" href=url target="_blank" rel="noopener">{content}</a>
                    }.into_any(),
                    None => view! { <span class="attachment-open">{content}</span> }.into_any(),
                }}
                <IconButton
                    icon=Icon::Close label=label
                    on:click=move |_| on_remove.run(id)
                />
            </li>
        })
    }
}

/// `src/main.rs:12-14`, or `:12` for one line.
pub fn place(comment: &ReviewComment) -> String {
    if comment.end_line > comment.start_line {
        format!(
            "{}:{}-{}",
            comment.path, comment.start_line, comment.end_line
        )
    } else {
        format!("{}:{}", comment.path, comment.start_line)
    }
}

/// The notes on the diff that go with the message.
#[component]
pub fn ReviewChips(
    comments: RwSignal<Vec<ReviewComment>>,
    #[prop(into)] on_remove: Callback<usize>,
) -> impl IntoView {
    let none = move || comments.with(Vec::is_empty);
    let numbered = move || comments.get().into_iter().enumerate().collect::<Vec<_>>();
    view! {
        <ul class="attachments" aria-label="Review comments" hidden=none>
            <For each=numbered key=|(at, comment)| (*at, comment.path.clone(), comment.start_line, comment.text.clone()) let:item>
                {
                    let (at, comment) = item;
                    let tip = format!("{}\n\n{}", comment.text, comment.excerpt);
                    let label = format!("Remove the comment on {}", place(&comment));
                    view! {
                        <li class="attachment attachment-comment">
                            <span class="attachment-open" data-tip=tip>
                                <span class="attachment-icon"><Glyph icon=Icon::Comment/></span>
                                <span class="attachment-text">
                                    <span class="attachment-name mono">{place(&comment)}</span>
                                    <span class="attachment-state" dir="auto">
                                        {super::files::short_name(comment.text.lines().next().unwrap_or_default(), 40)}
                                    </span>
                                </span>
                            </span>
                            <IconButton icon=Icon::Close label=label on:click=move |_| on_remove.run(at)/>
                        </li>
                    }
                }
            </For>
        </ul>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(start: u32, end: u32) -> ReviewComment {
        ReviewComment {
            path: "src/a.rs".into(),
            start_line: start,
            end_line: end,
            excerpt: String::new(),
            text: String::new(),
        }
    }

    #[test]
    fn a_comment_names_its_lines() {
        assert_eq!(place(&comment(12, 14)), "src/a.rs:12-14");
        assert_eq!(place(&comment(12, 12)), "src/a.rs:12");
        // A reversed range is shown as one line, not as a backwards one.
        assert_eq!(place(&comment(12, 3)), "src/a.rs:12");
    }
}
