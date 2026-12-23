//! The Git tab. Styles: `styles/git.css`.

use leptos::prelude::*;
use rustycrew_proto::ThreadId;

/// Branch, commits, push and pull request. Data: `GitStatusGet`, `GitCommit`, `PrCreate`.
#[component]
pub fn GitPanel(
    /// The open thread. A new instance is mounted when it changes.
    thread_id: ThreadId,
) -> impl IntoView {
    view! { <div class="empty" data-thread-panel=thread_id.into_string()>"Git is not available yet."</div> }
}
