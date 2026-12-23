//! Where messages are written. Styles: `styles/composer.css`.

pub mod attachments;
pub mod mentions;
pub mod pickers;

use crate::app::use_app;
use crate::state::thread::ThreadState;
use crate::ui::{Button, Kind};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::rpc::{MessageSend, TurnInterrupt};
use rustycrew_proto::{MessageInput, ThreadStatus};

/// A key that makes a retried `MessageSend` harmless.
pub fn client_key() -> String {
    let part = || (js_sys::Math::random() * f64::from(u32::MAX)) as u32;
    format!("{:x}-{:08x}{:08x}", crate::clock::now(), part(), part())
}

/// The message field of a thread. Mark the root with `data-keys="composer"`, which is
/// how shortcuts know where the focus is.
#[component]
pub fn Composer(state: ThreadState) -> impl IntoView {
    let app = use_app();
    let field = NodeRef::<html::Textarea>::new();
    let text = RwSignal::new(String::new());
    let id = StoredValue::new(state.id.clone());
    let status = Memo::new(move |_| {
        id.with_value(|id| app.shell.thread(id))
            .map_or(ThreadStatus::Idle, |t| t.status)
    });
    let send = move || {
        let message = MessageInput {
            text: text.get_untracked(),
            ..MessageInput::default()
        };
        if message.is_empty() {
            return;
        }
        let call = MessageSend {
            thread_id: id.get_value(),
            client_key: client_key(),
            message,
            delivery: app.prefs.with_untracked(|p| p.follow_up),
        };
        app.run_then(call, move |()| {
            let _ = text.try_set(String::new());
        });
    };
    let stop = move || {
        app.run(TurnInterrupt {
            thread_id: id.get_value(),
        });
    };
    app.commands.on("composer.focus", move || {
        crate::ui::refocus(field.get_untracked().as_deref());
    });
    app.commands.on("thread.stop", stop);
    view! {
        <Show when=move || app.shell.full_access()>
            <form class="composer" data-keys="composer" on:submit=move |event| {
                event.prevent_default();
                send();
            }>
                <textarea
                    class="input" rows="3" dir="auto" aria-label="Message" placeholder="Message the agent"
                    node_ref=field
                    bind:value=text
                    on:keydown=move |event| {
                        if event.key() == "Enter" && !event.shift_key() && !event.is_composing() {
                            event.prevent_default();
                            send();
                        }
                    }
                ></textarea>
                <div class="composer-bar">
                    <pickers::Pickers thread_id=id.get_value()/>
                    <Show when=move || status.get().is_busy()>
                        <Button on:click=move |_| stop()>"Stop"</Button>
                    </Show>
                    <Button kind=Kind::Primary attr:r#type="submit" disabled=Signal::derive(move || {
                        text.with(|text| text.trim().is_empty())
                    })>"Send"</Button>
                </div>
            </form>
        </Show>
    }
}
