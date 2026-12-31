//! Colours for ranges of text, with nothing added to the page: the CSS Custom Highlight API.

use leptos::prelude::window;
use wasm_bindgen::{JsCast, JsValue};

/// Gives ranges the colours of `::highlight(name)`. Browsers without them only scroll.
pub fn paint(name: &str, ranges: &[web_sys::Range]) {
    let get = |of: &JsValue, name: &str| js_sys::Reflect::get(of, &name.into()).ok();
    let page: JsValue = window().into();
    let registry = get(&page, "CSS")
        .and_then(|css| get(&css, "highlights"))
        .filter(JsValue::is_object);
    // not translated: the name of a class of the browser
    let make = get(&page, "Highlight").and_then(|make| make.dyn_into::<js_sys::Function>().ok());
    let (Some(registry), Some(make)) = (registry, make) else {
        return;
    };
    // It has the methods of a map.
    let registry: js_sys::Map = registry.unchecked_into();
    if ranges.is_empty() {
        registry.delete(&name.into());
        return;
    }
    let ranges: js_sys::Array = ranges.iter().collect();
    if let Ok(highlight) = js_sys::Reflect::construct(&make, &ranges) {
        registry.set(&name.into(), &highlight);
    }
}
