//! Keeps agents away from the local network, also inside of a page.
//!
//! An agent is refused an address there, but a page of this machine or of the internet can
//! still ask for one: with a frame, a script or a redirect. So from the moment an agent uses a
//! tab, each request of its page waits for a word of this server. What the browser lets nobody
//! stop, such as a WebSocket, and what was there before is remembered as a stray: while there
//! is one, agents are refused the page.
//!
//! Exempt are the machines that the person opened in the tab, by the address that they had
//! then: a name can lead elsewhere a moment later.

use super::{
    Browser, Steering,
    tab::{Live, Tab},
};
use crate::Shared;
use rustycrew_browser::{
    Cdp,
    address::{self, Reach},
    frames,
};
use rustycrew_proto::*;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::sync::OnceCell;
use url::Url;

const LOOKUP: Duration = Duration::from_secs(5);
/// One page asks for the same few hosts again and again.
const REMEMBERED: Duration = Duration::from_secs(5);
const MAX_HOSTS: usize = 500;
/// One is enough to refuse a page.
const MAX_STRAYS: usize = 200;

pub(super) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

pub(super) fn is_local(ip: IpAddr) -> bool {
    address::reach(ip) == Reach::Local
}

/// The machines of the local network that the person opened in a tab.
#[derive(Clone, Debug, Default)]
pub struct Trust(HashMap<String, HashSet<IpAddr>>);

impl Trust {
    pub fn add(&mut self, url: &Url, ips: &[IpAddr]) {
        let local: Vec<IpAddr> = ips.iter().copied().filter(|ip| is_local(*ip)).collect();
        if let (Some(host), false) = (url.host_str(), local.is_empty()) {
            self.0.entry(host.to_owned()).or_default().extend(local);
        }
    }

    /// Whether agents may use what comes from these addresses. One in the local network is
    /// enough to refuse it: the browser may take that one.
    pub fn covers(&self, host: &str, ips: &[IpAddr]) -> bool {
        let known = self.0.get(host);
        let is_known = |ip: &IpAddr| known.is_some_and(|known| known.contains(ip));
        ips.iter().all(|ip| !is_local(*ip) || is_known(ip))
    }
}

/// Since when it is known where a host leads. The first who asks looks, the others wait.
type Known = (Instant, Arc<OnceCell<Vec<IpAddr>>>);

/// Where hosts lead, for a short time.
#[derive(Default)]
pub struct Hosts(Mutex<HashMap<String, Known>>);

impl Hosts {
    /// Empty when nobody knows: the browser will say so.
    pub async fn of(&self, url: &Url) -> Vec<IpAddr> {
        if let Some(ip) = address::known(url) {
            return vec![ip];
        }
        let Some((host, port)) = address::host_to_resolve(url) else {
            return Vec::new();
        };
        let cell = {
            let mut hosts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if hosts.len() >= MAX_HOSTS {
                hosts.clear();
            }
            let now = Instant::now();
            let new = || (now, Arc::default());
            let entry = hosts.entry(host.clone()).or_insert_with(new);
            if entry.0.elapsed() > REMEMBERED {
                *entry = new();
            }
            entry.1.clone()
        };
        let ask = async {
            let found = tokio::net::lookup_host((host, port));
            let found = tokio::time::timeout(LOOKUP, found).await;
            let found = found.ok().and_then(Result::ok);
            found.into_iter().flatten().map(|one| one.ip()).collect()
        };
        cell.get_or_init(async || ask.await).await.clone()
    }
}

/// Something of the local network inside of a page.
struct Stray {
    host: String,
    ip: IpAddr,
}

/// What belongs to a page beside its own document.
#[derive(Default)]
pub struct Inside {
    /// The sessions of its frames of other sites, its workers and worklets.
    frames: HashSet<String>,
    strays: HashMap<String, Stray>,
}

impl Inside {
    pub fn has(&self, session: &str) -> bool {
        self.frames.contains(session)
    }

    /// The page shows another document: its frames are gone.
    pub fn forget(&mut self) {
        self.strays.clear();
    }

    /// `key` is the frame that shows it, or the host for what no frame shows.
    fn note(&mut self, key: &str, host: &str, ip: IpAddr) {
        if !is_local(ip) {
            self.strays.remove(key);
        } else if self.strays.len() < MAX_STRAYS {
            let host = host.to_owned();
            self.strays.insert(key.to_owned(), Stray { host, ip });
        }
    }

    /// A host of the local network that is in the page without the word of the person.
    fn stray(&self, trust: &Trust) -> Option<&str> {
        let mut strays = self.strays.values();
        let stray = strays.find(|stray| !trust.covers(&stray.host, &[stray.ip]));
        stray.map(|stray| stray.host.as_str())
    }
}

