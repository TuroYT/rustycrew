//! Large images made smaller before they are sent: agents read them at a lower size anyway,
//! and the rest only costs tokens and time.

use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, File, HtmlCanvasElement, HtmlImageElement};

/// Longest side of an image that is sent, in pixels.
const MAX_EDGE: u32 = 2000;
const TYPE: &str = "image/webp";
const QUALITY: f64 = 0.92;

/// The size an image is sent at, or `None` when it is small enough.
fn fitted(width: u32, height: u32) -> Option<(u32, u32)> {
    let longest = width.max(height);
    if longest <= MAX_EDGE {
        return None;
    }
    let scale = f64::from(MAX_EDGE) / f64::from(longest);
    let side = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    Some((side(width), side(height)))
}

/// `shot.png` as `shot.webp`.
fn renamed(name: &str) -> String {
    let base = match name.rfind('.') {
        Some(at) if at > 0 => &name[..at],
        _ => name,
    };
    format!("{base}.webp")
}

/// Whether an image of this type can be drawn again without losing anything but size.
/// An animation would lose its movement.
pub fn can_shrink(mime: &str) -> bool {
    matches!(mime, "image/png" | "image/jpeg" | "image/webp")
}

/// The image at a size agents can use, or as it was when it is small already or cannot be
/// drawn.
pub async fn shrink(file: File) -> File {
    match smaller(&file).await {
        Some(small) if small.size() < file.size() => small,
        _ => file,
    }
}

async fn smaller(file: &File) -> Option<File> {
    let url = web_sys::Url::create_object_url_with_blob(file).ok()?;
    let image = load(&url).await;
    let small = match &image {
        Some(image) => redraw(image, &file.name()).await,
        None => None,
    };
    let _ = web_sys::Url::revoke_object_url(&url);
    small
}

async fn load(url: &str) -> Option<HtmlImageElement> {
    let image = HtmlImageElement::new().ok()?;
    let loaded = js_sys::Promise::new(&mut |yes, no| {
        image.set_onload(Some(&yes));
        image.set_onerror(Some(&no));
    });
    image.set_src(url);
    JsFuture::from(loaded).await.ok()?;
    Some(image)
}

async fn redraw(image: &HtmlImageElement, name: &str) -> Option<File> {
    let (width, height) = fitted(image.natural_width(), image.natural_height())?;
    let canvas: HtmlCanvasElement = web_sys::window()?
        .document()?
        .create_element("canvas")
        .ok()?
        .dyn_into()
        .ok()?;
    canvas.set_width(width);
    canvas.set_height(height);
    let context: web_sys::CanvasRenderingContext2d =
        canvas.get_context("2d").ok()??.dyn_into().ok()?;
    context
        .draw_image_with_html_image_element_and_dw_and_dh(
            image,
            0.0,
            0.0,
            width.into(),
            height.into(),
        )
        .ok()?;
    let made = js_sys::Promise::new(&mut |yes, _| {
        let give = Closure::once_into_js(move |blob: JsValue| {
            let _ = yes.call1(&JsValue::NULL, &blob);
        });
        // Without an answer the promise would never end.
        if canvas
            .to_blob_with_type_and_encoder_options(give.unchecked_ref(), TYPE, &QUALITY.into())
            .is_err()
        {
            let _ = give
                .unchecked_ref::<js_sys::Function>()
                .call1(&JsValue::NULL, &JsValue::NULL);
        }
    });
    let blob: Blob = JsFuture::from(made).await.ok()?.dyn_into().ok()?;
    // A browser that cannot write this type gives a PNG, which would be larger.
    if blob.type_() != TYPE {
        return None;
    }
    let options = web_sys::FilePropertyBag::new();
    options.set_type(TYPE);
    File::new_with_blob_sequence_and_options(&js_sys::Array::of1(&blob), &renamed(name), &options)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_too_large_is_made_smaller() {
        assert_eq!(fitted(MAX_EDGE, 10), None);
        assert_eq!(fitted(MAX_EDGE + 1, 100), Some((MAX_EDGE, 100)));
        assert_eq!(fitted(4000, 2000), Some((2000, 1000)));
        assert_eq!(fitted(2000, 4000), Some((1000, 2000)));
        // A line does not vanish.
        assert_eq!(fitted(1, 100_000), Some((1, 2000)));
        assert_eq!(fitted(0, 0), None);
    }

    #[test]
    fn the_name_follows_the_type() {
        assert_eq!(renamed("shot.png"), "shot.webp");
        assert_eq!(renamed("écran.été.jpeg"), "écran.été.webp");
        assert_eq!(renamed("shot"), "shot.webp");
        assert_eq!(renamed(".png"), ".png.webp");
    }

    #[test]
    fn animations_are_left_alone() {
        assert!(can_shrink("image/png"));
        assert!(!can_shrink("image/gif"));
        assert!(!can_shrink("text/plain"));
    }
}
