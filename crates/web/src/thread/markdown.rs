//! Markdown to elements. Styles: `styles/thread.css`.

use leptos::prelude::*;

/// Agent prose.
#[component]
pub fn Markdown(
    /// The source. Grows while the agent writes.
    #[prop(into)]
    text: Signal<String>,
    /// More text is coming, so the last block may be incomplete.
    #[prop(into)]
    streaming: Signal<bool>,
) -> impl IntoView {
    view! {
        <div class="prose" dir="auto" aria-busy=move || streaming.get().then_some("true")>{text}</div>
    }
}
