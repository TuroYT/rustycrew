//! The composer gliding from the middle of the start screen to the foot of the thread that
//! its first message starts.

use crate::app::App;
use crate::ui::motion::{Spring, after_layout, bring};
use leptos::prelude::*;
use std::cell::Cell;
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

/// A place older than this belongs to another gesture.
const FRESH_MS: i64 = 1500;

thread_local! {
    static PLACE: Cell<Option<(f64, i64)>> = const { Cell::new(None) };
}

fn form() -> Option<HtmlElement> {
    // not translated
    let form = document().query_selector(".main .composer").ok()??;
    form.dyn_into().ok()
}

/// Notes where the composer is, right before the screen changes under it.
pub fn remember_place() {
    let top = form().map(|form| form.get_bounding_client_rect().bottom());
    PLACE.set(top.map(|top| (top, crate::clock::now())));
}

/// Lets the composer that was just mounted glide from the place noted, if any.
pub(super) fn arrive() {
    let Some((from, at)) = PLACE.take() else {
        return;
    };
    if crate::clock::now() - at > FRESH_MS {
        return;
    }
    after_layout(move || {
        let Some(form) = form() else {
            return;
        };
        let distance = from - form.get_bounding_client_rect().bottom();
        bring(&form, (0.0, distance), (0.0, 0.0), Spring::MOVE, || ());
    });
}

/// Whether the user is at something with the keyboard, or in a layer over the page: taking
/// the focus would get in their way.
fn is_busy_elsewhere() -> bool {
    let Some(focused) = crate::ui::focused() else {
        return false;
    };
    matches!(focused.matches(":focus-visible"), Ok(true)) && focused.tag_name() != "BODY"
        || matches!(document().query_selector("[data-layer]"), Ok(Some(_)))
}

/// Puts the focus in the message field of a screen that was just opened, so that one can
/// write at once. Not on a touch screen, where it would raise the keyboard.
pub fn arrive_focused(app: App) {
    request_animation_frame(move || {
        if !super::input::touch() && !is_busy_elsewhere() {
            app.commands.run("composer.focus");
        }
    });
}
