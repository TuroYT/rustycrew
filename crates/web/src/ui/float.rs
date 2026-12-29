//! Placing menus and pickers next to what opened them.

use super::motion::leave_on_cleanup;
use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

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

    /// For what shows beside an entry of a menu: off the edge of the menu, and level with
    /// the entry.
    pub fn out_of_menu(self) -> Self {
        Self {
            left: self.left - MENU_EDGE,
            width: self.width + 2.0 * MENU_EDGE,
            top: self.top + SUBMENU_RISE,
            ..self
        }
    }
}

/// Which side of its anchor a layer opens on, when there is room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Below,
    Above,
    /// Next to it, for submenus.
    Beside,
}

/// Which edges of the layer and the anchor line up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub left: f64,
    /// Where the layer starts from the top of the window, or from the bottom when it
    /// opens upwards: it then stays next to its anchor whatever its height becomes.
    pub edge: Edge,
    pub max_height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Top(f64),
    Bottom(f64),
}

/// Kept free between the layer, its anchor and the edges of the window.
const GAP: f64 = 4.0;
const EDGE: f64 = 5.0;
/// From an entry of a menu to just outside of it.
const MENU_EDGE: f64 = 8.0;
/// Brings the first entry of a submenu to the height of the entry that opened it.
const SUBMENU_RISE: f64 = 5.0;

/// On the side asked for when the layer fits there, else on the one with more room, and
/// always inside the viewport.
pub fn place(
    anchor: Anchor,
    size: (f64, f64),
    viewport: (f64, f64),
    side: Side,
    align: Align,
) -> Placement {
    let (width, height) = size;
    let keep = |left: f64| left.min(viewport.0 - width - EDGE).max(EDGE);
    if side == Side::Beside {
        let right = anchor.left + anchor.width;
        let left = if right + width + EDGE <= viewport.0 || anchor.left < width + EDGE {
            right
        } else {
            anchor.left - width
        };
        let lowest = (viewport.1 - EDGE - height).max(EDGE);
        return Placement {
            left: keep(left),
            edge: Edge::Top((anchor.top - SUBMENU_RISE).min(lowest).max(EDGE)),
            max_height: (viewport.1 - 2.0 * EDGE).max(0.0),
        };
    }
    let bottom = anchor.top + anchor.height;
    let below = viewport.1 - bottom - GAP - EDGE;
    let above = anchor.top - GAP - EDGE;
    let goes_below = match side {
        Side::Above => above < height && below > above,
        _ => height <= below || below >= above,
    };
    let left = match align {
        Align::Start => anchor.left,
        Align::Center => anchor.left + (anchor.width - width) / 2.0,
        Align::End => anchor.left + anchor.width - width,
    };
    Placement {
        left: keep(left),
        edge: if goes_below {
            Edge::Top(bottom + GAP)
        } else {
            Edge::Bottom(viewport.1 - anchor.top + GAP)
        },
        max_height: if goes_below { below } else { above }.max(0.0),
    }
}

/// The point of a layer nearest to its anchor, which it grows from.
fn origin(anchor: Anchor, placed: &Placement, width: f64, side: Side) -> String {
    let across = anchor.left + anchor.width / 2.0 - placed.left;
    let across = across.clamp(0.0, width.max(0.0)).round();
    match placed.edge {
        Edge::Top(top) if side == Side::Beside => {
            let edge = if across > 0.0 { "100%" } else { "0" };
            let down = anchor.top + anchor.height / 2.0 - top;
            format!("{edge} {}px", down.max(0.0).round())
        }
        Edge::Top(_) => format!("{across}px 0"),
        Edge::Bottom(_) => format!("{across}px 100%"),
    }
}

impl Edge {
    fn distance(self) -> f64 {
        match self {
            Self::Top(at) | Self::Bottom(at) => at,
        }
    }
}

impl Placement {
    pub fn apply(&self, element: &web_sys::HtmlElement) {
        let style = element.style();
        let set = |name, value: String| {
            let _ = style.set_property(name, &value);
        };
        set("left", format!("{}px", self.left));
        let (near, far, at) = match self.edge {
            Edge::Top(at) => ("top", "bottom", at),
            Edge::Bottom(at) => ("bottom", "top", at),
        };
        set(near, format!("{at}px"));
        set(far, "auto".to_owned());
    }
}

