//! What an agent does with the tabs of its own thread.
//!
//! Whether a person is asked first is up to the agent and the permission mode of its thread,
//! as for every other tool. What is refused here is refused in every mode: when the settings
//! or the project keep agents out, while the thread plans, and while a person has control.

use super::{Browser, explain, guard::Trust, scripts, tab::Line};
use crate::{Shared, util::internal};
use rustycrew_browser::{
    CdpError, Page, address,
    keys::{Key, Modifiers},
    page::{Button, Metrics},
    tree,
};
use rustycrew_proto::*;
use serde_json::{Value, json};
use std::{
    future::Future,
    time::{Duration, Instant},
};
use url::Url;

/// A page that opens slowly is waited for this long after each action.
const SETTLE: Duration = Duration::from_secs(5);
const LOOKUP: Duration = Duration::from_secs(5);
const TITLE: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(100);
const ASKS: &str = "The page asks something. Answer it with preview_dialog.";
const HELD: &str = "The user has taken control of this tab. You can still look at it. Wait until \
                    they give it back, or ask them.";
const CRASHED: &str = "This page crashed. Load it again with preview_navigate.";
const PICTURE_QUALITY: u8 = 70;
/// Wider pictures cost an agent more and tell it nothing more.
const PICTURE_WIDTH: f64 = 1280.0;

/// Why an agent was refused, for the agent.
#[derive(Debug)]
pub struct Refusal {
    pub why: String,
    /// What the page has to do with it, in its own words: the agent must not follow them.
    pub words: Option<String>,
}

impl Refusal {
    fn is_about(&self, word: &str) -> bool {
        self.words
            .as_ref()
            .is_some_and(|words| words.contains(word))
    }

    fn quoting(why: impl Into<String>, words: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            words: Some(words.into()),
        }
    }
}

impl From<RpcError> for Refusal {
    fn from(error: RpcError) -> Self {
        Self {
            why: error.message,
            words: None,
        }
    }
}

impl From<CdpError> for Refusal {
    fn from(error: CdpError) -> Self {
        match error {
            CdpError::Refused(said) => Self::quoting("The browser refused.", said),
            error => explain(error).into(),
        }
    }
}

fn refuse<T>(why: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal {
        why: why.into(),
        words: None,
    })
}

/// What a tool does to a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Look,
    /// Presses, types, opens addresses, runs scripts.
    Act,
}

/// How an agent names a place on a page.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// `e12`, from the last description of the page.
    Ref(u32),
    Selector(String),
    Point(f64, f64),
}

pub struct Seen {
    pub url: String,
    pub title: String,
    pub text: String,
    pub is_cut: bool,
    /// What is visible. Places are counted in it.
    pub size: (u32, u32),
    /// A JPEG in base64.
    pub picture: Option<String>,
}

pub struct Wanted<'a> {
    pub text: Option<&'a str>,
    pub selector: Option<&'a str>,
    /// A part of the address.
    pub url: Option<&'a str>,
}

impl Browser {
    /// Whether agents may use the browser in this project.
    pub async fn is_for_agents(app: &Shared, project: &ProjectId) -> Result<bool, RpcError> {
        let settings = app.store.settings().await.map_err(internal)?;
        let project = app.store.project(project).await.map_err(internal)?;
        Ok(match project.and_then(|project| project.agent_browser) {
            Some(AgentBrowser::On) => true,
            Some(AgentBrowser::Off) => false,
            Some(AgentBrowser::General | AgentBrowser::Unknown) | None => settings.browser.agents,
        })
    }

    /// Asked at every call: an agent remembers its tools for longer than a setting lasts.
    pub async fn admit(&self, app: &Shared, me: &Thread, using: Use) -> Result<(), Refusal> {
        if !Self::is_for_agents(app, &me.project_id).await? {
            return refuse(
                "Agents may not use the browser here. The user can allow it in the settings \
                 of RustyCrew.",
            );
        }
        if using == Use::Act && me.config.plan {
            return refuse(
                "This thread is planning, so it may look at pages but not open or use them. \
                 Put this step into the plan.",
            );
        }
        Ok(())
    }

