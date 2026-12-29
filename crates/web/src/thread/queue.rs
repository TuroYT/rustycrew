//! Messages waiting for the running turn to end, as they will look once sent. Styles:
//! `styles/thread.css`.

use super::chat::Chat;
use super::images::{Picture, Pictures};
use super::message::Lite;
use crate::clock::Timestamp;
use crate::composer::{cancel_queued_edit, edit_queued, queued_edit};
use crate::ui::{Button, Glyph, Icon, IconButton, InlineButton, Kind, Size};
use leptos::prelude::*;
use rustycrew_i18n::{one, t};
use rustycrew_proto::rpc::{QueueMove, QueueRemove, QueueSendNow};
use rustycrew_proto::{Attachment, QueuedId, QueuedMessage};

/// Beyond this many, the last ones are behind a button.
const SHOWN: usize = 3;

/// `2 files, 1 comment`: what comes along that its text does not show.
fn enclosed(message: &QueuedMessage) -> Option<String> {
    let count = |n: usize, singular: &str, plural: &str| {
        let noun = if one(n) { singular } else { plural };
        (n != 0).then(|| format!("{n} {noun}"))
    };
    let files = message.attachments.iter().filter(|file| !file.is_image());
    let parts: Vec<String> = [
        count(
            files.count(),
            t!("file", "fichier"),
            t!("files", "fichiers"),
        ),
        count(
            message.comments.len(),
            t!("comment", "commentaire"),
            t!("comments", "commentaires"),
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Where a message goes to come one place earlier or later: before the message named, or
/// last. `None` when it is already there.
fn step(ids: &[QueuedId], id: &QueuedId, down: bool) -> Option<Option<QueuedId>> {
    let at = ids.iter().position(|known| known == id)?;
    if down {
        (at + 1 < ids.len()).then(|| ids.get(at + 2).cloned())
    } else {
        at.checked_sub(1).map(|before| Some(ids[before].clone()))
    }
}

/// How many show while the rest is folded.
fn visible(count: usize, all: bool) -> usize {
    if all || count <= SHOWN {
        count
    } else {
        SHOWN - 1
    }
}

/// The queue, in the order it will be sent.
#[component]
pub fn Queue() -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let queue = RwSignal::from(chat.state().queue);
    let all = RwSignal::new(false);
    let count = Memo::new(move |_| queue.with(Vec::len));
    let shown = move || {
        queue.with(|queue| {
            let count = visible(queue.len(), all.get());
            queue[..count].to_vec()
        })
    };
    app.commands.on("queue.steer", move || {
        if let Some(first) = queue.with_untracked(|queue| queue.first().map(|m| m.id.clone())) {
            send_now(chat, first);
        }
    });
    app.commands.on("queue.edit", move || {
        if let Some(last) = queue.with_untracked(|queue| queue.last().cloned()) {
            edit_queued(app, &chat.id(), &last);
        }
    });
    view! {
        <Show when=move || count.get() != 0>
            <section class="queue" aria-label=t!("Queued messages", "Messages en file")>
                <ol>
                    // An edited message is drawn again.
                    <For each=shown key=|message| (message.id.clone(), message.text.clone()) let:message>
                        <Queued message queue/>
                    </For>
                </ol>
                <Show when=move || { count.get() > SHOWN }>
                    <Button
                        kind=Kind::GhostMuted size=Size::Xs
                        on:click=move |_| all.update(|all| *all = !*all)
                    >
                        {move || if all.get() {
                            t!("Show fewer", "Afficher moins").to_owned()
                        } else {
                            t!(format!("Show all {} queued", count.get()), format!("Afficher les {} en file", count.get()))
                        }}
                    </Button>
                </Show>
            </section>
        </Show>
    }
}

fn send_now(chat: Chat, id: QueuedId) {
    chat.app.run(QueueSendNow {
        thread_id: chat.id(),
        id,
    });
}

#[component]
fn Queued(message: QueuedMessage, queue: RwSignal<Vec<QueuedMessage>>) -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let extra = enclosed(&message);
    let pictures: Vec<Picture> = message
        .attachments
        .iter()
        .filter(|file| Attachment::is_image(file))
        .map(|file| Picture {
            url: app.net.picture(&file.id),
            name: file.name.clone(),
        })
        .collect();
    let text = message.text.clone();
    let id = StoredValue::new(message.id.clone());
    let at = message.created_at;
    let message = StoredValue::new(message);
    let held = queued_edit(&chat.id());
    let editing = Memo::new(move |_| {
        held.get()
            .is_some_and(|held| id.with_value(|id| held == *id))
    });
    let place = move |down| {
        queue.with(|queue| {
            let ids: Vec<QueuedId> = queue.iter().map(|message| message.id.clone()).collect();
            id.with_value(|id| step(&ids, id, down))
        })
    };
    let go = move |down| {
        if let Some(before) = untrack(|| place(down)) {
            app.run(QueueMove {
                thread_id: chat.id(),
                id: id.get_value(),
                before,
            });
        }
    };
    let remove = move |_| {
        app.run(QueueRemove {
            thread_id: chat.id(),
            id: id.get_value(),
        });
    };
    let alone = Memo::new(move |_| queue.with(|queue| queue.len() < 2));
    let send_label = Signal::derive(move || {
        if chat.status().is_busy() {
            t!(
                "Send now into the current turn",
                "Envoyer maintenant dans le tour en cours"
            )
        } else {
            t!(
                "Send now to start a turn",
                "Envoyer maintenant pour démarrer un tour"
            )
        }
        .to_owned()
    });
    view! {
        <li class="queued" class:edited=editing>
            <div class="said-words">
                {(!pictures.is_empty()).then(|| view! { <Pictures pictures/> })}
                {(!text.trim().is_empty()).then(|| view! { <Lite text/> })}
                {extra.map(|extra| view! {
                    <small class="queued-extra"><Glyph icon=Icon::Paperclip/>{extra}</small>
                })}
            </div>
            <Show
                when=move || editing.get()
                fallback=move || view! {
                    <div class="queued-actions">
                        <span class="queued-word">{t!("Queued", "En file")}</span>
                        <Show when=move || chat.can_act()>
                            <IconButton
                                icon=Icon::ArrowUp label=send_label kind=Kind::GhostMuted size=Size::Xs
                                command="queue.steer" on:click=move |_| send_now(chat, id.get_value())
                            />
                            <IconButton
                                icon=Icon::Pencil label=t!("Edit in the composer", "Modifier dans la zone de saisie") kind=Kind::GhostMuted size=Size::Xs
                                command="queue.edit"
                                on:click=move |_| message.with_value(|message| edit_queued(app, &chat.id(), message))
                            />
                            <IconButton
                                icon=Icon::X label=t!("Remove from queue", "Retirer de la file") kind=Kind::GhostMuted size=Size::Xs
                                on:click=remove
                            />
                        </Show>
                        <span class="quiet">
                            <Show when=move || chat.can_act() && !alone.get()>
                                <IconButton
                                    icon=Icon::ChevronUp label=t!("Move earlier", "Avancer") kind=Kind::GhostMuted size=Size::Xs
                                    disabled=Signal::derive(move || place(false).is_none())
                                    on:click=move |_| go(false)
                                />
                                <IconButton
                                    icon=Icon::ChevronDown label=t!("Move later", "Reculer") kind=Kind::GhostMuted size=Size::Xs
                                    disabled=Signal::derive(move || place(true).is_none())
                                    on:click=move |_| go(true)
                                />
                            </Show>
                            <Timestamp at/>
                        </span>
                    </div>
                }
            >
                <div class="queued-actions">
                    <span>{t!("Editing in the composer", "Modification dans la zone de saisie")}</span>
                    <InlineButton on:click=move |_| cancel_queued_edit(&chat.id())>{t!("Cancel", "Annuler")}</InlineButton>
                </div>
            </Show>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::ReviewComment;

    #[test]
    fn what_comes_along_is_counted() {
        let mut message = QueuedMessage {
            id: "q".into(),
            text: "é".into(),
            attachments: Vec::new(),
            comments: Vec::new(),
            fresh: false,
            created_at: 0,
        };
        assert_eq!(enclosed(&message), None);
        let file = |mime: &str| Attachment {
            id: "a".into(),
            name: "a".into(),
            mime: mime.into(),
            size: 1,
        };
        // Images show with it.
        message.attachments = vec![file("image/png")];
        assert_eq!(enclosed(&message), None);
        message.attachments = vec![file("text/plain"), file("text/plain")];
        assert_eq!(enclosed(&message).as_deref(), Some("2 files"));
        message.comments.push(ReviewComment {
            path: "a".into(),
            start_line: 1,
            end_line: 1,
            excerpt: String::new(),
            text: String::new(),
        });
        assert_eq!(enclosed(&message).as_deref(), Some("2 files, 1 comment"));
    }

    #[test]
    fn messages_move_one_place() {
        let ids: Vec<QueuedId> = ["a", "b", "c"].map(Into::into).into();
        let id = |at: usize| Some(Some(ids[at].clone()));
        assert_eq!(step(&ids, &ids[0], false), None);
        assert_eq!(step(&ids, &ids[2], false), id(1));
        assert_eq!(step(&ids, &ids[0], true), id(2));
        assert_eq!(step(&ids, &ids[1], true), Some(None));
        assert_eq!(step(&ids, &ids[2], true), None);
        assert_eq!(step(&ids, &"z".into(), true), None);
        assert_eq!(step(&ids[..1], &ids[0], true), None);
    }

    #[test]
    fn a_long_queue_is_folded() {
        assert_eq!(visible(0, false), 0);
        assert_eq!(visible(3, false), 3);
        assert_eq!(visible(4, false), 2);
        assert_eq!(visible(4, true), 4);
    }
}