/// The window, in the coordinates of [`Anchor`].
pub fn viewport() -> (f64, f64) {
    (inner_size("innerWidth"), inner_size("innerHeight"))
}

/// Shows an element above everything else, next to `anchor`, and calls `on_dismiss` on
/// a press outside it or when the window changes size. `opener` is the button that
/// toggles the layer: a press on it is left to its own handler.
///
/// The element needs `popover="manual"`. One mounted inside another belongs to it: a
/// press in the inner one is inside both.
pub fn float(
    layer: NodeRef<html::Div>,
    anchor: Anchor,
    (side, align): (Side, Align),
    opener: Option<web_sys::Element>,
    on_dismiss: Callback<()>,
) {
    let placed = move |element: &web_sys::HtmlDivElement| {
        // Not the box on screen, which is smaller while the layer appears.
        let size = (element.offset_width(), element.offset_height());
        let size = (f64::from(size.0), f64::from(size.1));
        place(anchor, size, viewport(), side, align)
    };
    Effect::new(move || {
        let Some(element) = layer.get() else {
            return;
        };
        let _ = element.show_popover();
        let placed = placed(&element);
        placed.apply(&element);
        let origin = origin(anchor, &placed, element.offset_width().into(), side);
        let _ = (*element).style().set_property("--origin", &origin);
        // A stylesheet may ask for less.
        let _ = (*element).style().set_property(
            "max-height",
            &format!(
                "min({}px, var(--most, 100vh), 100dvh - {}px)", // not translated
                placed.max_height,
                placed.edge.distance() + EDGE,
            ),
        );
    });
    leave_on_cleanup(layer);
    // A layer that grows wider stays in the window. It never changes sides: a list that a
    // search makes shorter would jump.
    on_resize(layer, move || {
        if side != Side::Beside
            && let Some(element) = layer.try_get_untracked().flatten()
        {
            let left = format!("{}px", placed(&element).left);
            let _ = (*element).style().set_property("left", &left);
        }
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
    let width = inner_size("innerWidth");
    let resize = window_event_listener(leptos::ev::resize, move |_| {
        // The keyboard of a phone comes up for the field of the layer itself, which its
        // styles keep inside the window.
        let types = || {
            let field = document().active_element();
            let is_field = field
                .as_ref()
                .is_some_and(|field| matches!(&*field.tag_name(), "INPUT" | "TEXTAREA"));
            let layer = layer.get_untracked();
            is_field && layer.is_some_and(|layer| layer.contains(field.as_deref()))
        };
        if inner_size("innerWidth") != width || !types() {
            on_dismiss.run(());
        }
    });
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

/// Calls `f` when an element changes size, and once at first, for as long as the
/// component lives.
pub fn on_resize(node: NodeRef<html::Div>, f: impl Fn() + 'static) {
    let changed = Closure::<dyn Fn()>::new(f);
    let observer = web_sys::ResizeObserver::new(changed.as_ref().unchecked_ref()).ok();
    // Both live as long as the observation.
    let kept = StoredValue::new_local((observer, changed));
    Effect::new(move || {
        if let Some(node) = node.get() {
            kept.with_value(|(observer, _)| {
                if let Some(observer) = observer {
                    observer.observe(&node);
                }
            });
        }
    });
    on_cleanup(move || {
        kept.try_with_value(|(observer, _)| {
            if let Some(observer) = observer {
                observer.disconnect();
            }
        });
    });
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

    fn below(anchor: Anchor, size: (f64, f64)) -> Placement {
        place(anchor, size, VIEW, Side::Below, Align::Start)
    }

    #[test]
    fn opens_below_when_there_is_room() {
        let placed = below(button(100.0, 50.0), (200.0, 300.0));
        assert_eq!((placed.left, placed.edge), (100.0, Edge::Top(84.0)));
        assert_eq!(placed.max_height, 511.0);
    }

    #[test]
    fn flips_above_near_the_bottom_and_holds_on_to_the_anchor() {
        let placed = below(button(100.0, 500.0), (200.0, 300.0));
        assert_eq!(placed.edge, Edge::Bottom(104.0));
        assert_eq!(placed.max_height, 491.0);
    }

    #[test]
    fn a_layer_taller_than_both_sides_takes_the_larger_one() {
        let placed = below(button(0.0, 400.0), (200.0, 900.0));
        assert_eq!(
            (placed.edge, placed.max_height),
            (Edge::Bottom(204.0), 391.0)
        );
        let placed = below(button(0.0, 100.0), (200.0, 900.0));
        assert_eq!((placed.edge, placed.max_height), (Edge::Top(134.0), 461.0));
    }

    #[test]
    fn one_that_prefers_above_goes_below_only_without_room() {
        let above = |top, height| {
            place(
                button(0.0, top),
                (50.0, height),
                VIEW,
                Side::Above,
                Align::Start,
            )
            .edge
        };
        assert_eq!(above(300.0, 100.0), Edge::Bottom(304.0));
        assert_eq!(above(20.0, 100.0), Edge::Top(54.0));
        assert_eq!(above(400.0, 900.0), Edge::Bottom(204.0));
    }

    #[test]
    fn stays_inside_the_window() {
        assert_eq!(below(button(950.0, 0.0), (200.0, 10.0)).left, 795.0);
        assert_eq!(below(button(-50.0, 0.0), (200.0, 10.0)).left, 5.0);
        // Wider than the window: the start stays visible.
        assert_eq!(below(button(50.0, 0.0), (2000.0, 10.0)).left, 5.0);
        let tiny = place(
            Anchor::point(5.0, 700.0),
            (10.0, 10.0),
            (100.0, 5.0),
            Side::Below,
            Align::Start,
        );
        assert_eq!(tiny.max_height, 691.0);
    }

    #[test]
    fn edges_line_up_as_asked() {
        let left = |align| place(button(400.0, 0.0), (200.0, 10.0), VIEW, Side::Below, align).left;
        assert_eq!(left(Align::Start), 400.0);
        assert_eq!(left(Align::Center), 340.0);
        assert_eq!(left(Align::End), 280.0);
    }

    #[test]
    fn a_layer_grows_from_what_opened_it() {
        let from = |anchor, size: (f64, f64), side| {
            let placed = place(anchor, size, VIEW, side, Align::Start);
            origin(anchor, &placed, size.0, side)
        };
        assert_eq!(
            from(button(100.0, 50.0), (200.0, 300.0), Side::Below),
            "40px 0"
        );
        assert_eq!(
            from(button(100.0, 500.0), (200.0, 300.0), Side::Below),
            "40px 100%"
        );
        // Pushed back into the window, and narrower than its button.
        assert_eq!(
            from(button(950.0, 0.0), (200.0, 10.0), Side::Below),
            "195px 0"
        );
        assert_eq!(
            from(button(100.0, 50.0), (20.0, 10.0), Side::Below),
            "20px 0"
        );
        assert_eq!(
            from(button(100.0, 50.0), (200.0, 100.0), Side::Beside),
            "0 20px"
        );
        assert_eq!(
            from(button(800.0, 50.0), (200.0, 100.0), Side::Beside),
            "100% 20px"
        );
    }

    #[test]
    fn a_submenu_opens_beside_its_entry_and_turns_back_at_the_edge() {
        let beside = |anchor, size| place(anchor, size, VIEW, Side::Beside, Align::Start);
        let placed = beside(button(100.0, 50.0), (200.0, 100.0));
        assert_eq!((placed.left, placed.edge), (180.0, Edge::Top(45.0)));
        assert_eq!(beside(button(800.0, 50.0), (200.0, 100.0)).left, 600.0);
        // A tooltip leaves the menu, and stands level with its entry.
        let tip = beside(button(100.0, 50.0).out_of_menu(), (50.0, 20.0));
        assert_eq!((tip.left, tip.edge), (188.0, Edge::Top(50.0)));
        // No room on either side: it covers part of the first menu.
        assert_eq!(beside(button(100.0, 50.0), (900.0, 100.0)).left, 95.0);
        // Near the bottom it moves up instead of being cut.
        assert_eq!(
            beside(button(0.0, 590.0), (200.0, 100.0)).edge,
            Edge::Top(495.0)
        );
        assert_eq!(
            beside(button(0.0, 0.0), (200.0, 900.0)).edge,
            Edge::Top(5.0)
        );
    }
}
