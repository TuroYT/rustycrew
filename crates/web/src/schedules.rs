//! The schedules screen. Styles: `styles/schedules.css`.

use crate::layout::TopBar;
use leptos::prelude::*;

/// Prompts that run on their own. Data: `Shell::schedules`, `ScheduleSave`.
#[component]
pub fn Schedules() -> impl IntoView {
    view! {
        <TopBar title="Schedules"/>
        <div class="empty">"Schedules are not available yet."</div>
    }
}
