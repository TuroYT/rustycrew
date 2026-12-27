//! What happens in the browser, written on the tabs.

use super::{
    Browser, Steering,
    tab::{Live, Tab},
};
use crate::{Shared, util::now};
use rustycrew_browser::{Event, Page, tree::short_address};
use rustycrew_proto::*;
use serde_json::{Value, json};
use std::net::IpAddr;

const MAX_MESSAGE: usize = 2000;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

impl Browser {
    pub(super) fn on_event(&self, app: &Shared, steering: &Steering, event: Event) {
        let Event {
            session,
            method,
            params,
        } = event;
        let Some(session) = session else {
            return self.on_browser_event(app, steering, &method, &params);
        };
        let mut state = self.state();
        let tab = state.tabs.values_mut().find(|tab| {
            let live = tab.live.as_ref();
            live.is_some_and(|live| live.page.session == session)
        });
        let Some(tab) = tab else {
            return;
        };
        if method == "Page.screencastFrame" {
            let number = params["sessionId"].as_i64().unwrap_or_default();
            return tab.framed(&app.hub, number, text(&params, "data"));
        }
        let moved = tab.on_page_event(&method, &params);
        tab.publish(&app.hub);
        if moved && let Some(live) = &tab.live {
            tokio::spawn(look_up(app.clone(), tab.info.id.clone(), live.page.clone()));
        }
    }

    fn on_browser_event(&self, app: &Shared, steering: &Steering, method: &str, params: &Value) {
        let info = &params["targetInfo"];
        match method {
            "Target.targetCreated" if info["type"] == "page" => {
                if let Some(opener) = info["openerId"].as_str() {
                    self.on_popup(app, steering, opener, text(info, "targetId"));
                }
            }
            "Target.targetInfoChanged" => {
                self.of_target(app, text(info, "targetId"), |tab| {
                    tab.set_title(title(info));
                });
            }
            "Target.targetCrashed" => {
                let (status, code) = (text(params, "status"), &params["errorCode"]);
                tracing::warn!("a page crashed: {status} ({code})");
                self.of_target(app, text(params, "targetId"), |tab| {
                    tab.lose(BrowserState::Crashed);
                });
            }
            // All pages go when the browser is told to end: their tabs only fall asleep.
            "Target.targetDestroyed" if !self.is_told_to_end(steering) => {
                // The page closed itself. One that crashed is no longer known here.
                let id = self.of_target(app, text(params, "targetId"), |tab| tab.info.id.clone());
                if let Some(id) = id {
                    let _ = self.close(app, &id);
                }
            }
            _ => {}
        }
    }

    /// Takes the titles from what the browser says about all its pages.
    pub(super) fn take_titles(&self, app: &Shared, targets: &Value) {
        for info in targets.as_array().into_iter().flatten() {
            self.of_target(app, text(info, "targetId"), |tab| {
                if tab.info.error.is_none() {
                    tab.set_title(title(info));
                }
            });
        }
    }

    fn of_target<T>(
        &self,
        app: &Shared,
        target: &str,
        change: impl FnOnce(&mut Tab) -> T,
    ) -> Option<T> {
        let mut state = self.state();
        let tab = state.tabs.values_mut().find(|tab| {
            let live = tab.live.as_ref();
            live.is_some_and(|live| live.page.target == target)
        })?;
        let result = change(tab);
        tab.publish(&app.hub);
        Some(result)
    }

    /// A page opened another one: it becomes a tab of the same thread.
    fn on_popup(&self, app: &Shared, steering: &Steering, opener: &str, target: &str) {
        let of_opener = self.of_target(app, opener, |tab| {
            let thread = tab.info.thread_id.clone();
            (tab.info.id.clone(), thread, tab.trusted.clone())
        });
        let Some((beside, thread, trusted)) = of_opener else {
            return;
        };
        let id = match self.add(app, thread, Some(&beside)) {
            Ok(id) => id,
            Err(error) => {
                let target = json!({ "targetId": target });
                steering.cdp.tell(None, "Target.closeTarget", target);
                self.change(app, &beside, |tab| tab.info.notice = Some(error.message));
                return;
            }
        };
        let (app, steering, target) = (app.clone(), steering.clone(), target.to_owned());
        tokio::spawn(async move {
            let page = Page::adopt(&steering.cdp, &target, &steering.user_agent).await;
            let Ok(page) = page else {
                // It was closed again at once.
                let _ = app.browser.close(&app, &id);
                return;
            };
            let live = Live::new(steering.number, page.clone());
            app.browser.change(&app, &id, |tab| {
                tab.trusted = trusted;
                tab.attach(live);
            });
            look_up(app, id, page).await;
        });
    }
}

