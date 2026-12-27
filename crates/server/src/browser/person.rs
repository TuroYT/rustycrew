//! What a person does with a tab.

use super::{Browser, explain, scripts, stream, tab_not_found};
use crate::{
    Shared,
    api::{conflict, invalid},
    hub::ClientId,
    util::internal,
};
use rustycrew_browser::{
    Page, address,
    keys::{self, Modifiers},
    page::{Area, Button, Mouse, Press},
};
use rustycrew_proto::{rpc::*, *};
use serde_json::json;
use std::time::{Duration, Instant};
use url::Url;

/// Long enough for a busy page: a press on a list that is not found does nothing.
const LIST_PATIENCE: Duration = Duration::from_secs(2);
const MAX_TEXT: usize = 1_000_000;
const ZOOM: std::ops::RangeInclusive<u16> = 25..=300;
const SIZE: std::ops::RangeInclusive<u32> = 100..=3840;

impl Browser {
    /// The address for what a person typed.
    pub(super) async fn typed(&self, app: &Shared, text: &str) -> Result<Url, RpcError> {
        let settings = app.store.settings().await.map_err(internal)?;
        let port = app.config.bind.port();
        address::typed(text, &settings.browser.search, port)
            .map_err(|error| invalid(error.to_string()))
    }

    pub async fn go(&self, app: &Shared, call: BrowserGo) -> Result<(), RpcError> {
        let BrowserGo { id, to } = call;
        if let BrowserMove::To { text } = &to {
            let url = self.typed(app, text).await?;
            if !self.person_opens(app, &id, &url) {
                return Err(tab_not_found());
            }
            if !self.has_page(&id)? {
                // Opens at the new address.
                return self.start_again(app, &id).await;
            }
            let page = self.page(app, &id).await?;
            return self.visit(app, &id, &page, url.as_str()).await;
        }
        if !self.has_page(&id)? {
            return self.start_again(app, &id).await;
        }
        let page = self.page(app, &id).await?;
        self.step(app, &id, &page, &to).await
    }

    pub(super) fn has_page(&self, id: &BrowserTabId) -> Result<bool, RpcError> {
        let state = self.state();
        let tab = state.tabs.get(id).ok_or_else(tab_not_found)?;
        Ok(tab.live.is_some())
    }

    async fn start_again(&self, app: &Shared, id: &BrowserTabId) -> Result<(), RpcError> {
        self.page(app, id).await.map(|_| ())
    }

    /// Back, forward, again or no further.
    pub(super) async fn step(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        page: &Page,
        to: &BrowserMove,
    ) -> Result<(), RpcError> {
        match to {
            BrowserMove::Reload => {
                let failed = self.change(app, id, |tab| {
                    tab.info.notice = None;
                    tab.info.error.take().map(|_| tab.address().to_owned())
                });
                match failed.flatten() {
                    // The page of an error would only show itself again.
                    Some(url) => self.visit(app, id, page, &url).await?,
                    None => page.reload(),
                }
            }
            BrowserMove::Stop => page.stop(),
            BrowserMove::Back | BrowserMove::Forward => {
                let history = page.history().await.map_err(explain)?;
                let entry = match to {
                    BrowserMove::Back => history.back,
                    _ => history.forward,
                };
                if let Some(entry) = entry {
                    page.go_to_entry(entry).await.map_err(explain)?;
                }
            }
            BrowserMove::To { .. } | BrowserMove::Unknown => {}
        }
        Ok(())
    }

    pub async fn input(
        &self,
        app: &Shared,
        client: ClientId,
        call: BrowserInput,
    ) -> Result<(), RpcError> {
        let page = {
            let mut state = self.state();
            let tab = state.tabs.get_mut(&call.id).ok_or_else(tab_not_found)?;
            if tab.info.agent_acts && !tab.info.held {
                return Err(conflict(
                    "The agent is using this page. Take control to use it yourself.",
                ));
            }
            // The page takes the size of the panel that is used.
            if tab.viewers.contains_key(&client) && tab.lead != Some(client) {
                tab.lead = Some(client);
                tab.show();
            }
            match tab.wake() {
                Some(page) => page,
                // Nothing to press on while it sleeps or after it crashed.
                None => return Ok(()),
            }
        };
        for input in call.input {
            self.put(app, &call.id, &page, input).await;
        }
        Ok(())
    }

