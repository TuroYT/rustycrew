//! The caret that glides from place to place, and the new letters that settle in. Both are
//! drawn over the text, which is never touched: where the place of the caret is not certain,
//! and on touch screens with their handles, the caret of the browser stays.

use super::{Field, spot};
use crate::ui::motion::moves;
use leptos::html;
use leptos::prelude::*;
use std::ops::Range;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

/// Says on the field that the caret of the browser is not to be seen.
const OWN: &str = "own-caret";

#[derive(Clone, Copy)]
pub struct Glide {
    layer: NodeRef<html::Div>,
    caret: NodeRef<html::Div>,
    state: StoredValue<State, LocalStorage>,
}

#[derive(Default)]
struct State {
    /// A frame is asked for.
    queued: bool,
    /// Go there at once.
    snap: bool,
    /// What was just typed.
    fresh: Option<Range<usize>>,
    /// Where the caret is drawn, while it is.
    at: Option<(i32, i32, i32)>,
    beat: bool,
}

impl Glide {
    pub fn new() -> Self {
        Self {
            layer: NodeRef::new(),
            caret: NodeRef::new(),
            state: StoredValue::new_local(State::default()),
        }
    }
}

fn has_mouse() -> bool {
    // not translated
    let query = window().match_media("(pointer: fine)");
    query.ok().flatten().is_some_and(|query| query.matches())
}

impl Field {
    pub(super) fn caret_layer(&self) -> impl IntoView + use<> {
        let glide = self.glide;
        view! {
            <div class="field-glide" aria-hidden="true" node_ref=glide.layer
                on:animationend=move |event| {
                    let target = event.target().and_then(|target| target.dyn_into::<Element>().ok());
                    if let Some(veil) = target.filter(|one| one.class_name() == "field-veil") {
                        veil.remove();
                    }
                }
            >
                <div class="field-caret" node_ref=glide.caret hidden></div>
            </div>
        }
    }

    /// Brings the drawn caret where the caret is, at the next frame: the page is measured
    /// once however much happened.
    pub(super) fn move_caret(&self) {
        let field = *self;
        let is_first = self.glide.state.try_update_value(|state| {
            let first = !state.queued;
            state.queued = true;
            first
        });
        if is_first == Some(true) {
            request_animation_frame(move || field.paint_caret());
        }
    }

    pub(super) fn snap_caret(&self) {
        self.glide.state.try_update_value(|state| state.snap = true);
        self.move_caret();
    }

    /// Characters just typed come in softly.
    pub(super) fn settle(&self, range: Range<usize>) {
        if moves() && !range.is_empty() {
            self.glide
                .state
                .update_value(|state| state.fresh = Some(range));
            self.move_caret();
        }
    }

    fn paint_caret(&self) {
        let Some((snap, fresh)) = self.glide.state.try_update_value(|state| {
            state.queued = false;
            (std::mem::take(&mut state.snap), state.fresh.take())
        }) else {
            return;
        };
        let nodes = (
            self.element(),
            self.glide.layer.try_get_untracked().flatten(),
            self.glide.caret.try_get_untracked().flatten(),
        );
        let (Some(element), Some(layer), Some(caret)) = nodes else {
            return;
        };
        let selection = self.selection.get_untracked();
        let is_wanted = self.focused.get_untracked()
            && selection.is_empty()
            && !self.is_composing()
            && has_mouse();
        let frame = layer.get_bounding_client_rect();
        let view = element.get_bounding_client_rect();
        let found = is_wanted
            .then(|| self.with_reading(&element, |reading| spot::of(reading, selection.start)))
            .flatten()
            // Scrolled out of the field.
            .filter(|spot| spot.bottom() > view.top() && spot.top < view.bottom());
        let at = found.map(|spot| {
            (
                (spot.left - frame.left()).round() as i32,
                (spot.top - frame.top()).round() as i32,
                spot.height.round() as i32,
            )
        });
        self.draw_caret(&element, &caret, at, snap);
        if let Some(fresh) = fresh.filter(|_| !self.is_composing()) {
            let found = self.with_reading(&element, |reading| spot::around(reading, &fresh));
            if let Some(found) = found {
                veil(&layer, &found, &frame);
            }
        }
    }

    fn draw_caret(
        &self,
        element: &HtmlElement,
        caret: &HtmlElement,
        at: Option<(i32, i32, i32)>,
        snap: bool,
    ) {
        let Some((was, beat)) = self.glide.state.try_update_value(|state| {
            let was = std::mem::replace(&mut state.at, at);
            if was != at {
                state.beat = !state.beat;
            }
            (was, state.beat)
        }) else {
            return;
        };
        let _ = element.class_list().toggle_with_force(OWN, at.is_some());
        caret.set_hidden(at.is_none());
        let Some((x, y, height)) = at else {
            return;
        };
        if was == at {
            return;
        }
        let glides = was.is_some() && !snap && moves();
        let _ = caret.class_list().toggle_with_force("gliding", glides);
        let _ = caret.set_attribute("data-beat", if beat { "1" } else { "0" });
        let style = caret.style();
        // not translated
        let _ = style.set_property("transform", &format!("translate({x}px, {y}px)"));
        let _ = style.set_property("height", &format!("{height}px"));
    }
}

/// A piece of the background over new letters, which fades away.
fn veil(layer: &web_sys::HtmlDivElement, over: &web_sys::DomRect, frame: &web_sys::DomRect) {
    let Ok(veil) = document().create_element("div") else {
        return;
    };
    veil.set_class_name("field-veil");
    let style = veil.unchecked_ref::<HtmlElement>().style();
    let _ = style.set_property(
        "transform",
        &format!(
            // not translated
            "translate({}px, {}px)",
            over.left() - frame.left(),
            over.top() - frame.top()
        ),
    );
    let _ = style.set_property("width", &format!("{}px", over.width()));
    let _ = style.set_property("height", &format!("{}px", over.height()));
    let _ = layer.append_child(&veil);
}
