//! The settings screen. Styles: `styles/settings.css`.
//!
//! Server settings are read from `Shell::settings` and saved whole with `SettingsSave`.
//! Preferences of this device live in `App::prefs`.

pub mod about;
pub mod agents;
pub mod appearance;
pub mod archive;
pub mod devices;
pub mod general;
pub mod git;
pub mod keyboard;

use crate::app::use_app;
use crate::layout::TopBar;
use crate::router::{Route, Section};
use leptos::prelude::*;

/// Navigation between sections, and the open one.
#[component]
pub fn Settings(
    /// A new instance is mounted when it changes.
    section: Section,
) -> impl IntoView {
    let app = use_app();
    let links = Section::ALL
        .iter()
        .map(|&other| {
            view! {
                <a href=app.router.href(Route::Settings(other)) aria-current=(other == section).then_some("page")>
                    {other.label()}
                </a>
            }
        })
        .collect_view();
    view! {
        <TopBar title="Settings"/>
        <div class="settings">
            <nav class="settings-nav" aria-label="Settings">{links}</nav>
            <div class="settings-body">
                <h2>{section.label()}</h2>
                {match section {
                    Section::General => view! { <general::General/> }.into_any(),
                    Section::Appearance => view! { <appearance::Appearance/> }.into_any(),
                    Section::Agents => view! { <agents::Agents/> }.into_any(),
                    Section::Git => view! { <git::Git/> }.into_any(),
                    Section::Keyboard => view! { <keyboard::Keyboard/> }.into_any(),
                    Section::Devices => view! { <devices::Devices/> }.into_any(),
                    Section::Archive => view! { <archive::Archive/> }.into_any(),
                    Section::About => view! { <about::About/> }.into_any(),
                }}
            </div>
        </div>
    }
}