    /// Nothing here waits for the page, which may be busy or stopped at a question.
    async fn put(&self, app: &Shared, id: &BrowserTabId, page: &Page, input: PageInput) {
        match input {
            PageInput::Mouse {
                action,
                x,
                y,
                button,
                buttons,
                clicks,
                held,
            } => {
                let opens = action == MouseAction::Down && button == 0;
                if opens && self.open_menu(app, id, page, x, y).await {
                    return;
                }
                page.mouse(Mouse {
                    press: match action {
                        MouseAction::Move => Press::Move,
                        MouseAction::Down => Press::Down,
                        MouseAction::Up => Press::Up,
                    },
                    x,
                    y,
                    button: match (action, button) {
                        (MouseAction::Move, _) if buttons == 0 => Button::None,
                        (_, 1) => Button::Middle,
                        (_, 2) => Button::Right,
                        _ => Button::Left,
                    },
                    buttons,
                    clicks: clicks.min(3),
                    modifiers: modifiers(held),
                });
            }
            PageInput::Wheel { x, y, dx, dy, held } => page.wheel(x, y, (dx, dy), modifiers(held)),
            PageInput::Key {
                down,
                key,
                code,
                repeat,
                held,
                number,
                alt_types,
            } => page.key(&keys::Key {
                key,
                code,
                modifiers: modifiers(held),
                down,
                repeat,
                number,
                alt_types,
            }),
            PageInput::Text { text } => page.text(crate::util::first_chars(&text, MAX_TEXT)),
            PageInput::Compose { text } => page.compose(&text),
            PageInput::Unknown => {}
        }
    }

