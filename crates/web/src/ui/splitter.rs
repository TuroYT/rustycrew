//! The draggable line between two panels.

use leptos::prelude::*;
use wasm_bindgen::JsCast;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Dragged left and right.
    Horizontal,
    /// Dragged up and down.
    Vertical,
}

/// Resizes the panel before it, or after it with `after`. Arrow keys move it by 16 px,
/// a double click restores the default.
#[component]
pub fn Splitter(
    axis: Axis,
    /// The resized panel comes after the line, so dragging back makes it larger.
    #[prop(optional)]
    after: bool,
    /// Names what is resized: `Sidebar width`.
    label: &'static str,
    #[prop(into)] size: Signal<f64>,
    min: f64,
    #[prop(into)] max: Signal<f64>,
    default: f64,
    /// Called while dragging.
    #[prop(into)]
    on_resize: Callback<f64>,
    /// Called once the size is final.
    #[prop(into)]
    on_done: Callback<()>,
) -> impl IntoView {
    // Pointer position and size when the drag began.
    let drag = RwSignal::new(None::<(f64, f64)>);
    let position = move |event: &web_sys::PointerEvent| match axis {
        Axis::Horizontal => f64::from(event.client_x()),
        Axis::Vertical => f64::from(event.client_y()),
    };
    let direction = if after { -1.0 } else { 1.0 };
    let resize = move |to: f64| on_resize.run(to.round().clamp(min, max.get_untracked().max(min)));
    let finish = move || {
        if drag.get_untracked().is_some() {
            drag.set(None);
            on_done.run(());
        }
    };
    view! {
        <div
            class="splitter"
            class:splitter-vertical=axis == Axis::Vertical
            class:dragging=move || drag.get().is_some()
            role="separator"
            tabindex="0"
            aria-label=label
            aria-orientation=match axis {
                Axis::Horizontal => "vertical",
                Axis::Vertical => "horizontal",
            }
            aria-valuenow=move || size.get().round().to_string()
            aria-valuemin=min.to_string()
            aria-valuemax=move || max.get().to_string()
            on:pointerdown=move |event| {
                if event.button() != 0 {
                    return;
                }
                event.prevent_default();
                let target = event.current_target();
                if let Some(line) = target.and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                    let _ = line.set_pointer_capture(event.pointer_id());
                }
                drag.set(Some((position(&event), size.get_untracked())));
            }
            on:pointermove=move |event| {
                if let Some((from, size)) = drag.get_untracked() {
                    resize(size + (position(&event) - from) * direction);
                }
            }
            on:pointerup=move |_| finish()
            on:pointercancel=move |_| finish()
            on:lostpointercapture=move |_| finish()
            on:dblclick=move |_| {
                resize(default);
                on_done.run(());
            }
            on:keydown=move |event| {
                let step = match (axis, event.key().as_str()) {
                    (Axis::Horizontal, "ArrowRight") | (Axis::Vertical, "ArrowDown") => 16.0,
                    (Axis::Horizontal, "ArrowLeft") | (Axis::Vertical, "ArrowUp") => -16.0,
                    _ => return,
                };
                event.prevent_default();
                resize(size.get_untracked() + step * direction);
                on_done.run(());
            }
        ></div>
    }
}