/// A worker that serves all the pages of its site.
pub struct Worker {
    origin: String,
}

/// Whether a worker may ask for something: `pages` are the open pages of its site, each with
/// whether an agent uses it, and whether the person opened that machine there.
fn worker_may(is_guarded_anywhere: bool, pages: &[(bool, bool)]) -> bool {
    let is_kept_out = pages
        .iter()
        .any(|(is_guarded, trusts)| *is_guarded && !trusts);
    // One without a page belongs to a frame, of whichever page.
    !is_kept_out && !(pages.is_empty() && is_guarded_anywhere)
}

fn origin_of(url: &str) -> String {
    Url::parse(url).map_or_else(|_| String::new(), |url| url.origin().ascii_serialization())
}

fn local(host: &str) -> String {
    format!(
        "{host} is on the local network. This tab is used by an agent, so pages cannot lead \
         there. Type the address yourself to open it, and let the agent use it."
    )
}

impl Tab {
    /// An agent uses this tab from now on.
    pub fn guard(&mut self) {
        if std::mem::replace(&mut self.is_guarded, true) {
            return;
        }
        if let Some(live) = &self.live {
            live.page.guard();
            for frame in &live.inside.frames {
                frames::guard(&live.page.cdp, frame);
            }
        }
    }

    fn has_session(&self, session: &str) -> bool {
        let live = self.live.as_ref();
        live.is_some_and(|live| live.page.session == session || live.inside.has(session))
    }

    /// The host of the local network that keeps agents from this page, as far as the browser
    /// told where things came from.
    pub fn off_limits(&self) -> Option<String> {
        let live = self.live.as_ref()?;
        let main = self.origin().map(|ip| (self.host(), ip));
        let main = main.filter(|(host, ip)| !self.trust.covers(host, &[*ip]));
        let stray = || live.inside.stray(&self.trust).map(str::to_owned);
        main.map(|(host, _)| host).or_else(stray)
    }

    fn host(&self) -> String {
        let url = Url::parse(&self.info.url).ok();
        let host = url.as_ref().and_then(Url::host_str);
        host.unwrap_or_default().to_owned()
    }

    /// Notes where an answer came from. Frames count always, the rest from the moment an agent
    /// uses the page: until then it was refused nothing.
    pub(super) fn answered(&mut self, params: &Value) {
        let Some(live) = &mut self.live else {
            return;
        };
        let response = &params["response"];
        let frame = text(params, "frameId");
        let is_document = params["type"] == "Document";
        if is_document && frame == live.page.target {
            return;
        }
        let ip = text(response, "remoteIPAddress").trim_matches(['[', ']']);
        let url = Url::parse(text(response, "url")).ok();
        let host = url.as_ref().and_then(Url::host_str).unwrap_or_default();
        match ip.parse::<IpAddr>() {
            Ok(ip) if is_document => live.inside.note(frame, host, ip),
            Ok(ip) if self.is_guarded && is_local(ip) => live.inside.note(host, host, ip),
            Ok(_) => {}
            // Written into the page, or empty.
            Err(_) if is_document => {
                live.inside.strays.remove(frame);
            }
            Err(_) => {}
        }
    }
}

impl Browser {
    /// Follows what is inside of pages. True when there is nothing more to do for the event.
    pub(super) fn on_inside(
        &self,
        app: &Shared,
        cdp: &Cdp,
        session: &str,
        method: &str,
        params: &Value,
    ) -> bool {
        match method {
            "Fetch.requestPaused" => self.on_request(app, cdp, session, params),
            "Network.webSocketCreated" => self.on_socket(app, session, text(params, "url")),
            "Target.attachedToTarget" => {
                let child = text(params, "sessionId");
                self.of_session(session, |tab| {
                    if tab.is_guarded {
                        frames::guard(cdp, child);
                    }
                    if let Some(live) = &mut tab.live {
                        live.inside.frames.insert(child.to_owned());
                    }
                });
                frames::follow(cdp, child);
                frames::resume(cdp, child);
            }
            "Target.detachedFromTarget" => {
                self.of_session(session, |tab| {
                    if let Some(live) = &mut tab.live {
                        live.inside.frames.remove(text(params, "sessionId"));
                    }
                });
            }
            "Page.frameDetached" => {
                if params["reason"] == "remove" {
                    self.of_session(session, |tab| {
                        if let Some(live) = &mut tab.live {
                            live.inside.strays.remove(text(params, "frameId"));
                        }
                    });
                }
            }
            _ => return false,
        }
        true
    }

    fn of_session<T>(&self, session: &str, change: impl FnOnce(&mut Tab) -> T) -> Option<T> {
        let mut state = self.state();
        let tab = state.tabs.values_mut().find(|tab| tab.has_session(session));
        tab.map(change)
    }

