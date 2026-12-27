//! One page of the browser, and what can be done with it.

use crate::{
    cdp::{Cdp, CdpError},
    frames,
    keys::{Key, Modifiers},
    tree::Documents,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

/// A capture can hang for as long as a page is busy.
const CAPTURE: Duration = Duration::from_secs(5);
/// The world our own scripts run in, which the scripts of the page cannot see.
const WORLD: &str = "rustycrew";
const MAX_FRAMES: usize = 20;

/// A page this server is attached to.
#[derive(Clone)]
pub struct Page {
    pub cdp: Cdp,
    pub target: String,
    pub session: String,
    window: i64,
    laid_out: Arc<Mutex<LaidOut>>,
}

/// The size a page was last given, and how often it was.
#[derive(Debug, Default)]
struct LaidOut {
    times: u64,
    metrics: Option<Metrics>,
}

/// How large the page is laid out and drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// In pixels of the page, zoom taken in.
    pub width: u32,
    pub height: u32,
    /// Pixels drawn for each pixel of the page.
    pub scale: f64,
    /// Laid out as on a phone or a tablet.
    pub is_mobile: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cast {
    pub quality: u8,
    pub max_width: u32,
    pub max_height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    None,
    Left,
    Middle,
    Right,
}

impl Button {
    fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Left => "left",
            Self::Middle => "middle",
            Self::Right => "right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Move,
    Down,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mouse {
    pub press: Press,
    pub x: f64,
    pub y: f64,
    pub button: Button,
    /// Those held, as in `MouseEvent.buttons`.
    pub buttons: u8,
    pub clicks: u8,
    pub modifiers: Modifiers,
}

/// Where the page is in what was visited.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub url: String,
    pub title: String,
    pub back: Option<i64>,
    pub forward: Option<i64>,
}

/// A part of the page, in its pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Page {
    /// An empty page in a window of its own: behind another one of the same window it would
    /// not be drawn.
    pub async fn open(cdp: &Cdp, user_agent: &str) -> Result<Self, CdpError> {
        let made = cdp
            .call(
                None,
                "Target.createTarget",
                json!({ "url": "about:blank", "newWindow": true, "background": true }),
            )
            .await?;
        let target = made["targetId"].as_str().unwrap_or_default();
        Self::adopt(cdp, target, user_agent).await
    }

    async fn adopt(cdp: &Cdp, target: &str, user_agent: &str) -> Result<Self, CdpError> {
        let attached = cdp
            .call(
                None,
                "Target.attachToTarget",
                json!({ "targetId": target, "flatten": true }),
            )
            .await?;
        let session = attached["sessionId"].as_str().unwrap_or_default();
        let page = Self::begin(cdp, target, session, user_agent).await?;
        // Chromium 156 crashes the page when it goes somewhere before its process is up and knows
        // that it has the focus. That takes a second when the program was not in memory yet.
        page.view().await?;
        Ok(page)
    }

    /// A page that another one opened. It was stopped before its first request, and waits for
    /// [`Self::resume`].
    pub async fn take(
        cdp: &Cdp,
        target: &str,
        session: &str,
        user_agent: &str,
    ) -> Result<Self, CdpError> {
        Self::begin(cdp, target, session, user_agent).await
    }

    async fn begin(
        cdp: &Cdp,
        target: &str,
        session: &str,
        user_agent: &str,
    ) -> Result<Self, CdpError> {
        let mut page = Self {
            cdp: cdp.clone(),
            target: target.to_owned(),
            session: session.to_owned(),
            window: 0,
            laid_out: Arc::default(),
        };
        frames::follow(cdp, session);
        for domain in ["Page", "Runtime", "Network", "Log"] {
            page.tell(&format!("{domain}.enable"), json!({}));
        }
        page.tell(
            "Emulation.setUserAgentOverride",
            json!({ "userAgent": user_agent }),
        );
        page.tell(
            "Page.setInterceptFileChooserDialog",
            json!({ "enabled": true }),
        );
        let window = page.call("Browser.getWindowForTarget", json!({})).await?;
        page.window = window["windowId"].as_i64().unwrap_or_default();
        page.paint(true);
        Ok(page)
    }

    /// From now on each request of the page waits for a word: see [`frames`].
    pub fn guard(&self) {
        frames::guard(&self.cdp, &self.session);
    }

    pub fn resume(&self) {
        frames::resume(&self.cdp, &self.session);
    }

    pub fn tell(&self, method: &str, params: Value) {
        self.cdp.tell(Some(&self.session), method, params);
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, CdpError> {
        self.cdp.call(Some(&self.session), method, params).await
    }

    pub fn close(&self) {
        let target = json!({ "targetId": self.target });
        self.cdp.tell(None, "Target.closeTarget", target);
    }

    /// A page that nobody looks at is not drawn, which costs a processor. Its scripts go on.
    pub fn paint(&self, on: bool) {
        let state = if on { "normal" } else { "minimized" };
        self.tell(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": on }),
        );
        self.cdp.tell(
            None,
            "Browser.setWindowBounds",
            json!({ "windowId": self.window, "bounds": { "windowState": state } }),
        );
        if on {
            // One that it opened may lie over it in the same window.
            let target = json!({ "targetId": self.target });
            self.cdp.tell(None, "Target.activateTarget", target);
        }
    }

    fn laid_out(&self) -> MutexGuard<'_, LaidOut> {
        self.laid_out.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Once a picture is taken, the browser gives the page back the size that it had before. A
    /// size it was given meanwhile would be lost.
    fn lay_out_again(&self, times: u64) {
        let metrics = {
            let laid_out = self.laid_out();
            laid_out.metrics.filter(|_| laid_out.times != times)
        };
        if let Some(metrics) = metrics {
            self.set_metrics(metrics);
        }
    }

    pub fn set_metrics(&self, metrics: Metrics) {
        {
            let mut laid_out = self.laid_out();
            laid_out.times += 1;
            laid_out.metrics = Some(metrics);
        }
        self.tell(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": metrics.width,
                "height": metrics.height,
                "deviceScaleFactor": metrics.scale,
                "mobile": metrics.is_mobile,
            }),
        );
        self.tell(
            "Emulation.setTouchEmulationEnabled",
            json!({ "enabled": metrics.is_mobile, "maxTouchPoints": 5 }),
        );
    }

    pub fn set_dark(&self, dark: bool) {
        let value = if dark { "dark" } else { "light" };
        self.tell(
            "Emulation.setEmulatedMedia",
            json!({ "features": [{ "name": "prefers-color-scheme", "value": value }] }),
        );
    }

    /// Goes to an address. The answer is what went wrong, in the words of the browser: see
    /// [`explain`].
    pub async fn go(&self, url: &str) -> Result<Option<String>, CdpError> {
        let answer = self.call("Page.navigate", json!({ "url": url })).await?;
        Ok(answer["errorText"].as_str().map(str::to_owned))
    }

    pub async fn history(&self) -> Result<History, CdpError> {
        let history = self.call("Page.getNavigationHistory", json!({})).await?;
        Ok(read_history(&history))
    }

    pub async fn go_to_entry(&self, entry: i64) -> Result<(), CdpError> {
        self.call("Page.navigateToHistoryEntry", json!({ "entryId": entry }))
            .await
            .map(|_| ())
    }

    pub fn reload(&self) {
        self.tell("Page.reload", json!({}));
    }

    pub fn stop(&self) {
        self.tell("Page.stopLoading", json!({}));
    }

    pub fn start_cast(&self, cast: Cast) {
        // It cannot be changed while it runs.
        self.stop_cast();
        self.tell(
            "Page.startScreencast",
            json!({
                "format": "jpeg",
                "quality": cast.quality,
                "maxWidth": cast.max_width,
                "maxHeight": cast.max_height,
            }),
        );
    }

    pub fn stop_cast(&self) {
        self.tell("Page.stopScreencast", json!({}));
    }

    /// The browser sends no further picture before the last one is taken.
    pub fn took_frame(&self, number: i64) {
        self.tell("Page.screencastFrameAck", json!({ "sessionId": number }));
    }

    /// The size of what is visible, in pixels of the page. A page made for large screens is
    /// drawn smaller on a phone: more of its pixels are visible than the phone has.
    pub async fn view(&self) -> Result<(f64, f64), CdpError> {
        let layout = self.call("Page.getLayoutMetrics", json!({})).await?;
        let size = |key: &str| layout["cssVisualViewport"][key].as_f64().unwrap_or(0.0);
        let view = (size("clientWidth").round(), size("clientHeight").round());
        match view.0 >= 1.0 && view.1 >= 1.0 {
            true => Ok(view),
            false => Err(CdpError::Refused("the page has no size".into())),
        }
    }

    /// A picture of what is visible, in base64. A quality makes it a JPEG, else it is a PNG.
    pub async fn picture(
        &self,
        quality: Option<u8>,
        area: Option<Area>,
    ) -> Result<String, CdpError> {
        let mut how = match quality {
            Some(quality) => json!({ "format": "jpeg", "quality": quality }),
            None => json!({ "format": "png" }),
        };
        if let Some(area) = area {
            // The part is counted from the top of the page, not of the window.
            let layout = self.call("Page.getLayoutMetrics", json!({})).await?;
            let top = |key: &str| layout["cssVisualViewport"][key].as_f64().unwrap_or(0.0);
            how["clip"] = json!({
                "x": area.x + top("pageX"),
                "y": area.y + top("pageY"),
                "width": area.width,
                "height": area.height,
                "scale": 1,
            });
        }
        let times = self.laid_out().times;
        let answer = self
            .cdp
            .call_within(CAPTURE, Some(&self.session), "Page.captureScreenshot", how)
            .await;
        self.lay_out_again(times);
        answer?["data"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| CdpError::Refused("there is no picture".into()))
    }

    pub fn mouse(&self, mouse: Mouse) {
        self.tell("Input.dispatchMouseEvent", mouse_event(mouse));
    }

    pub fn wheel(&self, x: f64, y: f64, by: (f64, f64), modifiers: Modifiers) {
        self.tell("Input.dispatchMouseEvent", wheel_event(x, y, by, modifiers));
    }

    pub fn key(&self, key: &Key) {
        self.tell("Input.dispatchKeyEvent", key.event());
    }

    /// Text as a keyboard, an input method or a paste would put it.
    pub fn text(&self, text: &str) {
        self.tell("Input.insertText", json!({ "text": text }));
    }

    /// Text that an input method is still changing.
    pub fn compose(&self, text: &str) {
        let end = text.encode_utf16().count();
        self.tell(
            "Input.imeSetComposition",
            json!({ "text": text, "selectionStart": end, "selectionEnd": end }),
        );
    }

    /// Moves there, presses and lets go. The answer comes once the page has dealt with it.
    pub async fn click(
        &self,
        (x, y): (f64, f64),
        button: Button,
        clicks: u8,
        modifiers: Modifiers,
    ) -> Result<(), CdpError> {
        let mouse = |press, clicks| Mouse {
            press,
            x,
            y,
            button,
            buttons: 0,
            clicks,
            modifiers,
        };
        self.mouse(Mouse {
            button: Button::None,
            ..mouse(Press::Move, 0)
        });
        let mut last = Ok(Value::Null);
        for click in 1..=clicks {
            self.mouse(mouse(Press::Down, click));
            let up = mouse_event(mouse(Press::Up, click));
            last = self.call("Input.dispatchMouseEvent", up).await;
        }
        last.map(|_| ())
    }

    /// Presses a key and lets it go.
    pub async fn press(&self, key: &Key) -> Result<(), CdpError> {
        self.key(key);
        let up = Key {
            down: false,
            ..key.clone()
        };
        self.call("Input.dispatchKeyEvent", up.event())
            .await
            .map(|_| ())
    }

    pub async fn scroll(&self, x: f64, y: f64, by: (f64, f64)) -> Result<(), CdpError> {
        let event = wheel_event(x, y, by, Modifiers::default());
        self.call("Input.dispatchMouseEvent", event)
            .await
            .map(|_| ())
    }

    /// The middle of an element, brought into view.
    pub async fn find(&self, element: i64) -> Result<(f64, f64), CdpError> {
        let element = json!({ "backendNodeId": element });
        self.call("DOM.scrollIntoViewIfNeeded", element.clone())
            .await?;
        let quads = self.call("DOM.getContentQuads", element).await?;
        middle(&quads["quads"]).ok_or_else(|| CdpError::Refused("it has no size".into()))
    }

    pub async fn focus(&self, element: i64) -> Result<(), CdpError> {
        self.call("DOM.focus", json!({ "backendNodeId": element }))
            .await
            .map(|_| ())
    }

    /// Runs a function of ours on an element, out of reach of the page's own scripts.
    pub async fn on_element(
        &self,
        element: i64,
        function: &str,
        arguments: &[Value],
    ) -> Result<Value, CdpError> {
        let world = self.world().await?;
        let found = self
            .call(
                "DOM.resolveNode",
                json!({ "backendNodeId": element, "executionContextId": world }),
            )
            .await?;
        let arguments: Vec<Value> = arguments
            .iter()
            .map(|one| json!({ "value": one }))
            .collect();
        let answer = self
            .call(
                "Runtime.callFunctionOn",
                json!({
                    "objectId": found["object"]["objectId"],
                    "functionDeclaration": function,
                    "arguments": arguments,
                    "returnByValue": true,
                }),
            )
            .await?;
        value_of(&answer).map_err(CdpError::Refused)
    }

    async fn world(&self) -> Result<Value, CdpError> {
        let mut world = self
            .call(
                "Page.createIsolatedWorld",
                json!({ "frameId": self.target, "worldName": WORLD }),
            )
            .await?;
        Ok(world["executionContextId"].take())
    }

    /// Runs a script of ours, out of reach of the page's own scripts.
    pub async fn script(&self, script: &str) -> Result<Value, CdpError> {
        let world = self.world().await?;
        let answer = self
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": script,
                    "contextId": world,
                    "awaitPromise": true,
                    "returnByValue": true,
                }),
            )
            .await?;
        value_of(&answer).map_err(CdpError::Refused)
    }

    /// The element a CSS selector finds first.
    pub async fn select(&self, selector: &str) -> Result<Option<i64>, CdpError> {
        let world = self.world().await?;
        let script = format!("document.querySelector({})", Value::from(selector));
        let answer = self
            .call(
                "Runtime.evaluate",
                json!({ "expression": script, "contextId": world }),
            )
            .await?;
        if let Err(mistake) = value_of(&answer) {
            let first = mistake.lines().next().unwrap_or_default().to_owned();
            return Err(CdpError::Refused(first));
        }
        let Some(object) = answer["result"]["objectId"].as_str() else {
            return Ok(None);
        };
        let node = self
            .call("DOM.describeNode", json!({ "objectId": object }))
            .await?;
        Ok(node["node"]["backendNodeId"].as_i64())
    }

    /// Runs a script as one of the page. A mistake in it is an answer too.
    pub async fn evaluate(
        &self,
        script: &str,
        patience: Duration,
    ) -> Result<Result<Value, String>, CdpError> {
        let answer = self
            .cdp
            .call_within(
                patience,
                Some(&self.session),
                "Runtime.evaluate",
                json!({
                    "expression": script,
                    "awaitPromise": true,
                    "returnByValue": true,
                    "userGesture": true,
                }),
            )
            .await?;
        Ok(value_of(&answer))
    }

    /// What a screen reader would get, with the frames in it.
    pub async fn documents(&self) -> Result<Documents, CdpError> {
        let mut main = self.call("Accessibility.getFullAXTree", json!({})).await?;
        let frames = self.call("Page.getFrameTree", json!({})).await?;
        let mut inside = Vec::new();
        frames_below(&frames["frameTree"], &mut inside);
        let mut found = HashMap::new();
        for frame in inside.into_iter().take(MAX_FRAMES) {
            let frame = json!({ "frameId": frame });
            // One that has just gone.
            let Ok(owner) = self.call("DOM.getFrameOwner", frame.clone()).await else {
                continue;
            };
            let Some(owner) = owner["backendNodeId"].as_i64() else {
                continue;
            };
            let tree = self.call("Accessibility.getFullAXTree", frame).await;
            found.insert(owner, tree.ok().map(|mut tree| nodes(&mut tree)));
        }
        Ok(Documents {
            main: nodes(&mut main),
            frames: found,
        })
    }
}

