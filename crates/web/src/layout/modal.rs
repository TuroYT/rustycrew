//! The window that settings and usage open in, over the thread, which stays as it was.

use super::Frame;
use crate::connection::Banner;
use crate::ui::motion::{grow_from_press, leave_on_cleanup};
use crate::ui::{Icon, IconButton, Kind, Size};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::common;
use wasm_bindgen::JsCast;

/// A page opened over the screen. Escape, the button and a press beside it go back to the
/// thread. The page puts its own bar and body in it.
#[component]
pub fn RouteModal(
    /// What the window is, for screen readers.
    label: &'static str,
    children: Children,
) -> impl IntoView {
    let app = expect_context::<Frame>().app;
    let node = NodeRef::<html::Section>::new();
    let scrim = NodeRef::<html::Div>::new();
    leave_on_cleanup(scrim);
    Effect::new(move || {
        if let Some(node) = node.get() {
            grow_from_press(&node);
        }
    });
    let before = StoredValue::new_local(crate::ui::focused());
    let take_focus = move || {
        if let Some(node) = node.get_untracked() {
            let _ = node.focus();
        }
    };
    Effect::new(move || {
        let has_focus = node
            .get()
            .is_some_and(|node| node.contains(document().active_element().as_deref()));
        if !has_focus {
            take_focus();
        }
    });
    on_cleanup(move || {
        let before = before.try_get_value().flatten();
        // What had the focus is out of reach until the window has gone.
        request_animation_frame(move || crate::ui::refocus(before.as_ref()));
    });
    app.commands
        .on("modal.close", move || app.router.close_modal());
    view! {
        <div
            class="route-modal-scrim" node_ref=scrim
            on:pointerdown=move |event| {
                if event.target() == event.current_target() {
                    event.prevent_default();
                    app.router.close_modal();
                }
            }
        >
            <section
                class="route-modal" role="dialog" aria-modal="true" aria-label=label
                tabindex="-1" node_ref=node
                on:keydown=move |event| {
                    // From a field, Escape first leaves the field. In a dialog opened from the
                    // page, the browser closes the dialog.
                    let target = event.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
                    let in_dialog = target.is_some_and(|t| matches!(t.closest("dialog"), Ok(Some(_))));
                    if event.key() == "Escape" && !event.default_prevented() && !in_dialog {
                        event.prevent_default();
                        take_focus();
                    }
                }
            >
                <div class="route-modal-close">
                    <IconButton
                        icon=Icon::X label={common::CLOSE.get()} command="modal.close" kind=Kind::Ghost size=Size::Sm
                        on:click=move |_| app.router.close_modal()
                    />
                </div>
                {children()}
                <Banner/>
            </section>
        </div>
    }
}
