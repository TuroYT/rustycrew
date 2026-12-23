//! Placing menus and pickers next to what opened them.

use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// A rectangle in viewport coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Anchor {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl Anchor {
    pub fn point(left: f64, top: f64) -> Self {
        Self {
            left,
            top,
            ..Self::default()
        }
    }

    pub fn of(element: &web_sys::Element) -> Self {
        let rect = element.get_bounding_client_rect();
        Self {
            left: rect.left(),
            top: rect.top(),
            width: rect.width(),
            height: rect.height(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub left: f64,
    pub top: f64,
    pub max_height: f64,
}

/// Kept free between the layer, its anchor and the edges of the window.
const GAP: f64 = 4.0;
const EDGE: f64 = 8.0;

/// Below the anchor and aligned to its left edge when that fits, else above, on
/// whichever side has more room, and always inside the viewport.
pub fn place(anchor: Anchor, size: (f64, f64), viewport: (f64, f64)) -> Placement {
    let (width, height) = size;
    let bottom = anchor.top + anchor.height;
    let below = viewport.1 - bottom - GAP - EDGE;
    let above = anchor.top - GAP - EDGE;
    let goes_below = height <= below || below >= above;
    let room = if goes_below { below } else { above }.max(0.0);
    let shown = height.min(room);
    let top = if goes_below {
        bottom + GAP
    } else {
        anchor.top - GAP - shown
    };
    let left = anchor.left.min(viewport.0 - width - EDGE).max(EDGE);
    Placement {
        left,
        top,
        max_height: room,
    }
}

/// Shows an element above everything else, next to `anchor`, and calls `on_dismiss` on
/// a press outside it or when the window changes size. `opener` is the button that
/// toggles the layer: a press on it is left to its own handler.
///
/// The element needs `popover="manual"`.
pub fn float(
    layer: NodeRef<html::Div>,
    anchor: Anchor,
    opener: Option<web_sys::Element>,
    on_dismiss: Callback<()>,
) {
    Effect::new(move || {
        let Some(element) = layer.get() else {
            return;
        };
        let _ = element.show_popover();
        let size = element.get_bounding_client_rect();
        let viewport = (inner_size("innerWidth"), inner_size("innerHeight"));
        let placed = place(anchor, (size.width(), size.height()), viewport);
        let style = (*element).style();
        let _ = style.set_property("left", &format!("{}px", placed.left));
        let _ = style.set_property("top", &format!("{}px", placed.top));
        let _ = style.set_property("max-height", &format!("{}px", placed.max_height));
    });
    let opener = StoredValue::new_local(opener);
    let press = window_event_listener(leptos::ev::pointerdown, move |event| {
        let target = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Node>().ok());
        let within = |element: Option<&web_sys::Element>| {
            element.is_some_and(|element| element.contains(target.as_ref()))
        };
        let inside = within(
            layer
                .get_untracked()
                .as_ref()
                .map(|div| div.unchecked_ref()),
        );
        if !inside && !opener.with_value(|opener| within(opener.as_ref())) {
            on_dismiss.run(());
        }
    });
    let resize = window_event_listener(leptos::ev::resize, move |_| on_dismiss.run(()));
    on_cleanup(move || {
        press.remove();
        resize.remove();
    });
}

fn inner_size(name: &str) -> f64 {
    js_sys::Reflect::get(&window(), &name.into())
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: (f64, f64) = (1000.0, 600.0);

    fn button(left: f64, top: f64) -> Anchor {
        Anchor {
            left,
            top,
            width: 80.0,
            height: 30.0,
        }
    }

    #[test]
    fn opens_below_when_there_is_room() {
        let placed = place(button(100.0, 50.0), (200.0, 300.0), VIEW);
        assert_eq!((placed.left, placed.top), (100.0, 84.0));
        assert_eq!(placed.max_height, 508.0);
    }

    #[test]
    fn flips_above_near_the_bottom() {
        let placed = place(button(100.0, 500.0), (200.0, 300.0), VIEW);
        assert_eq!(placed.top, 196.0);
    }

    #[test]
    fn a_layer_taller_than_both_sides_takes_the_larger_one() {
        let placed = place(button(0.0, 400.0), (200.0, 900.0), VIEW);
        assert_eq!((placed.top, placed.max_height), (8.0, 388.0));
        let placed = place(button(0.0, 100.0), (200.0, 900.0), VIEW);
        assert_eq!((placed.top, placed.max_height), (134.0, 458.0));
    }

    #[test]
    fn stays_inside_the_window() {
        assert_eq!(place(button(950.0, 0.0), (200.0, 10.0), VIEW).left, 792.0);
        assert_eq!(place(button(-50.0, 0.0), (200.0, 10.0), VIEW).left, 8.0);
        // Wider than the window: the start stays visible.
        assert_eq!(place(button(50.0, 0.0), (2000.0, 10.0), VIEW).left, 8.0);
        assert_eq!(
            place(Anchor::point(5.0, 700.0), (10.0, 10.0), (100.0, 5.0)).max_height,
            688.0
        );
    }
}
