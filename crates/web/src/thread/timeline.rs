//! The rows of a conversation, grouped by turn. Styles: `styles/thread.css`.

use super::markdown::Markdown;
use super::tool::Tool;
use crate::app::use_app;
use crate::state::thread::{Row, ThreadState};
use crate::ui::Button;
use leptos::prelude::*;
use rustycrew_proto::ItemBody;
use std::sync::Arc;

/// Every row, oldest first. Streaming text changes [`Row::text`] only: read it in the
/// smallest closure that needs it, so that the rest of the row is left alone.
#[component]
pub fn Timeline(state: ThreadState) -> impl IntoView {
    let app = use_app();
    let rows = RwSignal::from(state.rows.clone());
    let has_older = RwSignal::from(state.has_older.clone());
    let loading = RwSignal::from(state.loading_older.clone());
    let state = StoredValue::new(state);
    view! {
        <Show when=move || has_older.get()>
            <Button busy=loading on:click=move |_| state.with_value(|s| app.open.load_older(s))>
                "Show earlier messages"
            </Button>
        </Show>
        <For each=move || rows.get() key=|row| row.id.clone() let:row>
            <TimelineRow row/>
        </For>
    }
}

/// One item.
#[component]
fn TimelineRow(row: Arc<Row>) -> impl IntoView {
    let text = RwSignal::from(row.text.clone());
    let body = RwSignal::from(row.body.clone());
    view! {
        <article class="item">
            {move || match body.get() {
                ItemBody::User { text, .. } => view! { <p class="said">{text}</p> }.into_any(),
                ItemBody::Assistant { streaming, .. } => {
                    view! { <Markdown text streaming/> }.into_any()
                }
                ItemBody::Reasoning { .. } => view! { <p class="reasoning">{text}</p> }.into_any(),
                ItemBody::Tool(call) => view! { <Tool call output=text/> }.into_any(),
                ItemBody::Todo { steps } => view! {
                    <ul>{steps.into_iter().map(|s| view! { <li>{s.text}</li> }).collect_view()}</ul>
                }.into_any(),
                ItemBody::Plan { markdown } => view! { <p class="said">{markdown}</p> }.into_any(),
                ItemBody::Notice { text, .. } => view! { <p class="notice">{text}</p> }.into_any(),
                ItemBody::Compacted => {
                    view! { <p class="notice">"Earlier messages were summarised"</p> }.into_any()
                }
            }}
        </article>
    }
}