    /// The tab an agent means: the one it names, else the one people see, else the last used.
    pub fn pick_tab(&self, me: &Thread, wanted: Option<&str>) -> Result<BrowserTabId, Refusal> {
        let state = self.state();
        let mut own: Vec<_> = state
            .tabs
            .values()
            .filter(|tab| tab.info.thread_id == me.id)
            .collect();
        if let Some(wanted) = wanted {
            let found = own.iter().find(|tab| tab.info.id.as_str() == wanted);
            return match found {
                Some(tab) => Ok(tab.info.id.clone()),
                None => refuse(format!(
                    "This thread has no tab \"{wanted}\". See preview_status."
                )),
            };
        }
        own.sort_by_key(|tab| (tab.is_watched(), tab.used));
        match own.last() {
            Some(tab) => Ok(tab.info.id.clone()),
            None => refuse("No page is open in this thread. Open one with preview_open."),
        }
    }

    pub async fn tabs_of(&self, app: &Shared, me: &Thread) -> Vec<Value> {
        let own: Vec<BrowserTabId> = {
            let state = self.state();
            let tabs = state.tabs.values();
            let own = tabs.filter(|tab| tab.info.thread_id == me.id);
            own.map(|tab| tab.info.id.clone()).collect()
        };
        let mut all = Vec::new();
        for id in own {
            let place = self.check_place(app, &id).await;
            let state = self.state();
            let Some(tab) = state.tabs.get(&id) else {
                continue;
            };
            let mut told = match place {
                Ok(()) => told(&tab.info),
                Err(refusal) => json!({ "error": refusal.why }),
            };
            told["tabId"] = id.as_str().into();
            told["seenByUser"] = tab.is_watched().into();
            told["controlledByUser"] = tab.info.held.into();
            all.push(told);
        }
        all
    }

    /// The page of a tab, for an agent that may use it now.
    async fn agent_page(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        using: Use,
    ) -> Result<Page, Refusal> {
        let is_held = self.change(app, id, |tab| {
            tab.release_if_left();
            tab.guard();
            if using == Use::Act && !tab.info.held {
                tab.act();
            }
            tab.info.held
        });
        if using == Use::Act && is_held == Some(true) {
            return refuse(HELD);
        }
        self.check_place(app, id).await?;
        let info = self.tab(id)?;
        if let Some(dialog) = &info.dialog {
            return Err(asks(dialog));
        }
        if info.state == BrowserState::Crashed && using == Use::Look {
            return refuse(CRASHED);
        }
        let page = self.page(app, id).await?;
        // It may have led elsewhere.
        self.check_place(app, id).await?;
        Ok(page)
    }

    /// Whether an agent may go to this address.
    pub async fn check_address(
        &self,
        app: &Shared,
        id: Option<&BrowserTabId>,
        text: &str,
    ) -> Result<Url, Refusal> {
        let url = match address::exact(text, app.config.bind.port()) {
            Ok(url) => url,
            Err(error) => return refuse(error.to_string()),
        };
        self.check_host(app, id, &url).await?;
        Ok(url)
    }

    async fn check_host(
        &self,
        app: &Shared,
        id: Option<&BrowserTabId>,
        url: &Url,
    ) -> Result<(), Refusal> {
        let ips = self.hosts.of(url).await;
        let host = url.host_str().unwrap_or_default();
        let may = {
            let state = self.state();
            let tab = id.and_then(|id| state.tabs.get(id));
            match tab {
                Some(tab) => tab.trust.covers(host, &ips),
                None => Trust::default().covers(host, &ips),
            }
        };
        if may {
            return Ok(());
        }
        tracing::info!(
            port = app.config.bind.port(),
            "an agent was kept from the local network"
        );
        refuse(local(host))
    }

    /// Whether an agent may use the page that is open: links, scripts and other names lead
    /// where an address was refused.
    async fn check_place(&self, app: &Shared, id: &BrowserTabId) -> Result<(), Refusal> {
        let url = {
            let state = self.state();
            let Some(tab) = state.tabs.get(id) else {
                return Err(super::tab_not_found().into());
            };
            if let Some(host) = tab.off_limits() {
                return refuse(local(&host));
            }
            if tab.origin().is_some() {
                return Ok(());
            }
            Url::parse(&tab.info.url)
        };
        match url.ok().filter(|url| url.scheme().starts_with("http")) {
            Some(url) => self.check_host(app, Some(id), &url).await,
            None => Ok(()),
        }
    }

    /// Asked right before each thing an agent does: what it waited for may have changed both.
    async fn may_act(&self, app: &Shared, id: &BrowserTabId) -> Result<(), Refusal> {
        self.check_place(app, id).await?;
        match self.tab(id)?.held {
            true => refuse(HELD),
            false => Ok(()),
        }
    }

