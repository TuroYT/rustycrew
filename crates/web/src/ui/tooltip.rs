//! Tooltips for every element with a `data-tip` attribute, with the shortcut found in
//! `data-tip-keys`. One host serves the whole page:
//!
//! ```ignore
//! view! { <a href="/usage" data-tip="Usage">…</a> }
//! ```

use super::float::{Anchor, place};
use leptos::html;
use leptos::prelude::*;
use std::time::Duration;
use wasm_bindgen::JsCast;

const DELAY: Duration = Duration::from_millis(450);

#[derive(Clone, PartialEq)]
struct Tip {
    text: String,
    keys: Option<String>,
    anchor: Anchor,
}

fn tipped(event: &web_sys::Event) -> Option<web_sys::Element> {
    let target = event.target()?.dyn_into::<web_sys::Element>().ok()?;
    target.closest("[data-tip]").ok().flatten()
}

fn tip_of(element: &web_sys::Element) -> Option<Tip> {
    if !element.is_connected() {
        return None;
    }
    Some(Tip {
        text: element
            .get_attribute("data-tip")
            .filter(|t| !t.is_empty())?,
        keys: element
            .get_attribute("data-tip-keys")
            .filter(|k| !k.is_empty()),
        anchor: Anchor::of(element),
    })
}

#[component]
pub fn TooltipHost() -> impl IntoView {
    let shown = RwSignal::new(None::<Tip>);
    let over = StoredValue::new_local(None::<web_sys::Element>);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let node = NodeRef::<html::Div>::new();

    let cancel = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
        if shown.with_untracked(Option::is_some) {
            shown.set(None);
        }
    };
    let arrive = move |event: &web_sys::Event| {
        let element = tipped(event);
        if over.with_value(|over| *over == element) {
            return;
        }
        over.set_value(element.clone());
        cancel();
        let Some(element) = element else {
            return;
        };
        let show = move || shown.set(tip_of(&element));
        timer.set_value(set_timeout_with_handle(show, DELAY).ok());
    };
    let leave = move || {
        over.set_value(None);
        cancel();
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
        if visible {
            arrive(&event);
        }
    });
    window_event_listener(leptos::ev::focusout, move |_| leave());
    // The element stays under the pointer: keep it, so that it does not show again.
    window_event_listener(leptos::ev::pointerdown, move |_| cancel());
    window_event_listener(leptos::ev::keydown, move |_| cancel());

    Effect::new(move || {
        let (Some(tip), Some(node)) = (shown.get(), node.get()) else {
            if let Some(node) = node.get_untracked() {
                let _ = node.hide_popover();
            }
            return;
        };
        let _ = node.show_popover();
        let size = node.get_bounding_client_rect();
        let root = document().document_element();
        let viewport = root.map_or((0.0, 0.0), |root| {
            (root.client_width().into(), root.client_height().into())
        });
        let mut anchor = tip.anchor;
        // Centred on what it explains.
        anchor.left += (anchor.width - size.width()) / 2.0;
        let placed = place(anchor, (size.width(), size.height()), viewport);
        let style = (*node).style();
        let _ = style.set_property("left", &format!("{}px", placed.left));
        let _ = style.set_property("top", &format!("{}px", placed.top));
    });

    view! {
        <div class="tooltip" popover="manual" role="tooltip" node_ref=node>
            {move || shown.get().map(|tip| view! {
                <span>{tip.text}</span>
                {tip.keys.map(|keys| view! { <kbd>{keys}</kbd> })}
            })}
        </div>
    }
}
