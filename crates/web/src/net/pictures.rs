//! The pictures of messages, loaded once for every place that shows them.

use super::Net;
use super::content::ObjectUrl;
use super::link::{Content, Running};
use super::shelf::Shelf;
use leptos::prelude::*;
use rustycrew_proto::AttachmentId;

/// Pictures scrolled away, which come back without a request.
const KEPT_BYTES: u64 = 64 * 1024 * 1024;
/// An address that holds no picture: the browser shows its own mark and the text instead.
const BROKEN: &str = "data:,";

pub struct Picture {
    address: ArcRwSignal<Option<String>>,
    object: Option<ObjectUrl>,
    _loading: Running,
}

pub type Pictures = Shelf<Picture>;

pub fn none() -> Pictures {
    Shelf::new(KEPT_BYTES)
}

impl Net {
    /// The `src` of an attached picture, `None` while it loads. It belongs to the reactive
    /// owner that asks, and is let go with it.
    pub fn picture(&self, id: &AttachmentId) -> Signal<Option<String>> {
        let net = *self;
        let inner = self.inner();
        let known = inner
            .pictures
            .borrow_mut()
            .take(id)
            .map(|picture| picture.address.clone());
        let address = known.unwrap_or_else(|| {
            let address = ArcRwSignal::new(None);
            let picture = Picture {
                address: address.clone(),
                object: None,
                _loading: Running::start(load(net, id.clone(), address.clone())),
            };
            inner.pictures.borrow_mut().add(id.clone(), picture);
            address
        });
        let id = id.clone();
        on_cleanup(move || {
            if let Some(inner) = net.inner.try_get_value() {
                inner.pictures.borrow_mut().release(&id);
            }
        });
        RwSignal::from(address).into()
    }
}

/// A failure is not kept: the picture is asked for again the next time it is shown.
async fn load(net: Net, id: AttachmentId, address: ArcRwSignal<Option<String>>) {
    let fetched = net.link().fetch(&Content::Attachment(id.clone())).await;
    let picture = fetched
        .ok()
        .and_then(|blob| Some((ObjectUrl::picture(&blob)?, blob.size() as u64)));
    let Some((object, bytes)) = picture else {
        address.set(Some(BROKEN.to_owned()));
        return;
    };
    let shown = object.address().to_owned();
    if let Some(inner) = net.inner.try_get_value() {
        inner
            .pictures
            .borrow_mut()
            .loaded(&id, bytes, |picture| picture.object = Some(object));
        address.set(Some(shown));
    }
}