    pub(super) fn on_worker(&self, cdp: &Cdp, session: &str, info: &Value) {
        let worker = Worker {
            origin: origin_of(text(info, "url")),
        };
        self.state().workers.insert(session.to_owned(), worker);
        frames::guard(cdp, session);
        frames::resume(cdp, session);
    }

    /// A request waits. It gets an answer in every case, or it would wait for ever.
    fn on_request(&self, app: &Shared, cdp: &Cdp, session: &str, params: &Value) {
        let request = text(params, "requestId").to_owned();
        let url = Url::parse(text(&params["request"], "url")).ok();
        let url = url.filter(|url| url.scheme().starts_with("http"));
        let Some(url) = url else {
            return frames::allow(cdp, session, &request);
        };
        let is_document = params["resourceType"] == "Document";
        let frame = is_document.then(|| text(params, "frameId").to_owned());
        let paused = Paused {
            session: session.to_owned(),
            request,
            url,
            frame,
        };
        if let Some(ip) = address::known(&paused.url) {
            return self.decide(app, cdp, &paused, &[ip]);
        }
        let (app, cdp) = (app.clone(), cdp.clone());
        tokio::spawn(async move {
            let ips = app.browser.hosts.of(&paused.url).await;
            app.browser.decide(&app, &cdp, &paused, &ips);
        });
    }

    fn decide(&self, app: &Shared, cdp: &Cdp, paused: &Paused, ips: &[IpAddr]) {
        let host = paused.url.host_str().unwrap_or_default();
        let may = !ips.iter().any(|ip| is_local(*ip))
            || self
                .of_session(&paused.session, |tab| {
                    let may = tab.trust.covers(host, ips);
                    let live = tab.live.as_ref();
                    let is_main = live.is_some_and(|live| {
                        paused.frame.as_deref() == Some(live.page.target.as_str())
                    });
                    if !may && is_main {
                        tab.info.notice = Some(local(host));
                        tab.publish(&app.hub);
                    }
                    may
                })
                .unwrap_or_else(|| self.lets_worker(&paused.session, host, ips));
        match may {
            true => frames::allow(cdp, &paused.session, &paused.request),
            false => {
                tracing::info!("a page was kept from the local network");
                frames::refuse(cdp, &paused.session, &paused.request, "BlockedByClient");
            }
        }
    }

    fn lets_worker(&self, session: &str, host: &str, ips: &[IpAddr]) -> bool {
        let state = self.state();
        let Some(worker) = state.workers.get(session) else {
            return false;
        };
        let pages: Vec<(bool, bool)> = state
            .tabs
            .values()
            .filter(|tab| origin_of(&tab.info.url) == worker.origin)
            .map(|tab| (tab.is_guarded, tab.trust.covers(host, ips)))
            .collect();
        worker_may(state.tabs.values().any(|tab| tab.is_guarded), &pages)
    }

    /// Nothing can stop a WebSocket: it is only known.
    fn on_socket(&self, app: &Shared, session: &str, url: &str) {
        let Ok(url) = Url::parse(url) else {
            return;
        };
        let (app, session) = (app.clone(), session.to_owned());
        let note = move |browser: &Browser, url: &Url, ips: &[IpAddr]| {
            let host = url.host_str().unwrap_or_default();
            browser.of_session(&session, |tab| {
                let live = tab.live.as_mut().filter(|_| tab.is_guarded);
                if let (Some(live), Some(ip)) = (live, ips.iter().find(|ip| is_local(**ip))) {
                    live.inside.note(host, host, *ip);
                }
            });
        };
        if let Some(ip) = address::known(&url) {
            note(self, &url, &[ip]);
            return;
        }
        tokio::spawn(async move {
            let ips = app.browser.hosts.of(&url).await;
            note(&app.browser, &url, &ips);
        });
    }

    /// The person asked for this address: the agent may follow, also on the local network.
    pub(super) fn person_opens(&self, app: &Shared, id: &BrowserTabId, url: &Url) -> bool {
        let known = address::known(url);
        let is_open = self.change(app, id, |tab| {
            tab.trust.add(url, known.as_slice());
            tab.starts(url);
        });
        if known.is_none() {
            let (app, id, url) = (app.clone(), id.clone(), url.clone());
            tokio::spawn(async move {
                let ips = app.browser.hosts.of(&url).await;
                if let Some(tab) = app.browser.state().tabs.get_mut(&id) {
                    tab.trust.add(&url, &ips);
                }
            });
        }
        is_open.is_some()
    }

