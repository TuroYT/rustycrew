//! Output of attached terminals.
//!
//! A view attaches with a callback and gets a replay, then every new byte exactly
//! once and in order, also across reconnections. Also remembers on this device how
//! terminals are grouped in the drawer and in each tab of the panel.

use crate::net::Net;
use crate::panel::terminal::groups::Layout;
use crate::prefs::storage;
use base64::{Engine, engine::general_purpose::STANDARD};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{TerminalAttach, TerminalDetach, TerminalReplay};
use rustycrew_proto::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// What a terminal view receives.
#[derive(Clone, Debug, PartialEq)]
pub enum Feed {
    /// Start over from these bytes: the first message, and again after a reconnection.
    Replay {
        info: TerminalInfo,
        bytes: Rc<[u8]>,
    },
    Output(Rc<[u8]>),
    Exited(i32),
    /// The terminal could not be attached.
    Failed(RpcError),
}

type Sink = Rc<dyn Fn(Feed)>;

/// What to do with bytes that start at some offset.
#[derive(Debug, PartialEq, Eq)]
enum Take {
    /// Skip this many bytes, already seen, and use the rest.
    From(usize),
    Nothing,
    /// Bytes are missing in between.
    Gap,
}

/// `next` is the offset of the first byte not received yet.
fn take(next: u64, offset: u64, len: usize) -> Take {
    if offset > next {
        return Take::Gap;
    }
    match usize::try_from(next - offset) {
        Ok(seen) if seen < len => Take::From(seen),
        _ => Take::Nothing,
    }
}

#[derive(Default)]
struct Attached {
    /// `None` while waiting for the replay.
    next: Option<u64>,
    sinks: Vec<(u64, Sink)>,
}

#[derive(Default)]
struct Inner {
    attached: HashMap<TerminalId, Attached>,
    last_key: u64,
}

/// Returned by [`Terminals::attach`], needed to detach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedKey {
    terminal: TerminalId,
    key: u64,
}

const LAYOUTS: &str = "rustycrew:terminal-layouts:v1";

/// The layouts with a terminal that still exists, and that of `changed`.
fn prune(layouts: &mut BTreeMap<String, Layout>, live: &[TerminalId], changed: &str) {
    layouts.retain(|view, layout| {
        view == changed || layout.order().iter().any(|id| live.contains(id))
    });
}

#[derive(Clone, Copy)]
pub struct Terminals {
    net: Net,
    inner: StoredValue<Rc<RefCell<Inner>>, LocalStorage>,
    layouts: RwSignal<BTreeMap<String, Layout>>,
    /// The terminal that takes the focus as soon as it shows: the user asked for it.
    wanted: RwSignal<Option<TerminalId>>,
}

impl Terminals {
    pub fn new(net: Net) -> Self {
        Self {
            net,
            inner: StoredValue::new_local(Rc::default()),
            layouts: RwSignal::new(storage::get_json(LAYOUTS).unwrap_or_default()),
            wanted: RwSignal::new(None),
        }
    }

    /// How the terminals of a view were arranged, some of them maybe gone. Tracked.
    pub fn layout(&self, view: &str) -> Option<Layout> {
        self.layouts.with(|layouts| layouts.get(view).cloned())
    }

    /// Remembers an arrangement. `live` is every terminal there is.
    pub fn arrange(&self, view: &str, layout: Layout, live: &[TerminalId]) {
        self.layouts.update(|layouts| {
            layouts.insert(view.to_owned(), layout);
            prune(layouts, live, view);
        });
        self.layouts
            .with_untracked(|layouts| storage::set(LAYOUTS, layouts));
    }

    /// Gives the focus to a terminal, once it shows.
    pub fn focus(&self, id: TerminalId) {
        self.wanted.set(Some(id));
    }

    /// Whether this terminal is to take the focus. Tracked, and true once.
    pub fn takes_focus(&self, id: &TerminalId) -> bool {
        let wanted = self.wanted.with(|wanted| wanted.as_ref() == Some(id));
        if wanted {
            self.wanted.set(None);
        }
        wanted
    }

    fn inner(&self) -> Rc<RefCell<Inner>> {
        self.inner.get_value()
    }

    /// Starts sending a terminal's output to `sink`. Call [`Terminals::detach`] in
    /// `on_cleanup`. Several views of one terminal may be attached at once.
    pub fn attach(&self, id: &TerminalId, sink: impl Fn(Feed) + 'static) -> FeedKey {
        let inner = self.inner();
        let key = {
            let mut inner = inner.borrow_mut();
            inner.last_key += 1;
            let key = inner.last_key;
            let attached = inner.attached.entry(id.clone()).or_default();
            attached.sinks.push((key, Rc::new(sink)));
            key
        };
        self.request(id);
        FeedKey {
            terminal: id.clone(),
            key,
        }
    }

