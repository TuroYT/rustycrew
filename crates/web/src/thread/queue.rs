//! Messages waiting for the running turn to end. Styles: `styles/thread.css`.

use super::chat::Chat;
use crate::ui::{Button, Glyph, Icon, IconButton, Kind};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::rpc::{QueueEdit, QueueRemove, QueueResume, QueueSendNow};
use rustycrew_proto::{MAX_MESSAGE_CHARS, MessageInput, QueuedMessage};

/// `1 message waits for this turn to end`
fn heading(count: usize, paused: bool) -> String {
    let (waiting, wait) = match count {
        1 => ("1 message".to_owned(), "waits"),
        n => (format!("{n} messages"), "wait"),
    };
    if paused {
        format!("{waiting} on hold")
    } else {
        format!("{waiting} {wait} for this turn to end")
    }
}

/// `2 files, 1 comment`
fn enclosed(message: &QueuedMessage) -> Option<String> {
    let count = |n: usize, one: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {one}s")),
    };
    let parts: Vec<String> = [
        count(message.attachments.len(), "file"),
        count(message.comments.len(), "comment"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The queue, in the order it will be sent.
#[component]
pub fn Queue() -> impl IntoView {
    let chat = Chat::expect();
    let queue = RwSignal::from(chat.state().queue);
    let paused = Memo::new(move |_| {
        chat.thread
            .with(|thread| thread.as_ref().is_some_and(|thread| thread.queue_paused))
    });
    let count = Memo::new(move |_| queue.with(Vec::len));
    let resume = move |_| {
        chat.app.run(QueueResume {
            thread_id: chat.id(),
        });
    };
    view! {
        <Show when=move || count.get() != 0>
            <section class="queue" aria-label="Queued messages">
                <header class="queue-head">
                    <span>{move || heading(count.get(), paused.get())}</span>
                    <Show when=move || paused.get() && chat.can_act()>
                        <Button icon=Icon::Play on:click=resume>"Resume"</Button>
                    </Show>
                </header>
                <ol class="queue-list">
                    // An edited message is drawn again.
                    <For each=move || queue.get() key=|message| (message.id.clone(), message.text.clone()) let:message>
                        <Queued message/>
                    </For>
                </ol>
            </section>
        </Show>
    }
}

#[component]
fn Queued(message: QueuedMessage) -> impl IntoView {
    let chat = Chat::expect();
    let app = chat.app;
    let editing = RwSignal::new(false);
    let extra = enclosed(&message);
    let text = StoredValue::new(message.text.clone());
    let id = StoredValue::new(message.id.clone());
    let queued = StoredValue::new(message);
    let send_now = move |_| {
        app.run(QueueSendNow {
            thread_id: chat.id(),
            id: id.get_value(),
        });
    };
    let remove = move |_| {
        app.run(QueueRemove {
            thread_id: chat.id(),
            id: id.get_value(),
        });
    };
    view! {
        <li class="queued">
            <Show
                when=move || editing.get()
                fallback=move || view! {
                    <p class="queued-text" dir="auto">{text.get_value()}</p>
                    {extra.clone().map(|extra| view! {
                        <small class="queued-extra"><Glyph icon=Icon::Paperclip/>{extra}</small>
                    })}
                    <Show when=move || chat.can_act()>
                        <span class="queued-actions">
                            <IconButton icon=Icon::ArrowUp label="Send now" on:click=send_now/>
                            <IconButton icon=Icon::Pencil label="Edit" on:click=move |_| editing.set(true)/>
                            <IconButton icon=Icon::X label="Remove from the queue" on:click=remove/>
                        </span>
                    </Show>
                }
            >
                <Edit
                    text=text.get_value()
                    on_save=move |text: String| {
                        // The list brings the new text, or a message says why not.
                        editing.set(false);
                        let kept = queued.with_value(|queued| MessageInput::from(queued));
                        app.run(QueueEdit {
                            thread_id: chat.id(),
                            id: id.get_value(),
                            message: MessageInput { text, ..kept },
                        });
                    }
                    on_cancel=move |()| editing.set(false)
                />
            </Show>
        </li>
    }
}

#[component]
fn Edit(
    text: String,
    #[prop(into)] on_save: Callback<String>,
    #[prop(into)] on_cancel: Callback<()>,
) -> impl IntoView {
    let before = StoredValue::new(text.clone());
    let value = RwSignal::new(text);
    let field = NodeRef::<html::Textarea>::new();
    Effect::new(move || {
        if let Some(field) = field.get() {
            let _ = field.focus();
        }
    });
    let save = move || {
        let text = value.get_untracked();
        if before.with_value(|before| *before == text) {
            on_cancel.run(());
        } else {
            on_save.run(text);
        }
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        match event.key().as_str() {
            "Escape" => {
                event.prevent_default();
                on_cancel.run(());
            }
            "Enter" if !event.shift_key() => {
                event.prevent_default();
                save();
            }
            _ => {}
        }
    };
    view! {
        <textarea
            class="input queued-field" rows="3" aria-label="Queued message" dir="auto"
            maxlength=MAX_MESSAGE_CHARS.to_string()
            node_ref=field bind:value=value on:keydown=on_key
        ></textarea>
        <span class="queued-actions">
            <Button on:click=move |_| on_cancel.run(())>"Cancel"</Button>
            <Button kind=Kind::Primary on:click=move |_| save()>"Save"</Button>
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Attachment, ReviewComment};

    #[test]
    fn the_heading_counts_and_explains() {
        assert_eq!(heading(1, false), "1 message waits for this turn to end");
        assert_eq!(heading(2, false), "2 messages wait for this turn to end");
        assert_eq!(heading(1, true), "1 message on hold");
    }

    #[test]
    fn what_comes_along_is_counted() {
        let mut message = QueuedMessage {
            id: "q".into(),
            text: "é".into(),
            attachments: Vec::new(),
            comments: Vec::new(),
            created_at: 0,
        };
        assert_eq!(enclosed(&message), None);
        let file = Attachment {
            id: "a".into(),
            name: "a".into(),
            mime: "text/plain".into(),
            size: 1,
        };
        message.attachments = vec![file.clone(), file];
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
}
