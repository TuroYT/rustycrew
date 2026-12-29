//! Points at an element of the page, to put it into the message.

use super::attach;
use super::input::Hands;
use super::place::over;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::PageElement;
use rustycrew_proto::rpc::BrowserElementAt;
use web_sys::PointerEvent;

/// `Copy` for its handlers.
#[derive(Clone, Copy)]
struct Picker {
    hands: Hands,
    /// The element under the pointer.
    found: RwSignal<Option<PageElement>>,
    asking: StoredValue<bool>,
    /// Where the pointer went meanwhile.
    next: StoredValue<Option<(f64, f64)>>,
}

impl Picker {
    /// Asks what is there, one question at a time: only the last place matters.
    fn point(self, at: (f64, f64)) {
        if self.asking.get_value() {
            return self.next.set_value(Some(at));
        }
        self.asking.set_value(true);
        let page = self.hands.page;
        let call = BrowserElementAt {
            id: page.id(),
            x: at.0,
            y: at.1,
        };
        page.app.net.call_then(call, move |reply| {
            if self.asking.try_set_value(false).is_some() {
                return;
            }
            if let Ok(found) = reply {
                self.found.set(found);
            }
            if let Some(Some(next)) = self.next.try_update_value(Option::take) {
                self.point(next);
            }
        });
    }

    fn take(self, event: &PointerEvent) {
        event.prevent_default();
        let Some((x, y)) = self.hands.locate(event) else {
            return;
        };
        let page = self.hands.page;
        let call = BrowserElementAt {
            id: page.id(),
            x,
            y,
        };
        page.app.run_then(call, move |found| match found {
            Some(found) => {
                page.picking.set(false);
                attach::element(page, found);
            }
            None => page.app.ui.toasts.info(t!(
                "There is no element here.",
                "Il n’y a aucun élément ici."
            )),
        });
    }
}

/// Lies over the picture of the page while an element is being picked.
#[component]
pub fn Pick(hands: Hands) -> impl IntoView {
    let picker = Picker {
        hands,
        found: RwSignal::new(None),
        asking: StoredValue::new(false),
        next: StoredValue::new(None),
    };
    let page = hands.page;
    crate::layout::on_escape(|| true, move || page.picking.set(false));
    let mark = move || {
        let found = picker.found.get()?;
        let [left, top, width, height] = over(&found.area, hands.extent.get());
        Some(view! {
            <div
                class="browser-mark"
                style:left=format!("{left}%") style:top=format!("{top}%")
                style:width=format!("{width}%") style:height=format!("{height}%")
            >
                <span class="truncate" class:under={top < 8.0}>{found.selector}</span>
            </div>
        })
    };
    crate::phone::layer();
    let layer = crate::phone::get().map(|_| "");
    view! {
        <div
            class="browser-pick" data-takes-escape="everywhere" data-layer=layer
            on:pointermove=move |event| {
                if let Some(at) = hands.locate(&event) {
                    picker.point(at);
                }
            }
            on:pointerup=move |event| picker.take(&event)
        >
            {mark}
        </div>
    }
}