    pub fn detach(&self, key: FeedKey) {
        let last = {
            let inner = self.inner();
            let mut inner = inner.borrow_mut();
            let Some(attached) = inner.attached.get_mut(&key.terminal) else {
                return;
            };
            attached.sinks.retain(|(known, _)| *known != key.key);
            let last = attached.sinks.is_empty();
            if last {
                inner.attached.remove(&key.terminal);
            }
            last
        };
        if last && self.net.is_live() {
            self.net
                .call_then(TerminalDetach { id: key.terminal }, |_| {});
        }
    }

    /// Asks for a replay, which every view of this terminal receives.
    fn request(&self, id: &TerminalId) {
        if let Some(attached) = self.inner().borrow_mut().attached.get_mut(id) {
            attached.next = None;
        }
        if !self.net.is_live() {
            return;
        }
        let this = *self;
        let id = id.clone();
        self.net.call_then(
            TerminalAttach { id: id.clone() },
            move |reply| match reply {
                Ok(replay) => this.replay(&id, replay),
                // A dropped connection attaches again by itself.
                Err(_) if !this.net.is_live() => {}
                Err(error) => this.send(&id, &Feed::Failed(error)),
            },
        );
    }

    fn replay(&self, id: &TerminalId, replay: TerminalReplay) {
        let Ok(bytes) = STANDARD.decode(&replay.data) else {
            let error = RpcError::new(
                ErrorCode::Internal,
                t!(
                    "The terminal's history is unreadable.",
                    "L’historique du terminal est illisible."
                ),
            );
            return self.send(id, &Feed::Failed(error));
        };
        if let Some(attached) = self.inner().borrow_mut().attached.get_mut(id) {
            attached.next = Some(replay.offset + bytes.len() as u64);
        }
        let feed = Feed::Replay {
            info: replay.info,
            bytes: bytes.into(),
        };
        self.send(id, &feed);
    }

    /// Attaches everything again after a reconnection.
    pub fn resume(&self) {
        let ids: Vec<TerminalId> = self.inner().borrow().attached.keys().cloned().collect();
        for id in ids {
            self.request(&id);
        }
    }

    pub fn event(&self, id: &TerminalId, event: TerminalEvent) {
        let (offset, bytes) = match event {
            TerminalEvent::Exited { code } => return self.send(id, &Feed::Exited(code)),
            TerminalEvent::Unknown => return,
            TerminalEvent::Output { offset, data } => match STANDARD.decode(data) {
                Ok(bytes) => (offset, bytes),
                Err(_) => return self.request(id),
            },
        };
        let taken = {
            let inner = self.inner();
            let mut inner = inner.borrow_mut();
            let Some(next) = inner.attached.get_mut(id).and_then(|a| a.next.as_mut()) else {
                return;
            };
            let taken = take(*next, offset, bytes.len());
            if matches!(taken, Take::From(_)) {
                *next = offset + bytes.len() as u64;
            }
            taken
        };
        match taken {
            Take::From(seen) => self.send(id, &Feed::Output(bytes[seen..].into())),
            Take::Nothing => {}
            Take::Gap => self.request(id),
        }
    }

    fn send(&self, id: &TerminalId, feed: &Feed) {
        // Cloned first: a sink may attach or detach.
        let sinks: Vec<Sink> = self
            .inner()
            .borrow()
            .attached
            .get(id)
            .map(|attached| {
                attached
                    .sinks
                    .iter()
                    .map(|(_, sink)| sink.clone())
                    .collect()
            })
            .unwrap_or_default();
        for sink in sinks {
            sink(feed.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::terminal::groups::Group;

    #[test]
    fn layouts_without_a_terminal_are_forgotten() {
        let layout = |id: &str| Layout {
            groups: vec![Group::single(id.into())],
            active: None,
        };
        let mut layouts = BTreeMap::from([
            ("kept".to_owned(), layout("a")),
            ("gone".to_owned(), layout("b")),
            ("new".to_owned(), Layout::default()),
        ]);
        prune(&mut layouts, &["a".into()], "new");
        assert_eq!(layouts.keys().collect::<Vec<_>>(), ["kept", "new"]);
    }

    #[test]
    fn bytes_are_used_once_and_gaps_are_noticed() {
        assert_eq!(take(10, 10, 5), Take::From(0));
        assert_eq!(take(10, 8, 5), Take::From(2));
        assert_eq!(take(10, 5, 5), Take::Nothing);
        assert_eq!(take(10, 6, 5), Take::From(4));
        assert_eq!(take(10, 0, 0), Take::Nothing);
        assert_eq!(take(10, 10, 0), Take::Nothing);
        assert_eq!(take(10, 11, 5), Take::Gap);
        assert_eq!(take(u64::MAX, 0, 1), Take::Nothing);
    }
}
