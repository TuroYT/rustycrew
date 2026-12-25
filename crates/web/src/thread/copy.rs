//! Takes text out of the page: a button that copies and shows that it did, and a file.

use crate::app::use_app;
use crate::ui::{Icon, IconButton, Kind, Size, write_clipboard};
use base64::{Engine, engine::general_purpose::STANDARD};
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::time::Duration;
use wasm_bindgen::JsCast;

/// `text` is read when the button is pressed.
#[component]
pub fn CopyButton(
    /// Names the button until it is pressed.
    label: &'static str,
    #[prop(into)] text: Callback<(), String>,
    #[prop(default = Kind::GhostMuted)] kind: Kind,
    #[prop(default = Size::Xs)] size: Size,
) -> impl IntoView {
    let toasts = use_app().ui.toasts;
    let done = RwSignal::new(false);
    let copy = move |_| {
        let text = text.run(());
        spawn_local(async move {
            if write_clipboard(&text).await {
                done.try_set(true);
                set_timeout(
                    move || {
                        done.try_set(false);
                    },
                    Duration::from_secs(2),
                );
            } else {
                toasts.error("The browser refused to copy.".to_owned());
            }
        });
    };
    view! {
        <IconButton
            icon=Signal::derive(move || if done.get() { Icon::Check } else { Icon::Copy })
            label=Signal::derive(move || if done.get() { "Copied" } else { label }.to_owned())
            kind size
            class:copied=done
            on:click=copy
        />
    }
}

/// Saves text as a file on this device. Returns whether the browser let it.
pub fn download(name: &str, text: &str) -> bool {
    match crate::phone::get() {
        Some(phone) => {
            phone.save(name, text.as_bytes());
            true
        }
        None => save(name, text).is_some(),
    }
}

/// Saves what a `data:` address holds, such as an image.
pub fn download_url(name: &str, url: &str) -> bool {
    let Some(phone) = crate::phone::get() else {
        return follow(name, url).is_some();
    };
    let bytes = url
        .split_once(";base64,")
        .and_then(|(_, data)| STANDARD.decode(data).ok());
    if let Some(bytes) = &bytes {
        phone.save(name, bytes);
    }
    bytes.is_some()
}

fn follow(name: &str, url: &str) -> Option<()> {
    let link: web_sys::HtmlAnchorElement = document().create_element("a").ok()?.dyn_into().ok()?;
    link.set_href(url);
    link.set_download(name);
    link.click();
    Some(())
}

fn save(name: &str, text: &str) -> Option<()> {
    let parts = js_sys::Array::of1(&wasm_bindgen::JsValue::from_str(text));
    let blob = web_sys::Blob::new_with_str_sequence(&parts).ok()?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
    follow(name, &url)?;
    // The browser reads it after the click.
    set_timeout(
        move || {
            let _ = web_sys::Url::revoke_object_url(&url);
        },
        Duration::from_secs(10),
    );
    Some(())
}