/// Reads the address, the title and the way back once the page moved.
async fn look_up(app: Shared, id: BrowserTabId, page: Page) {
    let Ok(history) = page.history().await else {
        return;
    };
    app.browser.change(&app, &id, |tab| {
        let is_same = tab
            .live
            .as_ref()
            .is_some_and(|live| live.page.session == page.session);
        if !is_same {
            return;
        }
        if !history.url.is_empty() {
            tab.set_url(&history.url);
        }
        tab.set_title(&history.title);
        tab.info.can_go_back = history.back.is_some();
        tab.info.can_go_forward = history.forward.is_some();
    });
}

/// The title of a page. For one without, the browser gives its address, shortened.
fn title(info: &Value) -> &str {
    let title = text(info, "title");
    let address = text(info, "url");
    let short = address.split_once("://").map_or(address, |(_, rest)| rest);
    let is_address = title == address || title.trim_end_matches('/') == short.trim_end_matches('/');
    if is_address { "" } else { title }
}

impl Tab {
    /// True when the page may have another address, title or way back.
    fn on_page_event(&mut self, method: &str, params: &Value) -> bool {
        let Some(live) = &mut self.live else {
            return false;
        };
        let is_main = |frame: &Value| frame.as_str() == Some(live.page.target.as_str());
        match method {
            "Page.frameStartedLoading" if is_main(&params["frameId"]) => {
                self.info.state = BrowserState::Loading;
            }
            "Page.frameStoppedLoading" if is_main(&params["frameId"]) => {
                self.info.state = BrowserState::Ready;
                return true;
            }
            "Page.navigatedWithinDocument" if is_main(&params["frameId"]) => return true,
            "Page.frameNavigated" if is_main(&params["frame"]["id"]) => {
                self.on_document(&params["frame"]);
                return true;
            }
            "Page.javascriptDialogOpening" => {
                self.info.dialog = Some(dialog(params));
                self.info.menu = None;
            }
            "Page.javascriptDialogClosed" => self.info.dialog = None,
            "Page.fileChooserOpened" => {
                self.info.notice = Some(
                    "This page asks for a file. Pages in this browser cannot be given files yet: \
                     open it in your own browser for that."
                        .into(),
                );
            }
            "Page.downloadWillBegin" => {
                let name = crate::util::first_chars(text(params, "suggestedFilename"), 100);
                self.info.notice = Some(format!(
                    "The download of \"{name}\" was refused. Open the page in your own browser \
                     to get it."
                ));
            }
            "Network.requestWillBeSent" => {
                let request = &params["request"];
                let id = text(params, "requestId");
                let address = text(request, "url");
                self.records.request(id, text(request, "method"), address);
            }
            "Network.responseReceived" => self.on_response(params),
            "Network.loadingFinished" => {
                self.records.requests.remove(text(params, "requestId"));
            }
            "Network.loadingFailed" => self.on_failure(params),
            "Runtime.consoleAPICalled" => {
                let arguments = params["args"].as_array().into_iter().flatten();
                let words: Vec<String> = arguments.map(printed).collect();
                let kind = text(params, "type").to_owned();
                self.records.add(now(), &kind, &words.join(" "));
            }
            "Runtime.exceptionThrown" => {
                let details = &params["exceptionDetails"];
                let said = details["exception"]["description"].as_str();
                let said = said.unwrap_or_else(|| text(details, "text"));
                self.records.add(now(), "exception", said);
            }
            // What the network says is recorded with its address above.
            "Log.entryAdded" if params["entry"]["source"] != "network" => {
                let entry = &params["entry"];
                self.records
                    .add(now(), text(entry, "level"), text(entry, "text"));
            }
            _ => {}
        }
        false
    }

    fn on_document(&mut self, frame: &Value) {
        let Some(live) = &mut self.live else {
            return;
        };
        live.loader = text(frame, "loaderId").to_owned();
        // Elements of the page before.
        live.refs.clear();
        live.stream.forget_best();
        self.info.menu = None;
        let failed = live.failure.take();
        let Some(url) = frame["unreachableUrl"]
            .as_str()
            .filter(|url| !url.is_empty())
        else {
            self.info.error = None;
            self.set_url(text(frame, "url"));
            return;
        };
        let error = failed
            .filter(|(request, _)| *request == text(frame, "loaderId"))
            .map_or_else(|| "ERR_FAILED".to_owned(), |(_, error)| error);
        self.failed(&error, url);
    }