/// The size of the page in a frame of the screencast, in its own pixels.
pub fn view_of(metadata: &Value) -> Option<(f64, f64)> {
    let number = |key: &str| metadata[key].as_f64().filter(|number| *number > 0.0);
    let factor = number("pageScaleFactor")?;
    let along = |key: &str| Some((number(key)? / factor).round());
    Some((along("deviceWidth")?, along("deviceHeight")?))
}

fn nodes(tree: &mut Value) -> Vec<Value> {
    match tree["nodes"].take() {
        Value::Array(nodes) => nodes,
        _ => Vec::new(),
    }
}

fn frames_below(tree: &Value, found: &mut Vec<String>) {
    for child in tree["childFrames"].as_array().into_iter().flatten() {
        found.extend(child["frame"]["id"].as_str().map(str::to_owned));
        frames_below(child, found);
    }
}

fn mouse_event(mouse: Mouse) -> Value {
    json!({
        "type": match mouse.press {
            Press::Move => "mouseMoved",
            Press::Down => "mousePressed",
            Press::Up => "mouseReleased",
        },
        "x": mouse.x,
        "y": mouse.y,
        "button": mouse.button.name(),
        "buttons": mouse.buttons,
        "clickCount": mouse.clicks,
        "modifiers": mouse.modifiers.bits(),
    })
}