    /// The picture of a page does not show its lists of choices, so the client does. True when
    /// there is one at this place: the press is then not for the page.
    async fn open_menu(
        &self,
        app: &Shared,
        id: &BrowserTabId,
        page: &Page,
        x: f64,
        y: f64,
    ) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return true;
        }
        let is_blocked = self.tab(id).map_or(true, |tab| tab.dialog.is_some());
        if is_blocked {
            return true;
        }
        let script = scripts::menu_at(x, y);
        let asked = tokio::time::timeout(LIST_PATIENCE, page.script(&script)).await;
        let menu = match asked {
            Ok(Ok(found)) => serde_json::from_value::<Option<PageMenu>>(found).unwrap_or(None),
            _ => None,
        };
        let is_open = menu.is_some();
        self.change(app, id, |tab| tab.info.menu = menu);
        is_open
    }

    pub async fn pick(&self, app: &Shared, call: BrowserMenuPick) -> Result<(), RpcError> {
        let menu = self
            .change(app, &call.id, |tab| tab.info.menu.take())
            .ok_or_else(tab_not_found)?;
        if let (Some(_), Some(index)) = (menu, call.index) {
            let page = self.page(app, &call.id).await?;
            page.script(&scripts::pick(index)).await.map_err(explain)?;
        }
        Ok(())
    }

    pub fn set_look(&self, app: &Shared, call: &BrowserLookSet) -> Result<(), RpcError> {
        let look = call.look;
        if let Some(Viewport::Size { width, height }) = look.viewport
            && !(SIZE.contains(&width) && SIZE.contains(&height))
        {
            return Err(invalid(format!(
                "A page is between {} and {} pixels wide and high.",
                SIZE.start(),
                SIZE.end()
            )));
        }
        self.change(app, &call.id, |tab| {
            if let Some(viewport) = look.viewport {
                tab.info.viewport = viewport;
            }
            if let Some(zoom) = look.zoom {
                tab.info.zoom = zoom.clamp(*ZOOM.start(), *ZOOM.end());
            }
            if let Some(dark) = look.dark {
                tab.set_dark(dark);
            }
            tab.info.menu = None;
            tab.show();
        })
        .ok_or_else(tab_not_found)
    }

    pub fn hold(&self, app: &Shared, call: &BrowserHold) -> Result<(), RpcError> {
        self.change(app, &call.id, |tab| {
            tab.info.held = call.held;
            // Without the page on a screen, they are gone already.
            tab.left = (!tab.is_watched()).then(Instant::now);
            tab.end_act();
        })
        .ok_or_else(tab_not_found)
    }

    pub fn answer(&self, app: &Shared, call: BrowserDialogAnswer) -> Result<(), RpcError> {
        self.change(app, &call.id, |tab| {
            // Somebody else may have answered meanwhile.
            let Some(live) = tab.live.as_ref().filter(|_| tab.info.dialog.is_some()) else {
                return;
            };
            live.page.tell(
                "Page.handleJavaScriptDialog",
                json!({ "accept": call.accept, "promptText": call.text.unwrap_or_default() }),
            );
            tab.info.dialog = None;
        })
        .ok_or_else(tab_not_found)
    }

    pub fn dismiss(&self, app: &Shared, id: &BrowserTabId) -> Result<(), RpcError> {
        self.change(app, id, |tab| tab.info.notice = None)
            .ok_or_else(tab_not_found)
    }

    pub async fn picture(&self, app: &Shared, call: BrowserPicture) -> Result<String, RpcError> {
        self.refuse_blocked(&call.id)?;
        let page = self.page(app, &call.id).await?;
        let area = call.area.and_then(|area| {
            let numbers = [area.x, area.y, area.width, area.height];
            let is_real = numbers.iter().all(|number| number.is_finite());
            (is_real && area.width >= 1.0 && area.height >= 1.0).then_some(Area {
                x: area.x,
                y: area.y,
                width: area.width.min(f64::from(*SIZE.end())),
                height: area.height.min(f64::from(*SIZE.end())),
            })
        });
        page.picture(None, area).await.map_err(explain)
    }

    fn refuse_blocked(&self, id: &BrowserTabId) -> Result<(), RpcError> {
        match self.tab(id)?.dialog {
            Some(_) => Err(conflict("The page asks something. Answer it first.")),
            None => Ok(()),
        }
    }

    pub async fn copy(&self, app: &Shared, call: BrowserCopy) -> Result<String, RpcError> {
        self.refuse_blocked(&call.id)?;
        let page = self.page(app, &call.id).await?;
        let text = page.script(scripts::SELECTION).await.map_err(explain)?;
        let text = text.as_str().unwrap_or_default().to_owned();
        if call.cut && !text.is_empty() {
            page.tell(
                "Input.dispatchKeyEvent",
                json!({ "type": "rawKeyDown", "commands": ["delete"] }),
            );
        }
        Ok(text)
    }

    pub async fn element(
        &self,
        app: &Shared,
        call: BrowserElementAt,
    ) -> Result<Option<PageElement>, RpcError> {
        if !call.x.is_finite() || !call.y.is_finite() {
            return Err(invalid("This is no place on a page."));
        }
        self.refuse_blocked(&call.id)?;
        let page = self.page(app, &call.id).await?;
        let script = scripts::element_at(call.x, call.y);
        let found = page.script(&script).await.map_err(explain)?;
        serde_json::from_value(found).map_err(internal)
    }

    pub async fn watched(
        &self,
        app: &Shared,
        client: ClientId,
        call: BrowserWatch,
    ) -> Result<(), RpcError> {
        let viewer = stream::Viewer::new(call.width, call.height, call.scale);
        self.watch(app, client, &call.id, viewer).await
    }
}

fn modifiers(held: HeldKeys) -> Modifiers {
    Modifiers {
        alt: held.alt,
        ctrl: held.ctrl,
        meta: held.meta,
        shift: held.shift,
    }
}
