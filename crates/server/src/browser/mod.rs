//! The browser that a thread and its agent share.
//!
//! One browser of the machine serves every thread. It starts when somebody first needs a page
//! and stops after a while without anybody. Tabs are records of this server: they outlive the
//! browser, which opens their pages again when they are needed.
//!
//! `events` follows what happens in the browser, `stream` sends pictures to the clients that
//! watch, `person` does what clients ask, `agent` what the tools of an agent ask. `guard` keeps
//! the pages of agents away from the local network.

mod agent;
mod events;
mod guard;
mod person;
mod scripts;
mod servers;
mod stream;
mod tab;
#[cfg(test)]
mod tests;

pub use agent::{Place, Refusal, Use, Wanted};

use crate::{
    Shared,
    api::{conflict, not_found},
    hub::ClientId,
    util::{first_chars, internal, new_id, now},
};
use rustycrew_browser::{
    Cdp, CdpError, Event, Launch, Page, Running, find, frames,
    launch::{self, SANDBOX_VARIABLE},
};
use rustycrew_proto::{rpc::BrowserOpen, *};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use tab::{Live, Tab};
use tokio::sync::mpsc;

/// More would hide what is open, and each page costs memory.
const MAX_TABS: usize = 12;
/// How often titles are asked for, while a page is looked at or used.
const TITLES: Duration = Duration::from_millis(500);
/// The browser stops this long after the last person or agent used it.
const IDLE: Duration = Duration::from_secs(5 * 60);

/// What the browser refuses with may be in the words of the page.
const MAX_SAID: usize = 500;

pub struct Browser {
    state: Mutex<State>,
    /// Held while the browser starts, stops or opens a page, so that these take turns.
    engine: tokio::sync::Mutex<Option<Running>>,
    hosts: guard::Hosts,
    idle: Duration,
}

#[derive(Default)]
struct State {
    // Ids sort by creation time.
    tabs: BTreeMap<BrowserTabId, Tab>,
    /// The running browser. Pages open only in this one.
    engine: Option<Steering>,
    /// Shared and service workers, by session.
    workers: HashMap<String, guard::Worker>,
    /// Counts the starts, to tell the events of an ended browser from those of the next.
    starts: u64,
    used: Option<Instant>,
}

impl State {
    /// Whether this start of the browser is the one that runs.
    fn runs(&self, number: u64) -> bool {
        let engine = self.engine.as_ref();
        engine.is_some_and(|engine| engine.number == number)
    }

    fn is_idle(&self, after: Duration) -> bool {
        let is_used = self.used.is_some_and(|used| used.elapsed() < after);
        let is_busy = |tab: &Tab| tab.is_watched() || tab.info.agent_acts;
        !is_used && !self.tabs.values().any(is_busy)
    }
}

/// What is needed to open pages in the running browser.
#[derive(Clone)]
struct Steering {
    number: u64,
    cdp: Cdp,
    user_agent: String,
}

impl Default for Browser {
    fn default() -> Self {
        Self::stopping_after(IDLE)
    }
}

