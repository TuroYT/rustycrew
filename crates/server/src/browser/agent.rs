//! What an agent does with the tabs of its own thread.
//!
//! Whether a person is asked first is up to the agent and the permission mode of its thread,
//! as for every other tool. What is refused here is refused in every mode: when the settings
//! or the project keep agents out, while the thread plans, and while a person has control.

use super::{Browser, explain, scripts, tab::Line};
use crate::{Shared, util::internal};
use rustycrew_browser::{
    CdpError, Page,
    address::{self, Reach},
    keys::{Key, Modifiers},
    page::Button,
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
const CRASHED: &str = "This page crashed. Load it again with preview_navigate.";
const PICTURE_QUALITY: u8 = 70;
/// Wider pictures cost an agent more and tell it nothing more.
const PICTURE_WIDTH: f64 = 1280.0;

/// Why an agent was refused, for the agent.
#[derive(Debug)]
pub struct Refusal(pub String);

impl From<RpcError> for Refusal {
    fn from(error: RpcError) -> Self {
        Self(error.message)
    }
}

impl From<CdpError> for Refusal {
    fn from(error: CdpError) -> Self {
        explain(error).into()
    }
}

fn refuse<T>(why: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal(why.into()))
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
        let own = project.and_then(|project| project.agent_browser);
        Ok(own.unwrap_or(settings.browser.agents))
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
            return found.map(|tab| tab.info.id.clone()).ok_or_else(|| {
                Refusal(format!(
                    "This thread has no tab \"{wanted}\". See preview_status."
                ))
            });
        }
        own.sort_by_key(|tab| (tab.is_watched(), tab.used));
        own.last().map(|tab| tab.info.id.clone()).ok_or_else(|| {
            Refusal("No page is open in this thread. Open one with preview_open.".into())
        })
    }

    pub fn tabs_of(&self, me: &Thread) -> Vec<Value> {
        let state = self.state();
        let own = state
            .tabs
            .values()
            .filter(|tab| tab.info.thread_id == me.id);
        own.map(|tab| {
            let mut told = told(&tab.info);
            told["tabId"] = tab.info.id.as_str().into();
            told["seenByUser"] = tab.is_watched().into();
            told["controlledByUser"] = tab.info.held.into();
            told
        })
        .collect()
    }

    /// The page of a tab, for an agent that may use it now.
    async fn agent_page(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        using: Use,
    ) -> Result<Page, Refusal> {
        if using == Use::Act {
            let is_held = self.change(app, id, |tab| {
                if !tab.info.held {
                    tab.act();
                }
                tab.info.held
            });
            if is_held == Some(true) {
                return refuse(
                    "The user has taken control of this tab. You can still look at it. Wait \
                     until they give it back, or ask them.",
                );
            }
        }
        let info = self.tab(id)?;
        if let Some(dialog) = &info.dialog {
            return refuse(asks(dialog));
        }
        if info.state == BrowserState::Crashed && using == Use::Look {
            return refuse(CRASHED);
        }
        let page = self.page(app, id).await?;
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
        let url = address::exact(text, app.config.bind.port())
            .map_err(|error| Refusal(error.to_string()))?;
        if !self.is_trusted(id, &url) && leads_to(&url).await == Some(Reach::Local) {
            return refuse(local(&url));
        }
        Ok(url)
    }

    fn is_trusted(&self, id: Option<&BrowserTabId>, url: &Url) -> bool {
        let state = self.state();
        let tab = id.and_then(|id| state.tabs.get(id));
        tab.zip(url.host_str())
            .is_some_and(|(tab, host)| tab.trusted.contains(host))
    }

    /// Whether an agent may use the page that is open: links, scripts and other names lead
    /// where an address was refused.
    async fn check_place(&self, app: &Shared, id: &BrowserTabId) -> Result<(), Refusal> {
        let (url, origin) = {
            let state = self.state();
            let Some(tab) = state.tabs.get(id) else {
                return Err(super::tab_not_found().into());
            };
            (tab.info.url.clone(), tab.origin())
        };
        let Some(url) = Url::parse(&url)
            .ok()
            .filter(|url| url.scheme().starts_with("http"))
        else {
            return Ok(());
        };
        if self.is_trusted(Some(id), &url) {
            return Ok(());
        }
        let reach = match origin {
            Some(reach) => Some(reach),
            None => leads_to(&url).await,
        };
        match reach {
            Some(Reach::Local) => {
                tracing::info!(
                    port = app.config.bind.port(),
                    "an agent was kept from the local network"
                );
                refuse(local(&url))
            }
            _ => Ok(()),
        }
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
        let title = self.title_now(id).await;
        self.change(app, id, |tab| {
            if let Some(title) = title {
                tab.set_title(&title);
            }
            tab.act();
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
        if self.tab(id)?.held {
            self.agent_page(app, id, Use::Act).await?;
        }
        let is_open = self.has_page(id)?;
        self.change(app, id, |tab| {
            tab.act();
            tab.starts(url);
        });
        let page = self.page(app, id).await?;
        if is_open {
            let visit = async {
                self.visit(app, id, &page, url.as_str())
                    .await
                    .map_err(|_| CdpError::Closed)
            };
            self.unless_asked(id, visit).await?;
        }
        self.settle(app, id).await
    }

    pub async fn agent_steps(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        to: &BrowserMove,
    ) -> Result<Value, Refusal> {
        if self.tab(id)?.state == BrowserState::Crashed {
            self.page(app, id).await?;
            return self.settle(app, id).await;
        }
        let page = self.agent_page(app, id, Use::Act).await?;
        self.step(app, id, &page, to).await?;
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
            let picture = match with_picture {
                // A page that is too busy to be drawn can still be read.
                true => self.small_picture(id, &page).await.ok(),
                false => None,
            };
            Ok((documents, picture))
        };
        let Some((documents, picture)) = self.unless_asked(id, read).await? else {
            return refuse("The page asks something. Answer it with preview_dialog.");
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
            picture,
        })
    }

    async fn small_picture(&self, id: &BrowserTabId, page: &Page) -> Result<String, CdpError> {
        let metrics = {
            let state = self.state();
            state.tabs.get(id).ok_or(CdpError::Closed)?.metrics()
        };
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
                let element = live.and_then(|live| live.refs.get(number)).copied();
                element.map(Some).ok_or_else(|| {
                    Refusal(format!(
                        "There is no e{number} on the page as it is now. Take a new \
                         preview_snapshot and use its references."
                    ))
                })
            }
            Place::Selector(selector) => {
                let until = Instant::now() + LOOKUP;
                loop {
                    let found = self.unless_asked(id, page.select(selector)).await?;
                    match found {
                        None => {
                            return refuse(
                                "The page asks something. Answer it with preview_dialog.",
                            );
                        }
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
            return Ok((*x, *y));
        }
        let element = self.node(id, page, place).await?.unwrap_or_default();
        page.find(element).await.map_err(|error| match error {
            CdpError::Refused(said) => Refusal(format!(
                "This element cannot be reached ({said}). It may be hidden or gone: take a new \
                 preview_snapshot."
            )),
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
        self.unless_asked(id, click).await?;
        self.settle(app, id).await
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
                    let answer = page
                        .on_element(element, scripts::SELECT, &[text.into()])
                        .await?;
                    if let Some(why) = answer.as_str() {
                        return refuse(format!("Nothing was chosen: {why}."));
                    }
                    return self.settle(app, id).await;
                }
                if page.focus(element).await.is_err() {
                    return refuse("This element takes no text.");
                }
            } else {
                let spot = self.spot(id, &page, place).await?;
                let click = page.click(spot, Button::Left, 1, Modifiers::default());
                self.unless_asked(id, click).await?;
            }
        }
        if clear {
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
            self.unless_asked(id, insert).await?;
        }
        if submit && let Ok(enter) = rustycrew_browser::keys::parse("Enter") {
            self.unless_asked(id, page.press(&enter)).await?;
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
            && page.focus(element).await.is_err()
        {
            return refuse("This element takes no keys.");
        }
        self.unless_asked(id, page.press(key)).await?;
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
                let state = self.state();
                let metrics = state.tabs.get(id).map(super::tab::Tab::metrics);
                metrics.map_or((1.0, 1.0), |size| {
                    (f64::from(size.width) / 2.0, f64::from(size.height) / 2.0)
                })
            }
        };
        self.unless_asked(id, page.scroll(x, y, by)).await?;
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
        let answer = self
            .unless_asked(id, page.evaluate(script, patience))
            .await?;
        self.check_place(app, id).await?;
        match answer {
            Some(Ok(value)) => Ok(value),
            Some(Err(mistake)) => refuse(format!("The script failed: {mistake}")),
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
                    Ok(None) => {
                        return refuse("The page asks something. Answer it with preview_dialog.");
                    }
                    // The page was replaced while it was looked at, or the selector is wrong.
                    Err(Refusal(said)) if said.contains("SyntaxError") => return refuse(said),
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
        let call = rpc::BrowserLookSet {
            id: id.clone(),
            look,
        };
        self.set_look(app, &call)?;
        let mut told = self.settle(app, id).await?;
        let state = self.state();
        if let Some(size) = state.tabs.get(id).map(super::tab::Tab::metrics) {
            (told["width"], told["height"]) = (size.width.into(), size.height.into());
        }
        Ok(told)
    }

    pub async fn agent_answers(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        accept: bool,
        text: Option<String>,
    ) -> Result<Value, Refusal> {
        let info = self.tab(id)?;
        if info.held {
            return refuse("The user has taken control of this tab and answers its questions.");
        }
        if info.dialog.is_none() {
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

fn asks(dialog: &PageDialog) -> String {
    format!(
        "The page waits for an answer to {}. Answer with preview_dialog.",
        Value::from(dialog.message.as_str())
    )
}

fn local(url: &Url) -> String {
    format!(
        "{} is on the local network of the user. An agent opens only pages of this machine and \
         of the internet. Ask the user to open it in the browser panel: you may then use it.",
        url.host_str().unwrap_or_default()
    )
}

/// Where the host of an address is. `None` when nobody knows it: the browser will say so.
async fn leads_to(url: &Url) -> Option<Reach> {
    if let Some(reach) = address::literal(url) {
        return Some(reach);
    }
    let host = address::host_to_resolve(url)?;
    let found = tokio::time::timeout(LOOKUP, tokio::net::lookup_host(host)).await;
    let reaches: Vec<Reach> = found
        .ok()?
        .ok()?
        .map(|one| address::reach(one.ip()))
        .collect();
    // One address in the local network is enough: the browser may take that one.
    let is_local = reaches.contains(&Reach::Local);
    is_local
        .then_some(Reach::Local)
        .or(reaches.first().copied())
}