    fn on_response(&mut self, params: &Value) {
        let response = &params["response"];
        let status = response["status"].as_i64().unwrap_or_default();
        if status >= 400 {
            let id = text(params, "requestId");
            let method = self
                .records
                .requests
                .get(id)
                .map(|(method, _)| method.clone());
            let method = method.unwrap_or_else(|| "GET".into());
            let address = short_address(text(response, "url"));
            let line = format!("{method} {address} answered {status}");
            self.records.add(now(), "network", &line);
        }
        let Some(live) = &mut self.live else {
            return;
        };
        let is_page = params["type"] == "Document" && params["frameId"] == *live.page.target;
        let ip = text(response, "remoteIPAddress").trim_matches(['[', ']']);
        if is_page {
            let ip = ip.parse::<IpAddr>().ok();
            live.came_from = ip.map(|ip| (text(params, "loaderId").to_owned(), ip));
        }
    }

    fn on_failure(&mut self, params: &Value) {
        let id = text(params, "requestId");
        let error = text(params, "errorText");
        let request = self.records.requests.remove(id);
        if params["canceled"] == true {
            return;
        }
        if let Some((method, address)) = request {
            let line = format!("{method} {address} failed: {error}");
            self.records.add(now(), "network", &line);
        }
        if params["type"] == "Document"
            && let Some(live) = &mut self.live
        {
            live.failure = Some((id.to_owned(), error.to_owned()));
        }
    }
}

fn dialog(params: &Value) -> PageDialog {
    let kind = match text(params, "type") {
        "confirm" => DialogKind::Confirm,
        "prompt" => DialogKind::Prompt,
        "beforeunload" => DialogKind::Leave,
        _ => DialogKind::Alert,
    };
    let cut = |key: &str| crate::util::first_chars(text(params, key), MAX_MESSAGE).to_owned();
    PageDialog {
        kind,
        message: cut("message"),
        text: cut("defaultPrompt"),
    }
}

/// An argument of `console.log`, as short as the console shows it.
fn printed(argument: &Value) -> String {
    let value = &argument["value"];
    if let Some(text) = value.as_str() {
        return text.to_owned();
    }
    if !value.is_null() {
        return value.to_string();
    }
    let preview = argument["preview"]["properties"].as_array();
    if let Some(properties) = preview {
        let parts = properties
            .iter()
            .map(|one| format!("{}: {}", text(one, "name"), text(one, "value")));
        return format!("{{{}}}", parts.collect::<Vec<_>>().join(", "));
    }
    let special = argument["unserializableValue"].as_str();
    let said = special.or(argument["description"].as_str());
    said.unwrap_or(text(argument, "type")).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_no_title() {
        let title_of = |title: &str, url: &str| {
            super::title(&json!({ "title": title, "url": url })).to_owned()
        };
        assert_eq!(title_of("Shop", "http://localhost:1/"), "Shop");
        assert_eq!(title_of("localhost:1", "http://localhost:1/"), "");
        assert_eq!(title_of("localhost:1/a?b", "http://localhost:1/a?b"), "");
        assert_eq!(title_of("about:blank", "about:blank"), "");
        assert_eq!(title_of("localhost", "http://localhost:1/"), "localhost");
        assert_eq!(super::title(&json!({})), "");
    }

    #[test]
    fn arguments_print_like_in_a_console() {
        for (argument, expected) in [
            (json!({ "type": "string", "value": "a" }), "a"),
            (json!({ "type": "number", "value": 3 }), "3"),
            (json!({ "type": "undefined" }), "undefined"),
            (
                json!({ "type": "number", "unserializableValue": "NaN" }),
                "NaN",
            ),
            (
                json!({ "type": "object", "description": "Array(2)" }),
                "Array(2)",
            ),
            (
                json!({ "type": "object", "preview": { "properties": [
                    { "name": "a", "value": "1" }, { "name": "b", "value": "x" } ] } }),
                "{a: 1, b: x}",
            ),
        ] {
            assert_eq!(printed(&argument), expected);
        }
    }

    #[test]
    fn dialogs_are_known_by_their_kind() {
        let of = |kind: &str| dialog(&json!({ "type": kind, "message": "m" })).kind;
        assert_eq!(of("alert"), DialogKind::Alert);
        assert_eq!(of("confirm"), DialogKind::Confirm);
        assert_eq!(of("prompt"), DialogKind::Prompt);
        assert_eq!(of("beforeunload"), DialogKind::Leave);
        let long = "é".repeat(5000);
        let cut = dialog(&json!({ "type": "alert", "message": long }));
        assert_eq!(cut.message.chars().count(), MAX_MESSAGE);
    }
}
