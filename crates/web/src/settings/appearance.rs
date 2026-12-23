//! Settings: appearance.

use crate::app::use_app;
use crate::prefs::Theme;
use crate::ui::Segmented;
use leptos::prelude::*;

/// Theme, code wrapping, diff layout and terminal font size, all in `App::prefs`.
#[component]
pub fn Appearance() -> impl IntoView {
    let app = use_app();
    view! {
        <Segmented
            label="Theme"
            options=vec![(Theme::System, "System"), (Theme::Light, "Light"), (Theme::Dark, "Dark")]
            value=app.prefs.memo(|p| p.theme)
            on_change=move |theme| app.prefs.update(|p| p.theme = theme)
        />
    }
}