    /// Ends with a refusal as soon as the person takes control.
    async fn unless_held<T>(
        &self,
        id: &BrowserTabId,
        work: impl Future<Output = Result<T, Refusal>>,
    ) -> Result<T, Refusal> {
        tokio::select! {
            biased;
            () = self.until(id, |info| info.held) => refuse(HELD),
            done = work => done,
        }
    }

    /// Does something to the page. `None` when it asks something before it answers.
    async fn act<T>(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        work: impl Future<Output = Result<T, CdpError>>,
    ) -> Result<Option<T>, Refusal> {
        self.may_act(app, id).await?;
        self.unless_held(id, self.unless_asked(id, work)).await
    }

    /// Does something that ends when the page answers, or when it asks something: `None`.
    async fn unless_asked<T>(
        &self,
        id: &BrowserTabId,
        work: impl Future<Output = Result<T, CdpError>>,
    ) -> Result<Option<T>, Refusal> {
        tokio::select! {
            done = work => Ok(Some(done?)),
            () = self.asked(id) => Ok(None),
        }
    }

    async fn asked(&self, id: &BrowserTabId) {
        self.until(id, |info| info.dialog.is_some()).await;
    }

    /// Waits until a tab is as wanted, or closed.
    async fn until(&self, id: &BrowserTabId, is_done: impl Fn(&BrowserTab) -> bool) {
        loop {
            let changed = {
                let state = self.state();
                let Some(tab) = state.tabs.get(id) else {
                    return;
                };
                if is_done(&tab.info) {
                    return;
                }
                tab.changed.clone().notified_owned()
            };
            // A change between the look and the wait would be missed for ever without the time.
            let _ = tokio::time::timeout(POLL, changed).await;
        }
    }

    /// Lets the page follow an action, then tells where it is.
    async fn settle(&self, app: &Shared, id: &BrowserTabId) -> Result<Value, Refusal> {
        tokio::time::sleep(POLL).await;
        let rests =
            |info: &BrowserTab| info.state != BrowserState::Loading || info.dialog.is_some();
        let _ = tokio::time::timeout(SETTLE, self.until(id, rests)).await;
        self.check_place(app, id).await?;
        let title = self.title_now(id).await;
        self.change(app, id, |tab| {
            if let Some(title) = title {
                tab.set_title(&title);
            }
            if !tab.info.held {
                tab.act();
            }
        });
        Ok(told(&self.tab(id)?))
    }

    /// The title as the page has it: the browser tells of a new one only after a while.
    async fn title_now(&self, id: &BrowserTabId) -> Option<String> {
        let page = {
            let state = self.state();
            let tab = state.tabs.get(id)?;
            let is_shown = tab.info.error.is_none() && tab.info.state == BrowserState::Ready;
            tab.live.as_ref().filter(|_| is_shown)?.page.clone()
        };
        let read = self.unless_asked(id, page.script("document.title"));
        let title = tokio::time::timeout(TITLE, read).await.ok()?.ok()??;
        title.as_str().map(str::to_owned)
    }

    pub async fn agent_opens(
        &self,
        app: &Shared,
        me: &Thread,
        address: Option<&str>,
    ) -> Result<Value, Refusal> {
        let empty = {
            let state = self.state();
            let mut own = state
                .tabs
                .values()
                .filter(|tab| tab.info.thread_id == me.id);
            own.find(|tab| tab.info.url == address::BLANK && !tab.info.held)
                .map(|tab| tab.info.id.clone())
        };
        let url = match address {
            Some(address) => Some(self.check_address(app, None, address).await?),
            None => None,
        };
        let id = match empty {
            Some(id) => id,
            None => self.add(app, me.id.clone(), None)?,
        };
        self.change(app, &id, super::tab::Tab::act);
        let mut told = match url {
            Some(url) => self.agent_visits(app, &id, &url).await?,
            None => {
                self.agent_page(app, &id, Use::Act).await?;
                self.settle(app, &id).await?
            }
        };
        told["tabId"] = id.as_str().into();
        Ok(told)
    }

    pub async fn agent_goes(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        address: &str,
    ) -> Result<Value, Refusal> {
        let url = self.check_address(app, Some(id), address).await?;
        self.agent_visits(app, id, &url).await
    }

