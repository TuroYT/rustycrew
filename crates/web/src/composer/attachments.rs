//! Files and review comments sent with a message. Styles: `styles/composer.css`.

use super::files::{FileEntry, FileState, format_size, short_name};
use crate::app::use_app;
use crate::net::content::save;
use crate::panel::FileIcon;
use crate::ui::{Dialog, Glyph, Icon, IconButton, Size, Spinner};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::ReviewComment;

/// The files of the message: a tile for each image, then a line for each of the others,
/// with the progress of the upload and a way to try again or remove it.
#[component]
pub fn Attachments(
    files: RwSignal<Vec<FileEntry>>,
    #[prop(into)] on_retry: Callback<u64>,
    #[prop(into)] on_remove: Callback<u64>,
) -> impl IntoView {
    let ids = move || files.with(|files| files.iter().map(|file| file.id).collect::<Vec<_>>());
    let none = move || files.with(Vec::is_empty);
    view! {
        <ul class="attachments" aria-label={t!("Attached files", "Fichiers joints")} hidden=none>
            <For each=ids key=|id| *id let:id>
                <Attachment
                    entry=Memo::new(move |_| files.with(|files| files.iter().find(|f| f.id == id).cloned()))
                    on_retry on_remove
                />
            </For>
        </ul>
    }
}

/// How far the upload is, from 0 to 100.
fn share(sent: u64, size: u64) -> u64 {
    (sent.min(size) * 100).checked_div(size).unwrap_or(0)
}

#[component]
fn Attachment(
    entry: Memo<Option<FileEntry>>,
    on_retry: Callback<u64>,
    on_remove: Callback<u64>,
) -> impl IntoView {
    let is_image =
        Memo::new(move |_| entry.with(|entry| entry.as_ref().is_some_and(FileEntry::is_image)));
    move || {
        if is_image.get() {
            view! { <Tile entry on_retry on_remove/> }.into_any()
        } else {
            view! { <Row entry on_retry on_remove/> }.into_any()
        }
    }
}

/// An image, small and square. Pressing it opens it whole.
#[component]
fn Tile(
    entry: Memo<Option<FileEntry>>,
    on_retry: Callback<u64>,
    on_remove: Callback<u64>,
) -> impl IntoView {
    let app = use_app();
    let source = Memo::new(move |_| {
        entry.with(|entry| {
            let file = entry.as_ref()?;
            match (&file.preview, file.attachment()) {
                (Some(local), _) => Some(local.clone()),
                (None, Some(attachment)) => app.net.picture(&attachment.id).get(),
                (None, None) => None,
            }
        })
    });
    let zoomed = RwSignal::new(false);
    move || {
        let file = entry.get()?;
        let id = file.id;
        let name = file.name.clone();
        let state = match &file.state {
            FileState::Done(_) => ().into_any(),
            FileState::Uploading { sent } => {
                let share = share(*sent, file.size);
                view! { <span class="tile-state" role="status">{format!("{share}%")}</span> }
                    .into_any()
            }
            FileState::Failed(why) => view! {
                <span class="tile-retry">
                    <IconButton
                        icon=Icon::RefreshCw label=t!(format!("Retry upload for {name}. {why}"), format!("Réessayer l’envoi de {name}. {why}"))
                        size=Size::Micro on:click=move |_| on_retry.run(id)
                    />
                </span>
            }
            .into_any(),
        };
        let zoomed_name = StoredValue::new(name.clone());
        Some(view! {
            <li class="tile" class:tile-failed=matches!(file.state, FileState::Failed(_))>
                <button
                    type="button" class="tile-open" aria-label=t!(format!("Preview {name}"), format!("Aperçu de {name}"))
                    data-tip=name.clone() on:click=move |_| zoomed.set(true)
                >
                    <img src=source alt=""/>
                </button>
                {state}
                <button
                    type="button" class="tile-remove" aria-label=t!(format!("Remove {name}"), format!("Retirer {name}"))
                    on:click=move |_| on_remove.run(id)
                >
                    <Glyph icon=Icon::X/>
                </button>
                <Show when=move || zoomed.get()>
                    <Dialog title=zoomed_name.get_value() size="large" on_close=move |()| zoomed.set(false)>
                        <img class="zoomed-image" src=source alt=zoomed_name.get_value()/>
                    </Dialog>
                </Show>
            </li>
        })
    }
}

