//! Showing and saving files of a machine. They come from someone's folders, so none of them
//! may ever run as a page: what the client does not know as a picture is only saved.

use crate::app::App;
use crate::net::link::Content;
use crate::phone::Phone;
use crate::ui::Toast;
use base64::{Engine, engine::general_purpose::STANDARD};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::{Attachment, ErrorCode, MEDIA_TYPES, RpcError};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, HtmlAnchorElement, Url};

const BYTES: &str = "application/octet-stream";
/// The server sends no larger icon.
const MAX_ICON: f64 = 256.0 * 1024.0;
/// How long the browser gets to start a download before its bytes are let go.
const SAVED_MS: u32 = 60_000;

/// Our own name for a type of picture without script, whatever the machine wrote around it.
fn raster(mime: &str) -> Option<&'static str> {
    let bare = mime.split(';').next().unwrap_or_default().trim();
    [
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/webp",
        "image/x-icon",
    ]
    .into_iter()
    .find(|known| known.eq_ignore_ascii_case(bare))
}

/// Our own name for a type of picture, video or sound. None of them holds script.
fn media_type(mime: &str) -> Option<&'static str> {
    let bare = mime.split(';').next().unwrap_or_default().trim();
    MEDIA_TYPES
        .iter()
        .copied()
        .find(|known| known.eq_ignore_ascii_case(bare))
}

/// The type of an icon. An SVG may hold script, so it is only shown from a `data:` address,
/// which browsers refuse to open as a page.
fn icon_type(mime: &str) -> Option<&'static str> {
    let bare = mime.split(';').next().unwrap_or_default().trim();
    if bare.eq_ignore_ascii_case("image/svg+xml") {
        Some("image/svg+xml")
    } else {
        raster(bare)
    }
}

fn typed(blob: &Blob, mime: &str) -> Option<Blob> {
    blob.slice_with_f64_and_f64_and_content_type(0.0, blob.size(), mime)
        .ok()
}

/// An address of this page for bytes it holds. The browser frees them when it is dropped.
pub struct ObjectUrl(String);

impl ObjectUrl {
    /// For `<img>`. `None` when it is not a type of picture that is safe to show.
    pub fn picture(blob: &Blob) -> Option<Self> {
        Self::new(&typed(blob, raster(&blob.type_())?)?)
    }

    /// For `<img>`, `<video>` and `<audio>`. `None` for a type that the workspace has no
    /// media of.
    pub fn media(blob: &Blob) -> Option<Self> {
        Self::new(&typed(blob, media_type(&blob.type_())?)?)
    }

    fn new(blob: &Blob) -> Option<Self> {
        Url::create_object_url_with_blob(blob).ok().map(Self)
    }

    pub fn address(&self) -> &str {
        &self.0
    }
}

impl Drop for ObjectUrl {
    fn drop(&mut self) {
        let _ = Url::revoke_object_url(&self.0);
    }
}

/// An icon as an address that holds it whole: the same icon gives the same address.
pub async fn icon_address(blob: &Blob) -> Option<String> {
    let mime = icon_type(&blob.type_())?;
    if blob.size() > MAX_ICON {
        return None;
    }
    let bytes = JsFuture::from(blob.array_buffer()).await.ok()?;
    let bytes = js_sys::Uint8Array::new(&bytes).to_vec();
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

/// Saves a file of a message on this device. `busy` is true meanwhile, and further presses
/// are ignored.
pub fn save(app: App, file: Attachment, busy: RwSignal<bool>) {
    if busy.get_untracked() {
        return;
    }
    busy.set(true);
    spawn_local(async move {
        let content = Content::Attachment(file.id);
        let outcome = match app.net.link().fetch(&content).await {
            Ok(blob) => match crate::phone::get() {
                Some(phone) => keep(phone, &blob, &file.name).await,
                None => offer(&blob, &file.name),
            },
            Err(error) => Err(error),
        };
        // The message may have left the screen.
        let _ = busy.try_set(false);
        if let Err(error) = outcome {
            let name = &file.name;
            let title = t!(
                format!("Could not download {name}"),
                format!("Impossible de télécharger {name}")
            );
            app.ui.toasts.show(Toast::error(title).text(error.message));
        }
    });
}

/// Hands bytes to the app, whose page has no downloads of its own.
async fn keep(phone: Phone, blob: &Blob, name: &str) -> Result<(), RpcError> {
    let bytes = JsFuture::from(blob.array_buffer()).await;
    let bytes = bytes.map_err(|_| crate::net::http::unreadable())?;
    phone.save(name, &js_sys::Uint8Array::new(&bytes).to_vec());
    Ok(())
}

/// Hands bytes to the browser's downloads.
pub fn offer(blob: &Blob, name: &str) -> Result<(), RpcError> {
    let refused = || {
        RpcError::new(
            ErrorCode::Internal,
            t!(
                "The browser refused to save it. Try again.",
                "Le navigateur a refusé de l’enregistrer. Réessayez."
            ),
        )
    };
    let blob = typed(blob, BYTES).ok_or_else(refused)?;
    let url = ObjectUrl::new(&blob).ok_or_else(refused)?;
    if !follow(url.address(), name) {
        return Err(refused());
    }
    spawn_local(async move {
        TimeoutFuture::new(SAVED_MS).await;
        drop(url);
    });
    Ok(())
}

/// Asks the browser to save what is at `address`. False when it refused.
pub fn follow(address: &str, name: &str) -> bool {
    let link = document()
        .create_element("a")
        .map(JsValue::from)
        .and_then(|link| link.dyn_into::<HtmlAnchorElement>());
    link.map(|link| {
        link.set_href(address);
        link.set_download(name);
        link.click();
    })
    .is_ok()
}

/// Saves bytes that the page holds, on a phone through the app.
pub fn save_blob(blob: &Blob, name: &str) -> bool {
    match crate::phone::get() {
        Some(phone) => {
            let (blob, name) = (blob.clone(), name.to_owned());
            spawn_local(async move {
                // Bytes that the page holds can be read.
                let _ = keep(phone, &blob, &name).await;
            });
            true
        }
        None => offer(blob, name).is_ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_pictures_are_shown() {
        assert_eq!(raster("image/png"), Some("image/png"));
        assert_eq!(raster(" Image/JPEG ; charset=x"), Some("image/jpeg"));
        for other in ["", "text/html", "image/svg+xml", "image/", "image/png2"] {
            assert_eq!(raster(other), None, "{other}");
        }
    }

    #[test]
    fn media_is_never_a_page_or_a_drawing_with_script() {
        assert_eq!(media_type("Video/MP4; codecs=x"), Some("video/mp4"));
        for other in ["", "text/html", "image/svg+xml", "application/octet-stream"] {
            assert_eq!(media_type(other), None, "{other}");
        }
    }

    #[test]
    fn icons_may_also_be_svg() {
        let svg = Some("image/svg+xml");
        assert_eq!(icon_type("image/svg+xml; charset=utf-8"), svg);
        assert_eq!(icon_type("image/x-icon"), Some("image/x-icon"));
        assert_eq!(icon_type("text/html"), None);
    }
}
