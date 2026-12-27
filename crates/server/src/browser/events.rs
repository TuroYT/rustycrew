//! What happens in the browser, written on the tabs.

use super::{
    Browser, Steering,
    guard::text,
    tab::{MAX_LINE, Tab},
};
use crate::{Shared, util::now};
use rustycrew_browser::page::view_of;
use rustycrew_browser::{Event, Page, cdp::TOO_LARGE, frames, tree::short_address};
use rustycrew_proto::*;
use serde_json::Value;
use std::net::IpAddr;

const MAX_MESSAGE: usize = 2000;

/// A page that sends as much as this again and again is stopped.
const MOST_EXCESSES: u8 = 3;
/// A title is asked for twice each second.
const MAX_TITLE: usize = 1 << 20;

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
        if self.on_inside(app, &steering.cdp, &session, &method, &params) {
            return;
        }
        let mut state = self.state();
        let tab = state.tabs.values_mut().find(|tab| {
            let live = tab.live.as_ref();
            live.is_some_and(|live| live.page.session == session || live.inside.has(&session))
        });
        let Some(tab) = tab else {
            return;
        };
        if method == TOO_LARGE {
            tab.exceeded(&params);
            return tab.publish(&app.hub);
        }
        let is_whole = tab.live.as_ref();
        if is_whole.is_none_or(|live| live.page.session != session) {
            // Of a frame, only where it comes from counts: the page tells the rest.
            if method == "Network.responseReceived" {
                tab.answered(&params);
            }
            return;
        }
        if method == "Page.screencastFrame" {
            let number = params["sessionId"].as_i64().unwrap_or_default();
            let view = view_of(&params["metadata"]);
            return tab.framed(&app.hub, number, text(&params, "data"), view);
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
            "Target.attachedToTarget" => {
                let session = text(params, "sessionId");
                match text(info, "type") {
                    "page" if info["openerId"].is_string() => {
                        self.on_popup(app, steering, session, info);
                    }
                    // Opened by this server, which attached to it as well.
                    "page" => {
                        frames::resume(&steering.cdp, session);
                        frames::leave(&steering.cdp, session);
                    }
                    _ => self.on_worker(&steering.cdp, session, info),
                }
            }
            "Target.detachedFromTarget" => {
                self.state().workers.remove(text(params, "sessionId"));
            }
            TOO_LARGE => {
                self.of_target(app, text(params, "targetId"), |tab| tab.exceeded(params));
            }
            "Target.targetInfoChanged" => {
                self.of_target(app, text(info, "targetId"), |tab| tab.named(info));
            }
            "Target.targetCrashed" => {
                let (status, code) = (text(params, "status"), &params["errorCode"]);
                tracing::warn!("a page crashed: {status} ({code})");
                self.of_target(app, text(params, "targetId"), |tab| {
                    tab.lose(BrowserState::Crashed);
                });
            }
            "Target.targetDestroyed" => {
                // The page closed itself. One that crashed, or that ended with its browser, is
                // no longer known here.
                let id = self.of_target(app, text(params, "targetId"), |tab| tab.info.id.clone());
                if let Some(id) = id {
                    let _ = self.close(app, &id);
                }
            }
            _ => {}
        }
    }

    pub(super) fn take_title(&self, app: &Shared, info: &Value) {
        self.of_target(app, text(info, "targetId"), |tab| {
            if tab.info.error.is_none() {
                tab.named(info);
            }
        });
    }

    pub(super) fn stop_page(&self, app: &Shared, page: &Page) {
        self.of_target(app, &page.target, Tab::stop_page);
    }

    pub(super) fn of_target<T>(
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
}

/// Reads the address, the title and the way back once the page moved.
pub(super) async fn look_up(app: Shared, id: BrowserTabId, page: Page) {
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
    /// Takes the title from what the browser says about a page.
    fn named(&mut self, info: &Value) {
        if text(info, "title").len() > MAX_TITLE {
            self.exceed();
        }
        self.set_title(title(info));
    }

    /// The page sent something that is too large to be read.
    fn exceeded(&mut self, params: &Value) {
        match text(params, "method") {
            "Page.screencastFrame" => self.coarser(),
            _ => self.exceed(),
        }
    }

    fn exceed(&mut self) {
        let Some(live) = &mut self.live else {
            return;
        };
        live.excesses += 1;
        if live.excesses >= MOST_EXCESSES {
            self.stop_page();
        }
    }

    /// Ends a page that would keep this server busy with nothing else.
    pub(super) fn stop_page(&mut self) {
        if let Some(live) = &self.live {
            tracing::warn!("a page was stopped: what it says is too large");
            live.page.close();
        }
        self.lose(BrowserState::Crashed);
    }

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
            // What a machine of the local network says is not kept for agents.
            "Runtime.consoleAPICalled" | "Runtime.exceptionThrown" | "Log.entryAdded"
                if self.off_limits().is_some() => {}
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
                let line = line(params["args"].as_array().map_or(&[], Vec::as_slice));
                self.records.add(now(), text(params, "type"), &line);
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
        live.inside.forget();
        live.excesses = 0;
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
        self.answered(params);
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

/// The arguments of `console.log` in a line, as short as the console shows them. What would be
/// cut off is not copied first: an argument may have millions of characters.
fn line(arguments: &[Value]) -> String {
    let mut line = String::new();
    for (at, argument) in arguments.iter().enumerate() {
        if at > 0 {
            line.push(' ');
        }
        print(argument, &mut line);
        if line.len() > MAX_LINE {
            break;
        }
    }
    line
}

fn print(argument: &Value, line: &mut String) {
    let mut put = |text: &str| line.push_str(crate::util::first_chars(text, MAX_LINE));
    let value = &argument["value"];
    if let Some(text) = value.as_str() {
        return put(text);
    }
    if !value.is_null() {
        return put(&value.to_string());
    }
    if let Some(properties) = argument["preview"]["properties"].as_array() {
        put("{");
        for (at, one) in properties.iter().enumerate() {
            put(if at > 0 { ", " } else { "" });
            put(text(one, "name"));
            put(": ");
            put(text(one, "value"));
        }
        return put("}");
    }
    let special = argument["unserializableValue"].as_str();
    let said = special.or(argument["description"].as_str());
    put(said.unwrap_or(text(argument, "type")));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            assert_eq!(line(&[argument]), expected);
        }
    }

    #[test]
    fn a_line_takes_no_more_than_is_kept() {
        let long = json!({ "type": "string", "value": "é".repeat(1_000_000) });
        let short = json!({ "type": "string", "value": "a" });
        let of = |arguments: &[Value]| line(arguments).chars().count();
        assert_eq!(of(&[]), 0);
        assert_eq!(of(&[short.clone(), short.clone()]), 3);
        assert_eq!(of(&[short, long.clone(), long]), 2 + MAX_LINE);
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
