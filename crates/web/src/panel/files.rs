//! The Files tab. Styles: `styles/files.css`.

use leptos::prelude::*;
use rustycrew_proto::ThreadId;

/// The files of the thread's workspace, to read and edit. Data: `FilesList`, `FileRead`, `FileWrite`.
#[component]
pub fn FilesPanel(
    /// The open thread. A new instance is mounted when it changes.
    thread_id: ThreadId,
) -> impl IntoView {
    view! { <div class="empty" data-thread-panel=thread_id.into_string()>"Files are not available yet."</div> }
}
