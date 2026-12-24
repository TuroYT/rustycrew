//! The terminals under the conversation, or under the form of a new thread.

use super::titlebar::focus_is_lost;
use crate::app::use_app;
use crate::prefs::PrefsData;
use crate::ui::{Axis, Splitter};
use leptos::prelude::*;

const MIN: f64 = 180.0;

#[component]
pub fn Drawer() -> impl IntoView {
    let app = use_app();
    let height = app.prefs.memo(|p| p.drawer_height);
    let open = app.prefs.memo(|p| p.drawer_open);
    let shown = Memo::new(move |_| {
        open.get() && app.shell.full_access() && app.current_project().is_some()
    });
    // The drawer had the focus and took it along.
    Effect::new(move |before: Option<bool>| {
        let shown = shown.get();
        if before == Some(true) && !shown {
            request_animation_frame(move || {
                if focus_is_lost() {
                    app.commands.run("composer.focus");
                }
            });
        }
        shown
    });
    // Open since the page loaded: it leaves the focus to the composer the first time.
    let was_open = StoredValue::new(open.get_untracked());
    let by_hand = move || {
        let was_open = was_open.try_update_value(std::mem::take);
        was_open == Some(false)
    };
    // Three quarters of the window; the styles hold it to those of the screen.
    let limit = Signal::derive(|| {
        let window = window().inner_height().ok();
        let window = window.and_then(|height| height.as_f64()).unwrap_or(800.0);
        (window * 0.75).max(MIN).round()
    });
    view! {
        <Show when=move || shown.get()>
            <section
                class="drawer" aria-label="Terminal drawer" data-area="Terminal" tabindex="-1"
                style:--drawer-height=move || format!("{}px", height.get())
            >
                <Splitter
                    axis=Axis::Vertical after=true label="Terminal height" size=height
                    min=MIN max=limit default=PrefsData::default().drawer_height
                    on_resize=move |size| app.prefs.preview(|p| p.drawer_height = size)
                    on_done=move |()| app.prefs.update(|_| {})
                />
                <crate::panel::terminal::TerminalDeck takes_focus=by_hand()/>
            </section>
        </Show>
    }
}
