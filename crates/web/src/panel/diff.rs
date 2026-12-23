//! The Changes tab. Styles: `styles/diff.css`.

use leptos::prelude::*;
use rustycrew_proto::ThreadId;

/// What a turn, the working tree or the branch changed, with review comments. Data: `GitDiffGet`.
#[component]
pub fn DiffPanel(
    /// The open thread. A new instance is mounted when it changes.
    thread_id: ThreadId,
) -> impl IntoView {
    view! { <div class="empty" data-thread-panel=thread_id.into_string()>"Changes are not available yet."</div> }
}
