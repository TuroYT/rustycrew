//! Pictures of the pages that are on screen here.
//!
//! A view watches a page with a callback, and gets each picture of it, also after a
//! reconnection. The server sends nothing for a page that nobody watches.

use crate::net::Net;
use leptos::prelude::*;
use rustycrew_proto::rpc::{BrowserSeen, BrowserUnwatch, BrowserWatch};
use rustycrew_proto::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The room there is for a page, in CSS pixels, and how many pixels of the screen each takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

/// What the view of a page receives.
#[derive(Clone, Debug, PartialEq)]
pub enum Sight {
    /// The browser is there, pictures follow.
    Begins,
    Picture(BrowserFrame),
    /// The page cannot be shown.
    Failed(RpcError),
}

type Sink = Rc<dyn Fn(Sight)>;

struct Watched {
    key: u64,
    room: Room,
    sink: Sink,
}

#[derive(Default)]
struct Inner {
    watched: HashMap<BrowserTabId, Watched>,
    last_key: u64,
}

/// Returned by [`Pages::watch`], needed to stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchKey {
    page: BrowserTabId,
    key: u64,
}

#[derive(Clone, Copy)]
pub struct Pages {
    net: Net,
    inner: StoredValue<Rc<RefCell<Inner>>, LocalStorage>,
    /// Tabs whose address field takes the focus as soon as it shows: the user made them.
    wanted: RwSignal<Option<BrowserTabId>>,
}

impl Pages {
    pub fn new(net: Net) -> Self {
        Self {
            net,
            inner: StoredValue::new_local(Rc::default()),
            wanted: RwSignal::new(None),
        }
    }

    fn inner(&self) -> Rc<RefCell<Inner>> {
        self.inner.get_value()
    }

    /// Starts sending pictures of a page to `sink`, instead of to the view that had them
    /// before. Call [`Pages::unwatch`] in `on_cleanup`.
    pub fn watch(&self, id: &BrowserTabId, room: Room, sink: impl Fn(Sight) + 'static) -> WatchKey {
        let key = {
            let inner = self.inner();
            let mut inner = inner.borrow_mut();
            inner.last_key += 1;
            let key = inner.last_key;
            let watched = Watched {
                key,
                room,
                sink: Rc::new(sink),
            };
            inner.watched.insert(id.clone(), watched);
            key
        };
        self.request(id);
        WatchKey {
            page: id.clone(),
            key,
        }
    }

    /// The view changed its size.
    pub fn resize(&self, key: &WatchKey, room: Room) {
        let changed = {
            let inner = self.inner();
            let mut inner = inner.borrow_mut();
            let watched = inner.watched.get_mut(&key.page);
            watched
                .filter(|watched| watched.key == key.key && watched.room != room)
                .map(|watched| watched.room = room)
        };
        if changed.is_some() {
            self.request(&key.page);
        }
    }

    pub fn unwatch(&self, key: &WatchKey) {
        let gone = {
            let inner = self.inner();
            let mut inner = inner.borrow_mut();
            let own = inner
                .watched
                .get(&key.page)
                .is_some_and(|watched| watched.key == key.key);
            own && inner.watched.remove(&key.page).is_some()
        };
        if gone && self.net.is_live() {
            let id = key.page.clone();
            self.net.call_then(BrowserUnwatch { id }, |_| {});
        }
    }

    /// The last picture is on the screen: the next one may come.
    pub fn seen(&self, id: &BrowserTabId, number: u64) {
        if self.net.is_live() {
            let id = id.clone();
            self.net.call_then(BrowserSeen { id, number }, |_| {});
        }
    }

    fn request(&self, id: &BrowserTabId) {
        let room = self.inner().borrow().watched.get(id).map(|w| w.room);
        let Some(room) = room.filter(|_| self.net.is_live()) else {
            return;
        };
        let this = *self;
        let id = id.clone();
        let call = BrowserWatch {
            id: id.clone(),
            width: room.width,
            height: room.height,
            scale: room.scale,
        };
        self.net.call_then(call, move |reply| match reply {
            Ok(()) => this.send(&id, Sight::Begins),
            // A dropped connection asks again by itself.
            Err(_) if !this.net.is_live() => {}
            Err(error) => this.send(&id, Sight::Failed(error)),
        });
    }

    /// Asks for the pictures of a page again, after something was put right.
    pub fn again(&self, id: &BrowserTabId) {
        self.request(id);
    }

    /// Asks for everything again after a reconnection.
    pub fn resume(&self) {
        let ids: Vec<BrowserTabId> = self.inner().borrow().watched.keys().cloned().collect();
        for id in ids {
            self.request(&id);
        }
    }

    pub fn frame(&self, id: &BrowserTabId, frame: BrowserFrame) {
        self.send(id, Sight::Picture(frame));
    }

    fn send(&self, id: &BrowserTabId, sight: Sight) {
        // Not borrowed while it runs: the view may stop watching.
        let sink = self
            .inner()
            .borrow()
            .watched
            .get(id)
            .map(|watched| watched.sink.clone());
        if let Some(sink) = sink {
            sink(sight);
        }
    }

    /// Gives the focus to the address of a tab, once it shows.
    pub fn focus(&self, id: BrowserTabId) {
        self.wanted.set(Some(id));
    }

    /// Whether the address of this tab is to take the focus. Tracked, and true once.
    pub fn takes_focus(&self, id: &BrowserTabId) -> bool {
        let wanted = self.wanted.with(|wanted| wanted.as_ref() == Some(id));
        if wanted {
            self.wanted.set(None);
        }
        wanted
    }
}