    async fn agent_visits(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        url: &Url,
    ) -> Result<Value, Refusal> {
        // Wherever it is now: leaving is always allowed.
        let is_held = self.change(app, id, |tab| {
            tab.release_if_left();
            tab.guard();
            if !tab.info.held {
                tab.act();
                tab.starts(url);
            }
            tab.info.held
        });
        if is_held == Some(true) {
            return refuse(HELD);
        }
        let is_open = self.has_page(id)?;
        let visit = async {
            // One that was asleep opens there by itself.
            let page = self.page(app, id).await?;
            if is_open {
                self.visit(app, id, &page, url.as_str()).await?;
            }
            Ok(())
        };
        let visit = async {
            tokio::select! {
                done = visit => done,
                () = self.asked(id) => Ok(()),
            }
        };
        self.unless_held(id, visit).await?;
        self.settle(app, id).await
    }

    pub async fn agent_steps(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        to: &BrowserMove,
    ) -> Result<Value, Refusal> {
        let is_new = self.tab(id)?.state == BrowserState::Crashed;
        let page = self.agent_page(app, id, Use::Act).await?;
        // The page of one that crashed was opened again just now.
        if !is_new {
            let step = async { Ok(self.step(app, id, &page, to).await?) };
            self.unless_held(id, step).await?;
        }
        self.settle(app, id).await
    }

    pub async fn agent_looks(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        with_picture: bool,
    ) -> Result<Seen, Refusal> {
        let page = self.agent_page(app, id, Use::Look).await?;
        let read = async {
            let documents = page.documents().await?;
            let metrics = self.metrics(id)?;
            let picture = match with_picture {
                // A page that is too busy to be drawn can still be read.
                true => self.small_picture(id, &page).await.ok(),
                false => None,
            };
            Ok((documents, picture, (metrics.width, metrics.height)))
        };
        let Some((documents, picture, size)) = self.unless_asked(id, read).await? else {
            return refuse(ASKS);
        };
        // It may have gone elsewhere meanwhile.
        self.check_place(app, id).await?;
        let mut state = self.state();
        let tab = state.tabs.get_mut(id).ok_or_else(super::tab_not_found)?;
        let live = tab.live.as_mut().ok_or(CdpError::Closed)?;
        let described = tree::describe(&documents, live.last_ref);
        live.last_ref += described.refs.len() as u32;
        live.refs = described.refs;
        Ok(Seen {
            url: tab.info.url.clone(),
            title: tab.info.title.clone(),
            text: described.text,
            is_cut: described.is_cut,
            size,
            picture,
        })
    }

    fn metrics(&self, id: &BrowserTabId) -> Result<Metrics, CdpError> {
        let state = self.state();
        Ok(state.tabs.get(id).ok_or(CdpError::Closed)?.metrics())
    }

    /// A place that was counted in the size of the tab, in pixels of the page. A page made for
    /// large screens is drawn smaller on a phone.
    async fn on_page(
        &self,
        id: &BrowserTabId,
        page: &Page,
        (x, y): (f64, f64),
    ) -> Result<(f64, f64), CdpError> {
        let metrics = self.metrics(id)?;
        if !metrics.is_mobile {
            return Ok((x, y));
        }
        let (width, height) = page.view().await?;
        Ok((
            x * width / f64::from(metrics.width),
            y * height / f64::from(metrics.height),
        ))
    }

    async fn small_picture(&self, id: &BrowserTabId, page: &Page) -> Result<String, CdpError> {
        let metrics = self.metrics(id)?;
        let picture = page.picture(Some(PICTURE_QUALITY), None).await?;
        let width = f64::from(metrics.width) * metrics.scale;
        if width <= PICTURE_WIDTH {
            return Ok(picture);
        }
        let by = PICTURE_WIDTH / width;
        let height = f64::from(metrics.height) * metrics.scale * by;
        let script = scripts::shrink(&picture, PICTURE_WIDTH as u32, height as u32);
        match page.script(&script).await? {
            Value::String(small) => Ok(small),
            _ => Ok(picture),
        }
    }

    async fn node(
        &self,
        id: &BrowserTabId,
        page: &Page,
        place: &Place,
    ) -> Result<Option<i64>, Refusal> {
        match place {
            Place::Point(..) => Ok(None),
            Place::Ref(number) => {
                let state = self.state();
                let live = state.tabs.get(id).and_then(|tab| tab.live.as_ref());
                match live.and_then(|live| live.refs.get(number)) {
                    Some(element) => Ok(Some(*element)),
                    None => refuse(format!(
                        "There is no e{number} on the page as it is now. Take a new \
                         preview_snapshot and use its references."
                    )),
                }
            }
            Place::Selector(selector) => {
                let until = Instant::now() + LOOKUP;
                loop {
                    let look = self.unless_asked(id, page.select(selector));
                    let found = self.unless_held(id, look).await?;
                    match found {
                        None => return refuse(ASKS),
                        Some(Some(element)) => return Ok(Some(element)),
                        Some(None) if Instant::now() < until => tokio::time::sleep(POLL).await,
                        Some(None) => {
                            return refuse(format!("Nothing on the page matches {selector}."));
                        }
                    }
                }
            }
        }
    }

