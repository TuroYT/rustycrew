//! Tool calls. Styles: `styles/thread.css`.

use leptos::prelude::*;
use rustycrew_proto::ToolCall;

/// One tool call, folded to a line until opened.
#[component]
pub fn Tool(
    /// `output` is empty in here.
    call: ToolCall,
    /// The output, which grows while the call runs.
    #[prop(into)]
    output: Signal<String>,
) -> impl IntoView {
    view! {
        <details class="tool">
            <summary>{call.name} " " <code>{call.title}</code></summary>
            <pre>{output}</pre>
        </details>
    }
}
