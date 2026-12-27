//! One tab: what clients know of it, and what this server keeps beside.

use super::{
    guard::{Inside, Trust},
    stream::{Stream, Viewer},
};
use crate::hub::{ClientId, Hub};
use rustycrew_browser::{
    Page,
    address::{self, BLANK},
    page::{self, Metrics},
    tree::short_address,
};
use rustycrew_proto::*;
use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Notify;
use url::Url;

/// Two changes of a tab are not sent closer than this: a page may change its title as often as
/// it likes.
const QUIET: Duration = Duration::from_millis(120);
/// The mark that the agent acts stays between its actions.
const ACTING: Duration = Duration::from_secs(4);
const MAX_TITLE: usize = 200;
const MAX_ADDRESS: usize = 8 * 1024;
const REMEMBERED: usize = 200;
const MAX_REQUESTS: usize = 500;
pub const MAX_LINE: usize = 2000;
/// For a tab that nobody has looked at yet.
const UNSEEN: (u32, u32) = (1280, 800);

pub struct Tab {
    pub info: BrowserTab,
    sent: Option<BrowserTab>,
    sent_at: Option<Instant>,
    pub live: Option<Live>,
    pub viewers: HashMap<ClientId, Viewer>,
    /// The one whose panel gives a page its size: the last that did something.
    pub lead: Option<ClientId>,
    /// Since when nobody has had the page on a screen.
    pub left: Option<Instant>,
    pub trust: Trust,
    /// An agent has used this tab: see [`super::guard`].
    pub is_guarded: bool,
    /// The address with the name and the password that may be in it.
    address: String,
    pub acts_until: Option<Instant>,
    pub used: Instant,
    /// Woken on every change, for whoever waits for a dialog or for the page to load.
    pub changed: Arc<Notify>,
    pub records: Records,
}

/// What exists only while the browser has the page.
pub struct Live {
    pub page: Page,
    pub is_painted: bool,
    /// Numbers of elements in the last description of the page, for the agent.
    pub refs: HashMap<u32, i64>,
    pub last_ref: u32,
    /// The document shown, and where the last documents came from.
    pub loader: String,
    pub came_from: Option<(String, IpAddr)>,
    pub inside: Inside,
    /// Messages of this document that were too large to be read.
    pub excesses: u8,
    pub failure: Option<(String, String)>,
    pub stream: Stream,
    metrics: Option<Metrics>,
}

impl Live {
    pub fn new(page: Page) -> Self {
        Self {
            page,
            is_painted: true,
            refs: HashMap::new(),
            last_ref: 0,
            loader: String::new(),
            came_from: None,
            inside: Inside::default(),
            excesses: 0,
            failure: None,
            stream: Stream::default(),
            metrics: None,
        }
    }
}

/// What the page wrote and what failed to load, for the agent.
#[derive(Default)]
pub struct Records {
    pub lines: VecDeque<Line>,
    /// Requests on their way: method and address.
    pub requests: HashMap<String, (String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub at: Millis,
    /// `log`, `warning`, `error`, `network`…
    pub kind: String,
    pub text: String,
}

impl Records {
    pub fn add(&mut self, at: Millis, kind: &str, text: &str) {
        if self.lines.len() == REMEMBERED {
            self.lines.pop_front();
        }
        self.lines.push_back(Line {
            at,
            kind: kind.to_owned(),
            text: crate::util::first_chars(text, MAX_LINE).to_owned(),
        });
    }

    pub fn request(&mut self, id: &str, method: &str, address: &str) {
        // Those that never end would pile up.
        if self.requests.len() >= MAX_REQUESTS {
            self.requests.clear();
        }
        let request = (method.to_owned(), short_address(address));
        self.requests.insert(id.to_owned(), request);
    }
}

impl Tab {
    pub fn new(id: BrowserTabId, thread_id: ThreadId, now: Millis) -> Self {
        Self {
            info: BrowserTab::new(id, thread_id, now),
            sent: None,
            sent_at: None,
            live: None,
            viewers: HashMap::new(),
            lead: None,
            left: None,
            trust: Trust::default(),
            is_guarded: false,
            address: String::new(),
            acts_until: None,
            used: Instant::now(),
            changed: Arc::default(),
            records: Records::default(),
        }
    }

    pub fn is_watched(&self) -> bool {
        !self.viewers.is_empty()
    }

