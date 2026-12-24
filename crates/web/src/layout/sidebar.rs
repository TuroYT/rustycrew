//! The frame of the sidebar: its width, how it closes, and the sheet it becomes on a phone.

use super::Frame;
use super::titlebar::{SIDEBAR_TOGGLE, focus};
use crate::prefs::PrefsData;
use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::PointerEvent;

const MIN: f64 = 208.0;
/// What stays for the screen beside it.
const REST: f64 = 640.0;
/// A sidebar dragged under this width closes.
const COLLAPSE: f64 = MIN / 4.0;
/// How far the closed edge must be pulled to open it.
const PULL: f64 = 48.0;
/// How far a phone's sheet must be pushed to close it.
const PUSH: f64 = 80.0;

/// The width for a drag to `raw`. `None` closes the sidebar.
fn width_for(raw: f64, window: f64) -> Option<f64> {
    (raw >= COLLAPSE).then(|| raw.round().clamp(MIN, (window - REST).max(MIN)))
}

fn capture(event: &PointerEvent) {
    let target = event.current_target();
    if let Some(line) = target.and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
        let _ = line.set_pointer_capture(event.pointer_id());
    }
}

#[component]
pub fn SidebarFrame() -> impl IntoView {
    let frame = expect_context::<Frame>();
    let app = frame.app;
    let shown = Memo::new(move |_| frame.sidebar_shown());
    let node = NodeRef::<html::Aside>::new();
    // How far the sheet of a phone is pushed out, in pixels, while a finger is on it.
    let swipe = RwSignal::new(None::<f64>);

    Effect::new(move |before: Option<bool>| {
        let now = shown.get();
        if before == Some(true) && !now {
            let inside = node
                .get_untracked()
                .is_some_and(|node| node.contains(document().active_element().as_deref()));
            if inside {
                focus(SIDEBAR_TOGGLE);
            }
        }
        now
    });
    // Going somewhere uncovers it.
    Effect::new(move |before: Option<crate::router::Route>| {
        let now = app.router.route.get();
        if before.is_some_and(|before| before != now) {
            app.ui.nav_open.set(false);
        }
        now
    });
    super::on_escape(
        move || frame.nav_covers() && !frame.has_modal(),
        move || app.ui.nav_open.set(false),
    );

    view! {
        <Show when=move || frame.nav_covers()>
            <div class="scrim" on:click=move |_| app.ui.nav_open.set(false)></div>
        </Show>
        <aside
            class="sidebar-frame" class:closed=move || !shown.get()
            class:dragging=move || swipe.get().is_some()
            data-app-sidebar="" data-area="Sidebar" aria-label="Sidebar" tabindex="-1"
            inert=move || frame.has_modal()
            style:--sidebar-drag=move || swipe.get().map(|by| format!("{by}px"))
            node_ref=node
        >
            <Swipe swipe>
                <crate::sidebar::Sidebar/>
            </Swipe>
            <Rail/>
        </aside>
        <Show when=move || !frame.phone.get() && !shown.get()>
            <Restore/>
        </Show>
    }
}

/// Lets a finger push the sheet back out.
#[component]
fn Swipe(swipe: RwSignal<Option<f64>>, children: Children) -> impl IntoView {
    let frame = expect_context::<Frame>();
    let start = StoredValue::new(None::<(f64, f64)>);
    let point = |event: &PointerEvent| (f64::from(event.client_x()), f64::from(event.client_y()));
    let end = move |closes: bool| {
        start.set_value(None);
        let pushed = swipe.get_untracked().unwrap_or(0.0);
        swipe.set(None);
        if closes && -pushed >= PUSH {
            frame.app.ui.nav_open.set(false);
        }
    };
    view! {
        <div
            class="sidebar-content"
            on:pointerdown=move |event| {
                if frame.phone.get_untracked() && event.pointer_type() == "touch" {
                    start.set_value(Some(point(&event)));
                }
            }
            on:pointermove=move |event| {
                let Some((x, y)) = start.get_value() else {
                    return;
                };
                let (across, down) = (point(&event).0 - x, point(&event).1 - y);
                if swipe.get_untracked().is_none() && (across > -10.0 || across.abs() < down.abs()) {
                    return;
                }
                swipe.set(Some(across.min(0.0)));
            }
            on:pointerup=move |_| end(true)
            on:pointercancel=move |_| end(false)
        >
            {children()}
        </div>
    }
}

