//! Tooltips for every element with a `data-tip` attribute, with the shortcut found in
//! `data-tip-keys`. `data-tip-code` shows it as code, `data-tip-side="above"` prefers
//! that side and "beside" leaves what is below visible. One element serves the whole page and moves from one trigger to the next:
//!
//! ```ignore
//! view! { <a href="/usage" data-tip="Usage">…</a> }
//! ```

use super::float::{Align, Anchor, Side, place, viewport};
use crate::composer::input::touch;
use leptos::html;
use leptos::prelude::*;
use std::time::Duration;
use wasm_bindgen::JsCast;

const OPEN_AFTER: Duration = Duration::from_millis(600);
/// Going to another trigger this soon after a tooltip opens the next one at once.
const WARM: f64 = 400.0;
const CLOSE_AFTER: Duration = Duration::from_millis(100);
/// As long as the transition in `styles/ui.css`.
const FADE: Duration = Duration::from_millis(150);

#[derive(Clone, PartialEq)]
struct Tip {
    text: String,
    code: bool,
    side: Side,
    anchor: Anchor,
}

fn tipped(event: &web_sys::Event) -> Option<web_sys::Element> {
    let target = event.target()?.dyn_into::<web_sys::Element>().ok()?;
    target.closest("[data-tip]").ok().flatten()
}

/// `New thread (Ctrl+N)`
fn with_keys(text: String, keys: Option<String>) -> String {
    match keys.filter(|keys| !keys.is_empty()) {
        Some(keys) => format!("{text} ({keys})"),
        None => text,
    }
}

fn tip_of(element: &web_sys::Element) -> Option<Tip> {
    // It may have left the page, and an open menu says more than a tooltip.
    let expanded = element.get_attribute("aria-expanded").as_deref() == Some("true")
        && element.has_attribute("aria-haspopup");
    if !element.is_connected() || expanded {
        return None;
    }
    let text = element
        .get_attribute("data-tip")
        .filter(|t| !t.is_empty())?;
    Some(Tip {
        text: with_keys(text, element.get_attribute("data-tip-keys")),
        code: element.has_attribute("data-tip-code"),
        side: match element.get_attribute("data-tip-side").as_deref() {
            Some("above") => Side::Above,
            Some("beside") => Side::Beside,
            _ => Side::Below,
        },
        anchor: Anchor::of(element),
    })
}

#[component]
pub fn TooltipHost() -> impl IntoView {
    let shown = RwSignal::new(None::<Tip>);
    let leaving = RwSignal::new(false);
    let over = StoredValue::new_local(None::<web_sys::Element>);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    // When the last tooltip went away.
    let closed_at = StoredValue::new(f64::MIN);
    let node = NodeRef::<html::Div>::new();

    let cancel = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    };
    let after = move |delay: Duration, f: Box<dyn Fn()>| {
        cancel();
        timer.set_value(set_timeout_with_handle(f, delay).ok());
    };
    let remove = move || {
        shown.set(None);
        leaving.set(false);
    };
    let fade = move || {
        leaving.set(true);
        after(FADE, Box::new(remove));
    };
    let close = move || {
        if shown.with_untracked(Option::is_some) {
            closed_at.set_value(js_sys::Date::now());
            after(CLOSE_AFTER, Box::new(fade));
        } else {
            cancel();
        }
    };
    let arrive = move |event: &web_sys::Event| {
        let element = tipped(event);
        if over.with_value(|over| *over == element) {
            return;
        }
        over.set_value(element.clone());
        let Some(element) = element else {
            return close();
        };
        let show = move || {
            leaving.set(false);
            shown.set(tip_of(&element));
        };
        let warm = shown.with_untracked(Option::is_some)
            || js_sys::Date::now() - closed_at.get_value() < WARM;
        if warm {
            cancel();
            show();
        } else {
            after(OPEN_AFTER, Box::new(show));
        }
    };
    let leave = move || {
        over.set_value(None);
        close();
    };
    // At once: something else is happening.
    let stop = move || {
        cancel();
        if shown.with_untracked(Option::is_some) {
            remove();
        }
    };
    window_event_listener(leptos::ev::pointerover, move |event| {
        // A finger has no hover, and a long press opens the context menu.
        if event.pointer_type() == "mouse" {
            arrive(&event);
        }
    });
    window_event_listener(leptos::ev::focusin, move |event| {
        // Only when the browser itself would show a focus ring, so not after a click.
        let visible = tipped(&event).is_some_and(|e| e.matches(":focus-visible").unwrap_or(false));
        // On a phone, going back out of a menu gives a button its focus and its ring.
        if visible && !touch() {
            arrive(&event);
        }
    });
    window_event_listener(leptos::ev::focusout, move |_| leave());
    // The element stays under the pointer: keep it, so that it does not show again.
    window_event_listener(leptos::ev::pointerdown, move |_| stop());
    window_event_listener(leptos::ev::keydown, move |_| stop());

    Effect::new(move || {
        let (Some(tip), Some(node)) = (shown.get(), node.get()) else {
            if let Some(node) = node.get_untracked() {
                let _ = node.hide_popover();
            }
            return;
        };
        let _ = node.show_popover();
        // Not the bounding box, which is smaller while the tooltip grows into place.
        let size = (node.offset_width().into(), node.offset_height().into());
        let anchor = match tip.side {
            Side::Beside => tip.anchor.out_of_menu(),
            _ => tip.anchor,
        };
        place(anchor, size, viewport(), tip.side, Align::Center).apply(&node);
    });

    view! {
        <div
            class="tooltip"
            class:leaving=leaving
            class:code=move || shown.with(|tip| tip.as_ref().is_some_and(|tip| tip.code))
            popover="manual"
            role="tooltip"
            node_ref=node
        >
            {move || shown.get().map(|tip| tip.text)}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_follow_the_text_when_there_are_any() {
        let text = |keys: Option<&str>| with_keys("New".into(), keys.map(str::to_owned));
        assert_eq!(text(Some("Ctrl+N")), "New (Ctrl+N)");
        assert_eq!(text(Some("")), "New");
        assert_eq!(text(None), "New");
    }
}