/// Any other file, on a line of its own.
#[component]
fn Row(
    entry: Memo<Option<FileEntry>>,
    on_retry: Callback<u64>,
    on_remove: Callback<u64>,
) -> impl IntoView {
    let app = use_app();
    let saving = RwSignal::new(false);
    move || {
        let file = entry.get()?;
        let id = file.id;
        let name = file.name.clone();
        let state = match &file.state {
            FileState::Uploading { sent } => {
                let share = share(*sent, file.size);
                view! { <span class="file-state" role="status">{format!("{share}%")}</span> }
                    .into_any()
            }
            FileState::Failed(why) => view! {
                <span class="file-state file-failed" role="alert" data-tip=why.clone()>{t!("Not uploaded", "Non envoyé")}</span>
                <IconButton
                    icon=Icon::RefreshCw label=t!(format!("Retry upload for {name}"), format!("Réessayer l’envoi de {name}")) size=Size::Xs
                    on:click=move |_| on_retry.run(id)
                />
            }
            .into_any(),
            FileState::Done(_) => {
                view! { <span class="file-state">{format_size(file.size)}</span> }.into_any()
            }
        };
        let shown = view! {
            <span class="file-name" dir="auto" data-tip=name.clone()>{short_name(&name, 36)}</span>
        };
        let name_view = match file.attachment().cloned() {
            Some(attachment) => view! {
                <button
                    type="button" class="file-save" aria-label=t!(format!("Download {name}"), format!("Télécharger {name}"))
                    aria-busy=move || saving.get().to_string()
                    on:click=move |_| save(app, attachment.clone(), saving)
                >
                    {shown}
                    <Show when=move || saving.get()><Spinner label={t!("Downloading", "Téléchargement")}/></Show>
                </button>
            }
            .into_any(),
            None => shown.into_any(),
        };
        Some(view! {
            <li class="file-row">
                <FileIcon path=&name/>
                {name_view}
                {state}
                <IconButton
                    icon=Icon::X label=t!(format!("Remove {name}"), format!("Retirer {name}")) size=Size::Xs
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
        <ul class="attachments review-chips" aria-label={t!("Review comments", "Commentaires de relecture")} hidden=none>
            <For each=numbered key=|(at, comment)| (*at, comment.path.clone(), comment.start_line, comment.text.clone()) let:item>
                {
                    let (at, comment) = item;
                    let label = t!(format!("Remove the comment on {}", place(&comment)), format!("Retirer le commentaire sur {}", place(&comment)));
                    view! {
                        <li class="review-chip" data-tip=format!("{}\n\n{}", comment.text, comment.excerpt)>
                            <Glyph icon=Icon::MessageSquare/>
                            <span class="review-place">{place(&comment)}</span>
                            <span class="review-text" dir="auto">
                                {comment.text.lines().next().unwrap_or_default().to_owned()}
                            </span>
                            <IconButton
                                icon=Icon::X label size=Size::Micro on:click=move |_| on_remove.run(at)
                            />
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
    fn the_share_sent_never_passes_the_whole() {
        assert_eq!(share(0, 0), 0);
        assert_eq!(share(1, 3), 33);
        assert_eq!(share(9, 3), 100);
    }

    #[test]
    fn a_comment_names_its_lines() {
        assert_eq!(place(&comment(12, 14)), "src/a.rs:12-14");
        assert_eq!(place(&comment(12, 12)), "src/a.rs:12");
        // A reversed range is shown as one line, not as a backwards one.
        assert_eq!(place(&comment(12, 3)), "src/a.rs:12");
    }
}