fn wheel_event(x: f64, y: f64, (dx, dy): (f64, f64), modifiers: Modifiers) -> Value {
    json!({
        "type": "mouseWheel",
        "x": x,
        "y": y,
        "deltaX": dx,
        "deltaY": dy,
        "modifiers": modifiers.bits(),
    })
}

fn read_history(history: &Value) -> History {
    let entries = history["entries"].as_array().map_or(&[][..], Vec::as_slice);
    let current = history["currentIndex"].as_u64().unwrap_or(0) as usize;
    let id = |at: Option<usize>| entries.get(at?)?["id"].as_i64();
    let text = |key: &str| {
        let entry = entries.get(current);
        entry
            .and_then(|entry| entry[key].as_str())
            .unwrap_or_default()
            .to_owned()
    };
    // The empty page each tab begins with is nowhere to go back to.
    let before = current.checked_sub(1).filter(|before| {
        *before > 0
            || entries
                .first()
                .is_some_and(|first| first["url"] != "about:blank")
    });
    History {
        url: text("url"),
        title: text("title"),
        back: id(before),
        forward: id(current.checked_add(1)),
    }
}

/// The middle of the first of these shapes that has a size.
fn middle(quads: &Value) -> Option<(f64, f64)> {
    quads.as_array()?.iter().find_map(|quad| {
        let points: Vec<f64> = quad.as_array()?.iter().filter_map(Value::as_f64).collect();
        let [x1, y1, x2, y2, x3, y3, x4, y4] = points[..] else {
            return None;
        };
        // From its two diagonals, however it is turned.
        let size = ((x1 - x3) * (y2 - y4) - (x2 - x4) * (y1 - y3)).abs() / 2.0;
        (size > 0.5).then_some(((x1 + x2 + x3 + x4) / 4.0, (y1 + y2 + y3 + y4) / 4.0))
    })
}

