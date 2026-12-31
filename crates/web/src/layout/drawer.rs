//! The terminals under the conversation, or under the form of a new thread.

use super::titlebar::{focus_is_lost, has_focus};
use crate::app::use_app;
use crate::prefs::PrefsData;
use crate::router::Route;
use crate::ui::motion::{Edge, Slide};
use crate::ui::{Axis, Splitter};
use leptos::prelude::*;
use rustycrew_i18n::t;

const MIN: f64 = 180.0;
/// What gives way to it.
// not translated: a selector
const OVER: &str = ".conversation-foot, .timeline-column, .main .hero";

#[component]
pub fn Drawer() -> impl IntoView {
    let app = use_app();
    let height = app.prefs.memo(|p| p.drawer_height);
    let shown = Memo::new(move |_| {
        app.panels.drawer() && app.shell.full_access() && app.current_project().is_some()
    });
    let slide = Slide::new(shown.get_untracked(), ".main > .drawer", Edge::Bottom);
    Effect::new(move |before: Option<(bool, Route)>| {
        let now = (shown.get(), app.router.workspace.get());
        if let Some((was_shown, screen)) = before
            && was_shown != now.0
        {
            // Going to another thread shows it as it was left.
            slide.set(now.0, screen == now.1, OVER);
            // The drawer had the focus and took it along.
            if was_shown {
                request_animation_frame(move || {
                    if focus_is_lost() || has_focus(".drawer") {
                        app.commands.run("composer.focus");
                    }
                });
            }
        }
        now
    });
    // Three quarters of the window; the styles hold it to those of the screen.
    let limit = Signal::derive(|| {
        let window = window().inner_height().ok();
        let window = window.and_then(|height| height.as_f64()).unwrap_or(800.0);
        (window * 0.75).max(MIN).round()
    });
    view! {
        <Show when=move || slide.drawn.get()>
            <section
                class="drawer" class:leaving=slide.leaving inert=slide.leaving
                aria-label={t!("Terminal drawer", "Tiroir du terminal")} // not translated: names the area in the page
                data-area="Terminal" tabindex="-1"
                style:--drawer-height=move || format!("{}px", height.get())
            >
                <Splitter
                    axis=Axis::Vertical after=true label={t!("Terminal height", "Hauteur du terminal")} size=height
                    min=MIN max=limit default=PrefsData::default().drawer_height
                    on_resize=move |size| app.prefs.preview(|p| p.drawer_height = size)
                    on_done=move |()| app.prefs.update(|_| {})
                />
                <crate::panel::terminal::TerminalDeck takes_focus=app.panels.take_drawer_call()/>
            </section>
        </Show>
    }
}
