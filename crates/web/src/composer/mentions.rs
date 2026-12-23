//! Suggestions while typing `@file` or `/command`. Styles: `styles/composer.css`.

use leptos::prelude::*;
use rustycrew_proto::{ProjectId, ThreadId};

/// The list above the composer. Files come from `FilesSearch`, commands from
/// `AgentInfo::commands`.
#[component]
pub fn Mentions(
    project_id: ProjectId,
    /// `None` in a new thread.
    thread_id: Option<ThreadId>,
    /// The word being completed, with its `@` or `/`. `None` closes the list.
    #[prop(into)]
    word: Signal<Option<String>>,
    /// Called with the text that replaces the word.
    #[prop(into)]
    on_pick: Callback<String>,
) -> impl IntoView {
    let _ = (project_id, thread_id, on_pick);
    move || {
        word.get()
            .map(|word| view! { <div class="mentions">{word}</div> })
    }
}
