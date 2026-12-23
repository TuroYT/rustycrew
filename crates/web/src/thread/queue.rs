//! Messages waiting for the running turn to end. Styles: `styles/thread.css`.

use crate::state::thread::ThreadState;
use leptos::prelude::*;

/// The queue, in the order it will be sent. `Thread::queue_paused` says whether it
/// waits for the user.
#[component]
pub fn Queue(state: ThreadState) -> impl IntoView {
    let queue = RwSignal::from(state.queue.clone());
    view! {
        <For each=move || queue.get() key=|message| message.id.clone() let:message>
            <p class="queued">{message.text}</p>
        </For>
    }
}