fn value_of(answer: &Value) -> Result<Value, String> {
    let Some(mistake) = answer.get("exceptionDetails") else {
        let result = &answer["result"];
        // Numbers that JSON has no word for, such as NaN.
        let special = result.get("unserializableValue");
        return Ok(result
            .get("value")
            .or(special)
            .cloned()
            .unwrap_or(Value::Null));
    };
    let thrown = &mistake["exception"];
    let said = thrown["description"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            thrown.get("value").map(|value| match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
        })
        .or_else(|| mistake["text"].as_str().map(str::to_owned));
    Err(said.unwrap_or_else(|| "it failed".into()))
}

/// Why a page did not open, for people. `code` is what the browser says, such as
/// `net::ERR_CONNECTION_REFUSED`.
pub fn explain(code: &str, url: &str) -> String {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?.to_owned();
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| "this address".into());
    let code = code.trim_start_matches("net::");
    let said = match code {
        "ERR_CONNECTION_REFUSED" => format!("Nothing answers at {host}. Is the server started?"),
        "ERR_NAME_NOT_RESOLVED" => format!("There is no site named {host}."),
        "ERR_INTERNET_DISCONNECTED" | "ERR_NETWORK_CHANGED" => {
            "This machine is not connected to the network.".into()
        }
        "ERR_CONNECTION_TIMED_OUT" | "ERR_TIMED_OUT" => format!("{host} takes too long to answer."),
        "ERR_CONNECTION_RESET" | "ERR_CONNECTION_CLOSED" | "ERR_EMPTY_RESPONSE" => {
            format!("{host} closed the connection without sending a page.")
        }
        "ERR_ADDRESS_UNREACHABLE" => format!("{host} cannot be reached from this machine."),
        "ERR_SSL_PROTOCOL_ERROR" => {
            format!("{host} does not speak https. Try the address with http://.")
        }
        "ERR_TOO_MANY_REDIRECTS" => format!("{host} keeps sending the browser elsewhere."),
        "ERR_UNSAFE_PORT" => "Browsers refuse to open this port.".into(),
        "ERR_INVALID_RESPONSE" | "ERR_INVALID_HTTP_RESPONSE" => {
            format!("{host} answers, but not with a web page.")
        }
        "ERR_BLOCKED_BY_CLIENT" | "ERR_BLOCKED_BY_RESPONSE" => {
            "The browser was told not to open this page.".into()
        }
        code if code.starts_with("ERR_CERT") => {
            format!("The certificate of {host} is not valid, so the page was not opened.")
        }
        _ => return format!("The page did not open ({code})."),
    };
    format!("{said} ({code})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_leaves_out_the_first_empty_page() {
        let entry = |id: i64, url: &str| json!({ "id": id, "url": url, "title": "T" });
        let read = |at: usize, entries: &[Value]| {
            let history = read_history(&json!({ "currentIndex": at, "entries": entries }));
            (history.back, history.forward)
        };
        let blank = entry(1, "about:blank");
        assert_eq!(read(0, std::slice::from_ref(&blank)), (None, None));
        let own = [blank, entry(2, "http://a/"), entry(3, "http://b/")];
        assert_eq!(read(1, &own), (None, Some(3)));
        assert_eq!(read(2, &own), (Some(2), None));
        // One that another page opened begins with an address.
        assert_eq!(read(1, &own[1..]), (Some(2), None));
        assert_eq!(read_history(&json!({})), History::default());
    }

    #[test]
    fn a_page_that_is_drawn_smaller_has_more_pixels_than_its_picture() {
        // What Chrome 156 says of a page without a viewport tag on a phone.
        let of_phone = json!({ "pageScaleFactor": 0.3979591727256775,
            "deviceWidth": 390, "deviceHeight": 844 });
        assert_eq!(view_of(&of_phone), Some((980.0, 2121.0)));
        let plain = json!({ "pageScaleFactor": 1, "deviceWidth": 700, "deviceHeight": 500 });
        assert_eq!(view_of(&plain), Some((700.0, 500.0)));
        for odd in [
            json!({}),
            json!({ "pageScaleFactor": 0, "deviceWidth": 7, "deviceHeight": 5 }),
            json!({ "pageScaleFactor": 1, "deviceWidth": 7 }),
        ] {
            assert_eq!(view_of(&odd), None);
        }
    }

    #[test]
    fn the_middle_is_that_of_the_first_shape_with_a_size() {
        let flat = json!([5, 5, 5, 5, 5, 5, 5, 5]);
        let square = json!([0, 0, 10, 0, 10, 20, 0, 20]);
        let turned = json!([5, 0, 10, 5, 5, 10, 0, 5]);
        assert_eq!(middle(&json!([flat, square])), Some((5.0, 10.0)));
        assert_eq!(middle(&json!([turned])), Some((5.0, 5.0)));
        for none in [json!([flat]), json!([]), json!(null), json!([[1, 2]])] {
            assert_eq!(middle(&none), None);
        }
    }

    #[test]
    fn scripts_answer_with_values_or_with_their_mistake() {
        let value = |answer: Value| value_of(&answer);
        assert_eq!(
            value(json!({ "result": { "type": "undefined" } })),
            Ok(Value::Null)
        );
        assert_eq!(value(json!({ "result": { "value": [1] } })), Ok(json!([1])));
        let nan = json!({ "result": { "unserializableValue": "NaN" } });
        assert_eq!(value(nan), Ok(json!("NaN")));
        let thrown = json!({ "result": {}, "exceptionDetails": {
            "text": "Uncaught", "exception": { "description": "Error: x\n at 1" } } });
        assert_eq!(value(thrown), Err("Error: x\n at 1".into()));
        let odd =
            json!({ "exceptionDetails": { "text": "Uncaught", "exception": { "value": 3 } } });
        assert_eq!(value(odd), Err("3".into()));
    }

    #[test]
    fn what_went_wrong_is_said_with_the_name_of_the_host() {
        let refused = explain("net::ERR_CONNECTION_REFUSED", "http://localhost:3000/a");
        assert!(refused.contains("localhost:3000") && refused.contains("started"));
        assert!(explain("net::ERR_CERT_DATE_INVALID", "https://a.b/").contains("certificate"));
        assert!(explain("net::ERR_ODD", "nonsense").contains("ERR_ODD"));
    }
}