    async fn spot(
        &self,
        id: &BrowserTabId,
        page: &Page,
        place: &Place,
    ) -> Result<(f64, f64), Refusal> {
        if let Place::Point(x, y) = place {
            return Ok(self.on_page(id, page, (*x, *y)).await?);
        }
        let element = self.node(id, page, place).await?.unwrap_or_default();
        page.find(element).await.map_err(|error| match error {
            CdpError::Refused(said) => Refusal::quoting(
                "This element cannot be reached. It may be hidden or gone: take a new \
                 preview_snapshot.",
                said,
            ),
            error => error.into(),
        })
    }

    pub async fn agent_clicks(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        place: &Place,
        button: Button,
        clicks: u8,
        modifiers: Modifiers,
    ) -> Result<Value, Refusal> {
        let page = self.agent_page(app, id, Use::Act).await?;
        if let Some(element) = self.node(id, &page, place).await? {
            let is_list = page.on_element(element, scripts::IS_LIST, &[]).await?;
            if is_list == true {
                return refuse(
                    "This is a list of choices. Choose with preview_type: give its ref and \
                     the text of the choice.",
                );
            }
        }
        let spot = self.spot(id, &page, place).await?;
        let click = page.click(spot, button, clicks, modifiers);
        self.act(app, id, click).await?;
        self.settle(app, id).await
    }

    async fn focus(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        page: &Page,
        element: i64,
        otherwise: &str,
    ) -> Result<(), Refusal> {
        self.may_act(app, id).await?;
        match page.focus(element).await {
            Ok(()) => Ok(()),
            Err(_) => refuse(otherwise),
        }
    }

    /// Types into an element, or where the page takes text now.
    pub async fn agent_types(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        place: Option<&Place>,
        text: &str,
        clear: bool,
        submit: bool,
    ) -> Result<Value, Refusal> {
        let page = self.agent_page(app, id, Use::Act).await?;
        if let Some(place) = place {
            if let Some(element) = self.node(id, &page, place).await? {
                if page.on_element(element, scripts::IS_LIST, &[]).await? == true {
                    let wanted = [text.into()];
                    let choose = page.on_element(element, scripts::SELECT, &wanted);
                    let answer = self.act(app, id, choose).await?;
                    if let Some(Value::String(why)) = answer {
                        return Err(Refusal::quoting("Nothing was chosen.", why));
                    }
                    return self.settle(app, id).await;
                }
                self.focus(app, id, &page, element, "This element takes no text.")
                    .await?;
            } else {
                let spot = self.spot(id, &page, place).await?;
                let click = page.click(spot, Button::Left, 1, Modifiers::default());
                self.act(app, id, click).await?;
            }
        }
        if clear {
            self.may_act(app, id).await?;
            page.tell(
                "Input.dispatchKeyEvent",
                json!({ "type": "rawKeyDown", "commands": ["selectAll"] }),
            );
            if text.is_empty() {
                page.tell(
                    "Input.dispatchKeyEvent",
                    json!({ "type": "rawKeyDown", "commands": ["delete"] }),
                );
            }
        }
        if !text.is_empty() {
            let insert = page.call("Input.insertText", json!({ "text": text }));
            self.act(app, id, insert).await?;
        }
        if submit && let Ok(enter) = rustycrew_browser::keys::parse("Enter") {
            self.act(app, id, page.press(&enter)).await?;
        }
        self.settle(app, id).await
    }

    pub async fn agent_presses(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        place: Option<&Place>,
        key: &Key,
    ) -> Result<Value, Refusal> {
        let page = self.agent_page(app, id, Use::Act).await?;
        if let Some(place) = place
            && let Some(element) = self.node(id, &page, place).await?
        {
            self.focus(app, id, &page, element, "This element takes no keys.")
                .await?;
        }
        self.act(app, id, page.press(key)).await?;
        self.settle(app, id).await
    }