/// The edge that sizes it. The keyboard has the toggle instead.
#[component]
fn Rail() -> impl IntoView {
    let frame = expect_context::<Frame>();
    let app = frame.app;
    let drag = RwSignal::new(None::<(f64, f64)>);
    let finish = move || {
        if drag.get_untracked().is_some() {
            drag.set(None);
            app.prefs.update(|_| {});
        }
    };
    view! {
        <div
            class="sidebar-rail" class:dragging=move || drag.get().is_some()
            data-tip="Drag to resize sidebar" aria-hidden="true"
            on:pointerdown=move |event| {
                if event.button() == 0 {
                    event.prevent_default();
                    capture(&event);
                    let width = app.prefs.with_untracked(|p| p.sidebar_width);
                    let width = width_for(width, frame.window.get_untracked()).unwrap_or(MIN);
                    drag.set(Some((f64::from(event.client_x()), width)));
                }
            }
            on:pointermove=move |event| {
                let Some((from, width)) = drag.get_untracked() else {
                    return;
                };
                let raw = width + f64::from(event.client_x()) - from;
                match width_for(raw, frame.window.get_untracked()) {
                    Some(width) => app.prefs.preview(|p| p.sidebar_width = width),
                    None => {
                        drag.set(None);
                        // It opens again as wide as it was before this drag.
                        app.prefs.update(|p| {
                            p.sidebar_width = width;
                            p.sidebar_open = false;
                        });
                    }
                }
            }
            on:pointerup=move |_| finish()
            on:pointercancel=move |_| finish()
            on:lostpointercapture=move |_| finish()
            on:dblclick=move |_| {
                app.prefs.update(|p| p.sidebar_width = PrefsData::default().sidebar_width);
            }
        ></div>
    }
}

/// The handle at the edge of the window when it is closed.
#[component]
fn Restore() -> impl IntoView {
    let app = expect_context::<Frame>().app;
    let start = StoredValue::new(None::<f64>);
    let open = move || app.prefs.update(|p| p.sidebar_open = true);
    view! {
        <button
            type="button" class="sidebar-restore" aria-label="Show sidebar" data-tip="Show sidebar"
            on:pointerdown=move |event| {
                if event.button() == 0 {
                    capture(&event);
                    start.set_value(Some(f64::from(event.client_x())));
                }
            }
            on:pointermove=move |event| {
                let pulled = |from| f64::from(event.client_x()) - from >= PULL;
                if start.get_value().is_some_and(pulled) {
                    start.set_value(None);
                    open();
                }
            }
            on:pointercancel=move |_| start.set_value(None)
            on:click=move |_| open()
        ></button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_stops_at_both_ends_and_closes_when_far_under() {
        assert_eq!(width_for(300.4, 1400.0), Some(300.0));
        assert_eq!(width_for(207.0, 1400.0), Some(MIN));
        assert_eq!(width_for(760.0, 1400.0), Some(760.0));
        assert_eq!(width_for(761.0, 1400.0), Some(760.0));
        assert_eq!(width_for(COLLAPSE, 1400.0), Some(MIN));
        assert_eq!(width_for(COLLAPSE - 0.5, 1400.0), None);
        assert_eq!(width_for(-20.0, 1400.0), None);
        // In a window too small for both, the sidebar keeps its least width.
        assert_eq!(width_for(500.0, 800.0), Some(MIN));
    }
}
