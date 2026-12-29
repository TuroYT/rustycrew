//! Takes text out of the page: a button that copies and shows that it did, and a file.

use crate::app::use_app;
use crate::net::content;
use crate::ui::{Icon, IconButton, Kind, Size, write_clipboard};
use base64::{Engine, engine::general_purpose::STANDARD};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use std::time::Duration;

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
                toasts.error(
                    t!(
                        "The browser refused to copy.",
                        "Le navigateur a refusé la copie."
                    )
                    .to_owned(),
                );
            }
        });
    };
    view! {
        <IconButton
            icon=Signal::derive(move || if done.get() { Icon::Check } else { Icon::Copy })
            label=Signal::derive(move || if done.get() { t!("Copied", "Copié") } else { label }.to_owned())
            kind size
            class:copied=done
            on:click=copy
        />
    }
}

/// Saves text as a file on this device. Returns whether the browser let it.
pub fn download(name: &str, text: &str) -> bool {
    save(name, text.as_bytes())
}

/// Saves what a `data:` address holds, such as an image.
pub fn download_url(name: &str, url: &str) -> bool {
    url.split_once(";base64,")
        .and_then(|(_, data)| STANDARD.decode(data).ok())
        .is_some_and(|bytes| save(name, &bytes))
}

fn save(name: &str, bytes: &[u8]) -> bool {
    if let Some(phone) = crate::phone::get() {
        phone.save(name, bytes);
        return true;
    }
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    web_sys::Blob::new_with_u8_array_sequence(&parts)
        .is_ok_and(|blob| content::offer(&blob, name).is_ok())
}
