//! The usage screen. Styles: `styles/usage.css`.

use crate::layout::TopBar;
use leptos::prelude::*;

/// Tokens and estimated cost by day, agent and model, and subscription limits. Data: `UsageGet`.
#[component]
pub fn Usage() -> impl IntoView {
    view! {
        <TopBar title="Usage"/>
        <div class="empty">"Usage is not available yet."</div>
    }
}