impl Browser {
    fn stopping_after(idle: Duration) -> Self {
        Self {
            state: Mutex::default(),
            engine: tokio::sync::Mutex::default(),
            hosts: guard::Hosts::default(),
            idle,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn list(&self) -> Vec<BrowserTab> {
        self.state()
            .tabs
            .values()
            .map(|tab| tab.info.clone())
            .collect()
    }

    /// Changes a tab and tells the clients. `None` when it is closed.
    fn change<T>(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        change: impl FnOnce(&mut Tab) -> T,
    ) -> Option<T> {
        let mut state = self.state();
        let tab = state.tabs.get_mut(id)?;
        let result = change(tab);
        tab.publish(&app.hub);
        Some(result)
    }

    /// What this machine offers.
    pub async fn host(&self, app: &Shared) -> Result<BrowserHost, RpcError> {
        let settings = app.store.settings().await.map_err(internal)?;
        Ok(match find::find(Some(&settings.browser.path)) {
            Ok(found) => BrowserHost {
                name: Some(found.name),
                path: Some(found.path.to_string_lossy().into_owned()),
                problem: None,
            },
            Err(missing) => BrowserHost {
                name: None,
                path: None,
                problem: Some(missing.to_string()),
            },
        })
    }

    /// A new tab. Its page opens when somebody looks at it, or uses it.
    pub async fn open(&self, app: &Shared, call: BrowserOpen) -> Result<BrowserTab, RpcError> {
        let thread = app.store.thread(&call.thread_id).await.map_err(internal)?;
        let thread = thread.ok_or_else(|| not_found("This thread no longer exists."))?;
        let address = match &call.address {
            Some(address) => Some(self.typed(app, address).await?),
            None => None,
        };
        let id = self.add(app, thread.id, None)?;
        if let Some(address) = address {
            self.person_opens(app, &id, &address);
        }
        self.tab(&id)
    }

    fn tab(&self, id: &BrowserTabId) -> Result<BrowserTab, RpcError> {
        let state = self.state();
        let tab = state.tabs.get(id).ok_or_else(tab_not_found)?;
        Ok(tab.info.clone())
    }

    /// Adds an empty tab beside another one, whose look it takes.
    fn add(
        &self,
        app: &Shared,
        thread_id: ThreadId,
        like: Option<&BrowserTabId>,
    ) -> Result<BrowserTabId, RpcError> {
        let mut state = self.state();
        let of_thread = state
            .tabs
            .values()
            .filter(|tab| tab.info.thread_id == thread_id);
        if of_thread.count() >= MAX_TABS {
            return Err(conflict(format!(
                "This thread already has {MAX_TABS} browser tabs. Close one first."
            )));
        }
        let like = like
            .and_then(|id| state.tabs.get(id))
            .map(|tab| tab.info.clone());
        let id = BrowserTabId::new(new_id("tab"));
        let mut tab = Tab::new(id.clone(), thread_id, now());
        if let Some(like) = like {
            tab.info.viewport = like.viewport;
            tab.info.zoom = like.zoom;
            tab.info.dark = like.dark;
        }
        tab.publish(&app.hub);
        state.tabs.insert(id.clone(), tab);
        Ok(id)
    }

    pub fn close(&self, app: &Shared, id: &BrowserTabId) -> Result<(), RpcError> {
        let mut state = self.state();
        let tab = state.tabs.remove(id).ok_or_else(tab_not_found)?;
        end(app, &tab);
        Ok(())
    }

    /// Closes the tabs of a deleted thread.
    pub fn close_for(&self, app: &Shared, thread: &ThreadId) {
        self.state().tabs.retain(|_, tab| {
            let is_other = tab.info.thread_id != *thread;
            if !is_other {
                end(app, tab);
            }
            is_other
        });
    }

    /// The page of a tab, ready to be used. Starts the browser and opens the page when that
    /// is needed.
    async fn page(&self, app: &Shared, id: &BrowserTabId) -> Result<Page, RpcError> {
        if let Some(page) = self.ready_page(id)? {
            return Ok(page);
        }
        let mut engine = self.engine.lock().await;
        // Somebody else may have opened it meanwhile.
        if let Some(page) = self.ready_page(id)? {
            return Ok(page);
        }
        let steering = self.steering(app, &mut engine).await?;
        let page = Page::open(&steering.cdp, &steering.user_agent)
            .await
            .map_err(explain)?;
        let url = {
            let mut state = self.state();
            if !state.runs(steering.number) {
                return Err(explain(CdpError::Closed));
            }
            // A slow start is no time without use.
            state.used = Some(Instant::now());
            let Some(tab) = state.tabs.get_mut(id) else {
                page.close();
                return Err(tab_not_found());
            };
            tab.attach(Live::new(page.clone()));
            tab.publish(&app.hub);
            tab.address().to_owned()
        };
        drop(engine);
        if url.starts_with("http") {
            self.visit(app, id, &page, &url).await?;
        }
        Ok(page)
    }

    fn ready_page(&self, id: &BrowserTabId) -> Result<Option<Page>, RpcError> {
        let mut state = self.state();
        state.used = Some(Instant::now());
        let tab = state.tabs.get_mut(id).ok_or_else(tab_not_found)?;
        Ok(tab.wake())
    }

    /// Opens an address in a page. What goes wrong is written on the tab, for everybody.
    async fn visit(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        page: &Page,
        url: &str,
    ) -> Result<(), RpcError> {
        let answer = page.go(url).await;
        self.change(app, id, |tab| match &answer {
            Ok(Some(error)) => tab.failed(error, url),
            Ok(None) => {}
            // A slow server: the page goes on loading.
            Err(CdpError::Late) => {}
            Err(error) => tab.failed(&error.to_string(), url),
        });
        match answer {
            Err(CdpError::Closed) => Err(explain(CdpError::Closed)),
            _ => Ok(()),
        }
    }

    /// The running browser, started when there is none.
    async fn steering(
        &self,
        app: &Shared,
        engine: &mut Option<Running>,
    ) -> Result<Steering, RpcError> {
        let running = self.state().engine.clone();
        if let Some(steering) = running.filter(|steering| !steering.cdp.is_closed()) {
            return Ok(steering);
        }
        // What is left of one that ended by itself.
        drop(engine.take());
        let settings = app.store.settings().await.map_err(internal)?;
        let found = find::find(Some(&settings.browser.path))
            .map_err(|missing| conflict(missing.to_string()))?;
        let launch = Launch {
            profile: find::profile(&found.path, &app.config.home),
            program: found.path,
            closed_port: app.config.bind.port(),
            sandbox: std::env::var(SANDBOX_VARIABLE).as_deref() != Ok("0"),
        };
        let (running, events) = launch::start(&launch).await.map_err(|error| {
            tracing::warn!("the browser did not start: {error}");
            conflict(format!("{} did not start. {error}", found.name))
        })?;
        tracing::info!(version = running.version, "the browser started");
        let cdp = running.cdp.clone();
        cdp.tell(
            None,
            "Target.setDiscoverTargets",
            json!({ "discover": true }),
        );
        cdp.tell(
            None,
            "Browser.setDownloadBehavior",
            json!({ "behavior": "deny", "eventsEnabled": true }),
        );
        // Every site gets what is granted here. Pages of the internet are not let to the
        // servers of this machine: only those of this machine reach each other.
        cdp.tell(
            None,
            "Browser.grantPermissions",
            json!({ "permissions": ["clipboardSanitizedWrite"] }),
        );
        frames::follow_all(&cdp);
        let steering = {
            let mut state = self.state();
            state.starts += 1;
            let steering = Steering {
                number: state.starts,
                cdp,
                user_agent: running.user_agent.clone(),
            };
            state.engine = Some(steering.clone());
            steering
        };
        *engine = Some(running);
        tokio::spawn(follow(app.clone(), steering.clone(), events));
        Ok(steering)
    }

    /// Ends the browser. Tabs stay, asleep.
    async fn stop(&self, app: &Shared, is_due: impl FnOnce(&State) -> bool) {
        // Nobody opens a page before it is gone, and who asks for one gets the next browser.
        let mut engine = self.engine.lock().await;
        {
            let mut state = self.state();
            if !is_due(&state) {
                return;
            }
            state.engine = None;
            state.workers.clear();
            for tab in state.tabs.values_mut().filter(|tab| tab.live.is_some()) {
                tab.lose(BrowserState::Asleep);
                tab.publish(&app.hub);
            }
        }
        if let Some(running) = engine.take() {
            running.stop().await;
        }
    }

    /// Stops the browser unless somebody began to use it again.
    async fn stop_if_idle(&self, app: &Shared) {
        self.stop(app, |state| {
            let is_idle = state.engine.is_some() && state.is_idle(self.idle);
            if is_idle {
                tracing::info!("nobody uses the browser: it stops");
            }
            is_idle
        })
        .await;
    }

    pub async fn shutdown(&self, app: &Shared) {
        self.stop(app, |_| true).await;
    }

    /// The process of the browser, for tests and for numbers.
    pub async fn process(&self) -> Option<u32> {
        self.engine.lock().await.as_ref()?.id()
    }

    /// The client disconnected.
    pub fn detach_all(&self, client: ClientId) {
        for tab in self.state().tabs.values_mut() {
            tab.unwatch(client);
        }
    }
}

/// Follows a browser until it ends.
async fn follow(app: Shared, steering: Steering, mut events: mpsc::Receiver<Event>) {
    let mut ticked = tokio::time::Instant::now();
    let mut named = Instant::now();
    loop {
        // Counted from the last one: events must not put it off for ever.
        let pace = app.browser.pace();
        tokio::select! {
            event = events.recv() => match event {
                Some(event) => app.browser.on_event(&app, &steering, event),
                None => break,
            },
            () = tokio::time::sleep_until(ticked + pace) => {
                ticked = tokio::time::Instant::now();
                if pace <= TITLES && named.elapsed() >= TITLES {
                    named = Instant::now();
                    tokio::spawn(read_titles(app.clone(), steering.clone()));
                }
                if app.browser.tick(&app) {
                    let app = app.clone();
                    tokio::spawn(async move { app.browser.stop_if_idle(&app).await });
                }
            }
        }
    }
    app.browser.ended(&app, steering.number);
}

/// The browser says nothing when a script gives its page another title.
async fn read_titles(app: Shared, steering: Steering) {
    let cdp = &steering.cdp;
    match cdp.call(None, "Target.getTargets", json!({})).await {
        Ok(targets) => {
            let targets = targets["targetInfos"].as_array();
            for info in targets.into_iter().flatten() {
                app.browser.take_title(&app, info);
            }
        }
        // One title that is too large hides all the others.
        Err(CdpError::TooLarge) => {
            for page in app.browser.pages() {
                let target = json!({ "targetId": page.target });
                match cdp.call(None, "Target.getTargetInfo", target).await {
                    Ok(told) => app.browser.take_title(&app, &told["targetInfo"]),
                    Err(CdpError::TooLarge) => app.browser.stop_page(&app, &page),
                    // It has just gone.
                    Err(_) => {}
                }
            }
        }
        Err(_) => {}
    }
}

impl Browser {
    fn pages(&self) -> Vec<Page> {
        let state = self.state();
        let live = state.tabs.values().filter_map(|tab| tab.live.as_ref());
        live.map(|live| live.page.clone()).collect()
    }

    /// The browser ended without being told to: then no tab would have its page any more.
    fn ended(&self, app: &Shared, number: u64) {
        let mut state = self.state();
        if !state.runs(number) {
            return;
        }
        tracing::warn!("the browser ended by itself");
        state.engine = None;
        state.workers.clear();
        for tab in state.tabs.values_mut().filter(|tab| tab.live.is_some()) {
            tab.lose(BrowserState::Crashed);
            tab.publish(&app.hub);
        }
    }
}

fn end(app: &Shared, tab: &Tab) {
    if let Some(live) = &tab.live {
        live.page.close();
    }
    app.hub.shell(ShellChange::BrowserTabRemoved {
        id: tab.info.id.clone(),
    });
}

fn tab_not_found() -> RpcError {
    not_found("This browser tab is closed.")
}

fn explain(error: CdpError) -> RpcError {
    conflict(match error {
        CdpError::Closed => "The browser stopped. Start it again from its panel.".into(),
        CdpError::Late => "The page does not answer. Reload it.".into(),
        CdpError::TooLarge => "What the page gives is too large.".into(),
        CdpError::Refused(said) => {
            format!("The browser refused: {}", first_chars(&said, MAX_SAID))
        }
    })
}