    /// Tells the clients what changed, not more often than they can follow. The rest is sent
    /// by the next tick, which only comes while there is a page.
    pub fn publish(&mut self, hub: &Hub) {
        self.changed.notify_waiters();
        let is_recent = self.live.is_some() && self.sent_at.is_some_and(|at| at.elapsed() < QUIET);
        if self.sent.as_ref() == Some(&self.info) || is_recent {
            return;
        }
        self.sent = Some(self.info.clone());
        self.sent_at = Some(Instant::now());
        hub.shell(ShellChange::BrowserTab {
            tab: self.info.clone(),
        });
    }

    pub fn set_title(&mut self, title: &str) {
        // An empty tab has no name of its own.
        let title = if title == BLANK { "" } else { title };
        self.info.title = crate::util::first_chars(title.trim(), MAX_TITLE).to_owned();
    }

    pub fn set_url(&mut self, url: &str) {
        // Whole, to open it again, unless it holds the page itself.
        self.address = match url.starts_with("http") {
            true => crate::util::first_chars(url, MAX_ADDRESS).to_owned(),
            false => short_address(url),
        };
        self.info.url = address::without_user(&self.address);
    }

    /// Where the tab is, to go there again.
    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn starts(&mut self, url: &Url) {
        self.set_url(url.as_str());
        self.set_title("");
        self.info.error = None;
        self.info.notice = None;
        self.info.menu = None;
    }

    pub fn failed(&mut self, error: &str, url: &str) {
        // Another address was asked for meanwhile, or the answer was a download.
        if error.ends_with("ERR_ABORTED") {
            return;
        }
        self.info.error = Some(page::explain(error, url));
        self.set_url(url);
    }

    pub fn attach(&mut self, live: Live) {
        self.live = Some(live);
        self.info.state = BrowserState::Ready;
        self.info.error = None;
        self.records = Records::default();
        // The page asks for nothing yet.
        if std::mem::take(&mut self.is_guarded) {
            self.guard();
        }
        self.show();
    }

    /// The page is gone, the tab stays.
    pub fn lose(&mut self, state: BrowserState) {
        self.live = None;
        self.info.state = state;
        self.info.dialog = None;
        self.info.menu = None;
        self.info.can_go_back = false;
        self.info.can_go_forward = false;
        self.end_act();
        for viewer in self.viewers.values_mut() {
            viewer.forget();
        }
    }

    /// The page, drawn again if nobody had looked for a while.
    pub fn wake(&mut self) -> Option<Page> {
        self.used = Instant::now();
        let live = self.live.as_mut()?;
        if !live.is_painted {
            live.is_painted = true;
            live.page.paint(true);
        }
        Some(live.page.clone())
    }

    pub fn metrics(&self) -> Metrics {
        let lead = self.lead.and_then(|lead| self.viewers.get(&lead));
        let viewer = lead.or(self.viewers.values().next());
        let of_panel = viewer.map_or(UNSEEN, |viewer| (viewer.width, viewer.height));
        let (size, is_mobile) = match self.info.viewport {
            Viewport::Phone | Viewport::Tablet => (self.info.viewport.size(), true),
            _ => (self.info.viewport.size(), false),
        };
        let (width, height) = size.unwrap_or(of_panel);
        let zoom = f64::from(self.info.zoom) / 100.0;
        let scaled = |size: u32| ((f64::from(size) / zoom).round() as u32).max(1);
        Metrics {
            width: scaled(width),
            height: scaled(height),
            scale: viewer.map_or(1.0, |viewer| viewer.scale) * zoom,
            is_mobile,
        }
    }

    /// Lays the page out and draws it as this tab and its viewers want it.
    pub fn show(&mut self) {
        let metrics = self.metrics();
        let watched = self.is_watched();
        let dark = self.info.dark;
        let Some(live) = &mut self.live else {
            return;
        };
        if live.metrics != Some(metrics) {
            if live.metrics.is_none() {
                live.page.set_dark(dark);
            }
            live.metrics = Some(metrics);
            live.stream.forget_best();
            live.page.set_metrics(metrics);
        }
        live.stream.cast(&live.page, metrics, watched);
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.info.dark = dark;
        if let Some(live) = &self.live {
            live.page.set_dark(dark);
        }
    }

    pub fn act(&mut self) {
        self.info.agent_acts = true;
        self.acts_until = Some(Instant::now() + ACTING);
    }

    pub fn end_act(&mut self) {
        self.info.agent_acts = false;
        self.acts_until = None;
    }

    /// Where the page came from, when the browser said so. `None` when only its address can
    /// tell.
    pub fn origin(&self) -> Option<IpAddr> {
        let live = self.live.as_ref()?;
        let (loader, ip) = live.came_from.as_ref()?;
        (*loader == live.loader).then_some(*ip)
    }
}