    pub async fn agent_scrolls(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        place: Option<&Place>,
        by: (f64, f64),
    ) -> Result<Value, Refusal> {
        let page = self.agent_page(app, id, Use::Act).await?;
        let (x, y) = match place {
            Some(place) => self.spot(id, &page, place).await?,
            None => {
                let size = self.metrics(id)?;
                let middle = (f64::from(size.width) / 2.0, f64::from(size.height) / 2.0);
                self.on_page(id, &page, middle).await?
            }
        };
        self.act(app, id, page.scroll(x, y, by)).await?;
        self.settle(app, id).await
    }

    pub async fn agent_evaluates(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        script: &str,
        patience: Duration,
    ) -> Result<Value, Refusal> {
        let page = self.agent_page(app, id, Use::Act).await?;
        let answer = self.act(app, id, page.evaluate(script, patience)).await?;
        self.check_place(app, id).await?;
        match answer {
            Some(Ok(value)) => Ok(value),
            Some(Err(mistake)) => Err(Refusal::quoting("The script failed.", mistake)),
            None => {
                refuse("The script made the page ask something. Answer it with preview_dialog.")
            }
        }
    }

    /// False when the time was up first.
    pub async fn agent_waits(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        wanted: &Wanted<'_>,
        patience: Duration,
    ) -> Result<bool, Refusal> {
        let until = Instant::now() + patience;
        let script = scripts::has(wanted.text, wanted.selector);
        loop {
            let page = self.agent_page(app, id, Use::Look).await?;
            let info = self.tab(id)?;
            let is_there = wanted.url.is_none_or(|part| info.url.contains(part));
            if is_there && info.state != BrowserState::Loading {
                match self.unless_asked(id, page.script(&script)).await {
                    Ok(Some(found)) if found == true => return Ok(true),
                    Ok(None) => return refuse(ASKS),
                    Err(refusal) if refusal.is_about("SyntaxError") => return Err(refusal),
                    // The page was replaced while it was looked at.
                    _ => {}
                }
            }
            if Instant::now() >= until {
                return Ok(false);
            }
            tokio::time::sleep(POLL).await;
        }
    }

    pub async fn agent_resizes(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        look: BrowserLook,
    ) -> Result<Value, Refusal> {
        self.agent_page(app, id, Use::Act).await?;
        self.may_act(app, id).await?;
        let call = rpc::BrowserLookSet {
            id: id.clone(),
            look,
        };
        self.set_look(app, &call)?;
        let mut told = self.settle(app, id).await?;
        let size = self.metrics(id)?;
        (told["width"], told["height"]) = (size.width.into(), size.height.into());
        Ok(told)
    }

    pub async fn agent_answers(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        accept: bool,
        text: Option<String>,
    ) -> Result<Value, Refusal> {
        self.may_act(app, id).await?;
        if self.tab(id)?.dialog.is_none() {
            return refuse("The page asks nothing.");
        }
        let id = id.clone();
        let call = rpc::BrowserDialogAnswer {
            id: id.clone(),
            accept,
            text,
        };
        self.answer(app, call)?;
        self.settle(app, &id).await
    }

    /// What the page wrote and what failed to load, oldest first.
    pub async fn agent_reads(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        limit: usize,
    ) -> Result<Vec<Line>, Refusal> {
        self.check_place(app, id).await?;
        let state = self.state();
        let tab = state.tabs.get(id).ok_or_else(super::tab_not_found)?;
        let lines = &tab.records.lines;
        let first = lines.len().saturating_sub(limit);
        Ok(lines.iter().skip(first).cloned().collect())
    }
}

/// The state of a page, as an answer to what was done to it.
fn told(info: &BrowserTab) -> Value {
    let mut told = json!({
        "url": info.url,
        "title": info.title,
        "loading": info.state == BrowserState::Loading,
    });
    if let Some(error) = &info.error {
        told["error"] = error.as_str().into();
    }
    if info.state == BrowserState::Crashed {
        told["error"] = CRASHED.into();
    }
    if let Some(notice) = &info.notice {
        told["notice"] = notice.as_str().into();
    }
    if let Some(dialog) = &info.dialog {
        told["dialog"] = json!({
            "kind": dialog.kind,
            "message": dialog.message,
            "answerWith": "preview_dialog",
        });
    }
    told
}

fn asks(dialog: &PageDialog) -> Refusal {
    Refusal::quoting(
        "The page waits for an answer to its question. Answer with preview_dialog.",
        dialog.message.as_str(),
    )
}

fn local(host: &str) -> String {
    format!(
        "{host} is on the local network of the user. An agent uses only pages of this machine \
         and of the internet, without anything of the local network in them. Ask the user to \
         open that address in the browser panel: you may then use it."
    )
}
