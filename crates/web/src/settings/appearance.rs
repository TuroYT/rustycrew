//! Settings: appearance.

use super::controls::Group;
use crate::app::use_app;
use crate::prefs::{DiffLayout, Theme};
use crate::ui::{Segmented, Select, SelectOption, Switch};
use leptos::prelude::*;

const TERMINAL_SIZES: std::ops::RangeInclusive<u8> = 10..=20;

/// Theme and terminal font size, both in `App::prefs`.
#[component]
pub fn Appearance() -> impl IntoView {
    let app = use_app();
    let sizes: Vec<SelectOption> = TERMINAL_SIZES
        .map(|size| SelectOption::new(size.to_string(), format!("{size} px")))
        .collect();
    view! {
        <p class="note">"These choices are kept in this browser. Other devices have their own."</p>
        <Group title="Theme">
            <Segmented
                label="Theme"
                options=vec![(Theme::System, "System"), (Theme::Light, "Light"), (Theme::Dark, "Dark")]
                value=app.prefs.memo(|p| p.theme)
                on_change=move |theme| app.prefs.update(|p| p.theme = theme)
            />
            <p class="note">"System follows the light or dark mode of your device."</p>
        </Group>
        <Group title="Terminal">
            <div class="field">
                <span class="setting-label">"Font size"</span>
                <Select
                    label="Terminal font size" options=sizes
                    value=Signal::derive(move || app.prefs.with(|p| p.terminal_font_size.to_string()))
                    on_change=move |size: String| {
                        if let Ok(size) = size.parse::<u8>() {
                            app.prefs.update(|p| p.terminal_font_size = size);
                        }
                    }
                />
            </div>
        </Group>
    }
}

/// How code and changes are shown, in `App::prefs`.
#[component]
pub fn Diffs() -> impl IntoView {
    let app = use_app();
    view! {
        <Group title="Code and changes">
            <Switch
                label="Wrap long lines of code"
                checked=app.prefs.memo(|p| p.wrap_code)
                on_change=move |wrap| app.prefs.update(|p| p.wrap_code = wrap)
            />
            <div class="field">
                <span class="setting-label">"Show changes"</span>
                <Segmented
                    label="Show changes"
                    options=vec![(DiffLayout::Unified, "Unified"), (DiffLayout::Split, "Side by side")]
                    value=app.prefs.memo(|p| p.diff_layout)
                    on_change=move |layout| app.prefs.update(|p| p.diff_layout = layout)
                />
            </div>
            <Switch
                label="Ignore whitespace in changes"
                checked=app.prefs.memo(|p| p.diff_ignore_whitespace)
                on_change=move |ignore| app.prefs.update(|p| p.diff_ignore_whitespace = ignore)
            />
        </Group>
    }
}