    /// A page opened another one, which waits to begin: it becomes a tab of the same thread.
    pub(super) fn on_popup(&self, app: &Shared, steering: &Steering, session: &str, info: &Value) {
        let cdp = &steering.cdp;
        let target = text(info, "targetId").to_owned();
        let close = |target: &str| {
            let target = serde_json::json!({ "targetId": target });
            cdp.tell(None, "Target.closeTarget", target);
        };
        let of_opener = self.of_target(app, text(info, "openerId"), |tab| {
            let thread = tab.info.thread_id.clone();
            let trust = tab.trust.clone();
            (tab.info.id.clone(), thread, trust, tab.is_guarded)
        });
        let Some((beside, thread, trust, is_guarded)) = of_opener else {
            return close(&target);
        };
        let id = match self.add(app, thread, Some(&beside)) {
            Ok(id) => id,
            Err(error) => {
                close(&target);
                self.change(app, &beside, |tab| tab.info.notice = Some(error.message));
                return;
            }
        };
        let (app, steering, session) = (app.clone(), steering.clone(), session.to_owned());
        tokio::spawn(async move {
            let Steering {
                number,
                cdp,
                user_agent,
            } = &steering;
            let page = rustycrew_browser::Page::take(cdp, &target, &session, user_agent).await;
            let is_open = page.as_ref().is_ok_and(|page| {
                let mut state = app.browser.state();
                let tab = match state.runs(*number) {
                    true => state.tabs.get_mut(&id),
                    false => None,
                };
                tab.map(|tab| {
                    tab.trust = trust;
                    tab.is_guarded = is_guarded;
                    tab.attach(Live::new(page.clone()));
                    tab.publish(&app.hub);
                })
                .is_some()
            });
            let Some(page) = page.ok().filter(|_| is_open) else {
                // It was closed again at once.
                let _ = app.browser.close(&app, &id);
                return;
            };
            page.resume();
            super::events::look_up(app, id, page).await;
        });
    }
}

/// A request that waits for a word.
struct Paused {
    session: String,
    request: String,
    url: Url,
    /// The frame that will show the answer.
    frame: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ips(texts: &[&str]) -> Vec<IpAddr> {
        texts.iter().map(|text| text.parse().unwrap()).collect()
    }

    #[test]
    fn a_name_is_trusted_only_where_it_led_when_it_was_opened() {
        let mut trust = Trust::default();
        let url = |text: &str| Url::parse(text).unwrap();
        trust.add(&url("http://nas.example/"), &ips(&["192.168.1.7"]));
        assert!(trust.covers("nas.example", &ips(&["192.168.1.7"])));
        assert!(!trust.covers("nas.example", &ips(&["192.168.1.1"])));
        assert!(!trust.covers("nas.example", &ips(&["192.168.1.7", "10.0.0.1"])));
        assert!(!trust.covers("other.example", &ips(&["192.168.1.7"])));

        trust.add(&url("http://site.example/"), &ips(&["93.184.216.34"]));
        assert!(trust.covers("site.example", &ips(&["93.184.216.34", "127.0.0.1"])));
        assert!(!trust.covers("site.example", &ips(&["169.254.169.254"])));
        assert!(trust.covers("site.example", &[]), "nobody knows it");
    }

    #[test]
    fn a_frame_of_the_local_network_is_a_stray_until_it_shows_something_else() {
        let mut inside = Inside::default();
        let [router, site] = ips(&["192.168.1.1", "93.184.216.34"])[..] else {
            unreachable!()
        };
        let mut trust = Trust::default();
        inside.note("frame", "192.168.1.1", router);
        assert_eq!(inside.stray(&trust), Some("192.168.1.1"));
        trust.add(&Url::parse("http://192.168.1.1/").unwrap(), &[router]);
        assert_eq!(inside.stray(&trust), None);
        inside.note("frame", "evil.example", router);
        assert_eq!(inside.stray(&trust), Some("evil.example"));
        inside.note("frame", "evil.example", site);
        assert_eq!(inside.stray(&trust), None);
    }

    #[test]
    fn a_worker_follows_the_strictest_page_of_its_site() {
        let (agent, person) = ((true, false), (false, false));
        assert!(worker_may(false, &[]));
        assert!(worker_may(true, &[person]), "an agent works elsewhere");
        assert!(worker_may(true, &[(true, true)]));
        assert!(!worker_may(true, &[agent]));
        assert!(!worker_may(true, &[person, agent]));
        assert!(!worker_may(true, &[]), "it may be of a frame");
    }

    #[tokio::test]
    async fn hosts_lead_where_they_say() {
        let hosts = Hosts::default();
        for (url, expected) in [
            ("http://10.1:80/", ips(&["10.0.0.1"])),
            ("http://a.localhost/", ips(&["127.0.0.1"])),
            ("http://no-such-host.invalid/", vec![]),
            ("about:blank", vec![]),
        ] {
            assert_eq!(hosts.of(&Url::parse(url).unwrap()).await, expected, "{url}");
        }
    }
}
