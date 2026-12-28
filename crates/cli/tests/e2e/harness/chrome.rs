//! A real browser without a window, driven over the DevTools protocol.

use super::{PATIENCE, eventually};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};
use tempfile::TempDir;
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

/// Set where these tests must not be skipped.
const REQUIRED: &str = "RUSTYCREW_BROWSER_TESTS";
#[cfg(unix)]
const NAMES: [&str; 4] = [
    "google-chrome-stable",
    "google-chrome",
    "chromium",
    "chromium-browser",
];
/// Every Windows has it, and no installer adds a browser to the `PATH`.
#[cfg(windows)]
const NAMES: [&str; 1] = [r"Microsoft\Edge\Application\msedge.exe"];
const LOOK: Duration = Duration::from_millis(50);
/// More than any step of a page takes. A failure shows sooner than with [`PATIENCE`].
const PAGE_PATIENCE: Duration = Duration::from_secs(45);

/// What the helpers below find elements with: the text a person reads, or the name that a screen
/// reader says.
const HELPERS: &str = r#"
globalThis.shown = (element) => element.checkVisibility({ visibilityProperty: true });
globalThis.named = (text) => {
  const name = (e) => [e.ariaLabel, e.innerText?.trim(), e.innerText?.trim().split("\n")[0]];
  const all = document.querySelectorAll("a, button, [role=menuitem], [role=menuitemradio], [role=menuitemcheckbox], [role=option], [role=radio], summary, label");
  const found = [...all].filter((e) => shown(e) && !e.disabled);
  return found.find((e) => name(e).includes(text)) ?? found.find((e) => name(e).some((n) => n?.startsWith(text)));
};
"#;

pub struct Chrome {
    child: Child,
    profile: TempDir,
    /// `127.0.0.1:port`
    address: String,
    /// The path of the browser itself, next to those of its tabs.
    path: String,
}

impl Drop for Chrome {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The browser and the web client, or `None` where one of them is missing and nobody insists.
fn program() -> Option<PathBuf> {
    let folders = folders();
    let all = NAMES
        .iter()
        .flat_map(|name| folders.iter().map(move |at| at.join(name)));
    let browser = all.into_iter().find(|path| path.is_file());
    let client = Path::new(env!("CARGO_MANIFEST_DIR")).join("../web/dist/index.html");
    let missing = match &browser {
        _ if !client.is_file() => "the web client: run `trunk build` in crates/web",
        None => "Chrome, Chromium or Edge",
        Some(_) => return browser,
    };
    assert!(
        std::env::var_os(REQUIRED).is_none(),
        "{REQUIRED} is set, and this is missing: {missing}"
    );
    eprintln!("skipped, this is missing: {missing}");
    None
}

#[cfg(unix)]
fn folders() -> Vec<PathBuf> {
    let paths = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&paths).collect()
}

#[cfg(windows)]
fn folders() -> Vec<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(|name| std::env::var_os(name).map(PathBuf::from))
        .collect()
}

impl Chrome {
    /// How the web client calls it.
    pub const NAME: &str = if cfg!(windows) { "Edge" } else { "Chrome" };

    pub async fn start() -> Option<Self> {
        Self::start_with(&[]).await
    }

    /// With more switches, such as those of a microphone that is made up.
    pub async fn start_with(switches: &[String]) -> Option<Self> {
        let program = program()?;
        let profile = tempfile::tempdir().unwrap();
        let mut command = Command::new(program);
        command
            .args([
                "--headless=new",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--disable-gpu",
                // Containers, where these tests run too, give it no sandbox of its own.
                "--no-sandbox",
                "--window-size=1400,900",
            ])
            .args(switches)
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .arg("about:blank")
            .env("HOME", profile.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = command.spawn().unwrap();
        let told = profile.path().join("DevToolsActivePort");
        let port = eventually("the browser to start", || {
            let text = std::fs::read_to_string(&told).ok()?;
            let (port, path) = text.split_once('\n')?;
            path.starts_with('/')
                .then(|| (port.to_owned(), path.trim().to_owned()))
        });
        let (port, path) = port.await;
        let address = format!("127.0.0.1:{port}");
        Some(Self {
            child,
            profile,
            address,
            path,
        })
    }

    async fn dial(&self, path: &str) -> Page {
        let url = format!("ws://{}{path}", self.address);
        let (socket, _) = connect_async(url).await.unwrap();
        Page {
            socket,
            last: 0,
            errors: Vec::new(),
        }
    }

    /// A new tab.
    pub async fn open(&self, url: &str) -> Page {
        let mut browser = self.dial(&self.path).await;
        let made = browser.ask("Target.createTarget", json!({"url": "about:blank"}));
        let tab = made.await["targetId"].as_str().unwrap().to_owned();
        let mut page = self.dial(&format!("/devtools/page/{tab}")).await;
        for domain in ["Runtime.enable", "Page.enable", "DOM.enable", "Log.enable"] {
            page.ask(domain, json!({})).await;
        }
        let helpers = json!({"source": HELPERS});
        page.ask("Page.addScriptToEvaluateOnNewDocument", helpers)
            .await;
        page.go(url).await;
        page
    }

    /// Where a test may put files for an upload.
    pub fn folder(&self) -> &Path {
        self.profile.path()
    }
}

pub struct Page {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    last: u64,
    /// What the program of the page did not expect.
    errors: Vec<String>,
}

impl Page {
    async fn ask(&mut self, method: &str, params: Value) -> Value {
        self.last += 1;
        let ask = json!({"id": self.last, "method": method, "params": params});
        let text = Message::text(ask.to_string());
        self.socket.send(text).await.unwrap();
        loop {
            let next = timeout(PATIENCE, self.socket.next()).await;
            let next = next.unwrap_or_else(|_| panic!("the browser does not answer {method}"));
            let Message::Text(text) = next.unwrap().unwrap() else {
                continue;
            };
            let said: Value = serde_json::from_str(&text).unwrap();
            if said["method"] == "Runtime.exceptionThrown" {
                let details = &said["params"]["exceptionDetails"];
                self.errors.push(details.to_string());
            }
            if said["id"] == self.last {
                assert!(said["error"].is_null(), "{method}: {said}");
                return said["result"].clone();
            }
        }
    }

    pub async fn go(&mut self, url: &str) {
        self.ask("Page.navigate", json!({ "url": url })).await;
    }

    /// The value of an expression, awaited. `null` while the page is being replaced.
    pub async fn eval(&mut self, script: &str) -> Value {
        let params = json!({"expression": script, "returnByValue": true, "awaitPromise": true, "userGesture": true});
        let answer = self.ask("Runtime.evaluate", params).await;
        answer["result"]["value"].clone()
    }

    pub async fn text(&mut self) -> String {
        let text = self.eval("document.body?.innerText ?? ''").await;
        text.as_str().unwrap_or_default().to_owned()
    }

    /// Waits until a script gives something else than null, false or nothing.
    pub async fn until(&mut self, what: &str, script: &str) -> Value {
        let started = tokio::time::Instant::now();
        loop {
            let value = self.eval(script).await;
            let is_there = !matches!(value, Value::Null | Value::Bool(false));
            if is_there {
                return value;
            }
            if started.elapsed() > PAGE_PATIENCE {
                self.picture("failed").await;
                let (text, errors) = (self.text().await, &self.errors);
                panic!("never came: {what}\nerrors: {errors:?}\nthe page says:\n{text}");
            }
            tokio::time::sleep(LOOK).await;
        }
    }

    pub async fn sees(&mut self, text: &str) {
        let script = format!("document.body?.innerText.includes({})", json!(text));
        self.until(&format!("{text:?}"), &script).await;
    }

    pub async fn loses(&mut self, text: &str) {
        let script = format!(
            "document.body && !document.body.innerText.includes({})",
            json!(text)
        );
        self.until(&format!("the end of {text:?}"), &script).await;
    }

    /// Presses what is called this, once it is there and takes a press. A button that only says
    /// it is off, to keep telling why, would swallow it.
    pub async fn press(&mut self, name: &str) {
        let script = format!(
            "(() => {{ const e = named({}); if (!e || e.disabled || e.ariaDisabled === 'true') return false; e.click(); return true }})()",
            json!(name)
        );
        self.until(&format!("the button {name:?}"), &script).await;
    }

    /// Types in the field that a selector finds, as a keyboard does.
    pub async fn type_in(&mut self, selector: &str, text: &str) {
        let script = format!(
            "(() => {{ const e = document.querySelector({}); if (!e || e.disabled) return false; e.focus(); return document.activeElement === e }})()",
            json!(selector)
        );
        self.until(&format!("the field {selector:?}"), &script)
            .await;
        self.ask("Input.insertText", json!({ "text": text })).await;
    }

    pub async fn enter(&mut self) {
        let key = |kind: &str| json!({"type": kind, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "text": "\r"});
        self.ask("Input.dispatchKeyEvent", key("keyDown")).await;
        self.ask("Input.dispatchKeyEvent", key("keyUp")).await;
    }

    /// Types key by key into what has the focus, as a person does.
    pub async fn keys(&mut self, text: &str) {
        for typed in text.chars() {
            let typed = typed.to_string();
            let key = |kind: &str| json!({"type": kind, "key": typed, "text": typed});
            self.ask("Input.dispatchKeyEvent", key("keyDown")).await;
            self.ask("Input.dispatchKeyEvent", key("keyUp")).await;
        }
    }

    /// Enter with Shift held: a new line.
    pub async fn shift_enter(&mut self) {
        let key = |kind: &str| json!({"type": kind, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "text": "\r", "modifiers": 8});
        self.ask("Input.dispatchKeyEvent", key("keyDown")).await;
        self.ask("Input.dispatchKeyEvent", key("keyUp")).await;
    }

    /// What an input method is composing, and then what it writes.
    pub async fn compose(&mut self, steps: &[&str], written: &str) {
        for step in steps {
            let length = step.encode_utf16().count();
            let shown = json!({"text": step, "selectionStart": length, "selectionEnd": length});
            self.ask("Input.imeSetComposition", shown).await;
        }
        self.ask("Input.insertText", json!({ "text": written }))
            .await;
    }

    /// The figures of the DevTools protocol, by name.
    pub async fn metric(&mut self, name: &str) -> f64 {
        self.ask("Performance.enable", json!({})).await;
        let all = self.ask("Performance.getMetrics", json!({})).await;
        let all = all["metrics"].as_array().cloned().unwrap_or_default();
        let found = all.iter().find(|metric| metric["name"] == name);
        found.and_then(|metric| metric["value"].as_f64()).unwrap()
    }

    /// Presses a place of the window with the mouse.
    pub async fn click(&mut self, x: f64, y: f64) {
        for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
            let mouse = json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1});
            self.ask("Input.dispatchMouseEvent", mouse).await;
        }
    }

    /// Turns the wheel over a point, down when `down` is positive.
    pub async fn wheel(&mut self, x: f64, y: f64, down: f64) {
        let mouse = json!({"type": "mouseWheel", "x": x, "y": y, "deltaX": 0, "deltaY": down});
        self.ask("Input.dispatchMouseEvent", mouse).await;
    }

    /// Presses a key that types nothing, with Ctrl and Alt or without.
    pub async fn key(&mut self, name: &str, code: &str, number: u32, ctrl: bool, alt: bool) {
        let held = u8::from(alt) + 2 * u8::from(ctrl);
        let key = |kind: &str| json!({"type": kind, "key": name, "code": code, "windowsVirtualKeyCode": number, "modifiers": held});
        self.ask("Input.dispatchKeyEvent", key("rawKeyDown")).await;
        self.ask("Input.dispatchKeyEvent", key("keyUp")).await;
    }

    /// Chooses a file in the field that a selector finds.
    pub async fn choose(&mut self, selector: &str, file: &Path) {
        let script = format!("!!document.querySelector({})", json!(selector));
        self.until(&format!("the field {selector:?}"), &script)
            .await;
        let document = self.ask("DOM.getDocument", json!({})).await;
        let root = &document["root"]["nodeId"];
        let found = json!({"nodeId": root, "selector": selector});
        let node = self.ask("DOM.querySelector", found).await["nodeId"].clone();
        let files = json!({"nodeId": node, "files": [file]});
        self.ask("DOM.setFileInputFiles", files).await;
    }

    pub async fn path(&mut self) -> String {
        let path = self.eval("location.pathname + location.hash").await;
        path.as_str().unwrap_or_default().to_owned()
    }

    /// Fails when the program of the page did.
    pub fn check(&self) {
        assert!(self.errors.is_empty(), "{:?}", self.errors);
    }

    /// Keeps a picture where a person asks for it, to see what a test sees.
    pub async fn picture(&mut self, name: &str) {
        let Some(folder) = std::env::var_os("RUSTYCREW_BROWSER_PICTURES") else {
            return;
        };
        std::fs::create_dir_all(&folder).unwrap();
        let folder = Path::new(&folder);
        self.capture(&folder.join(format!("{name}.png"))).await;
        let dark = json!([{"name": "prefers-color-scheme", "value": "dark"}]);
        self.ask("Emulation.setEmulatedMedia", json!({ "features": dark }))
            .await;
        self.capture(&folder.join(format!("{name}-dark.png"))).await;
        self.ask("Emulation.setEmulatedMedia", json!({ "features": [] }))
            .await;
    }

    /// The same on a phone. The change of size closes menus.
    pub async fn picture_everywhere(&mut self, name: &str) {
        self.picture(name).await;
        let Some(folder) = std::env::var_os("RUSTYCREW_BROWSER_PICTURES") else {
            return;
        };
        let folder = Path::new(&folder);
        self.as_phone(true).await;
        self.capture(&folder.join(format!("{name}-phone.png")))
            .await;
        self.as_phone(false).await;
    }

    /// Gives the window the size of a phone, or its own again.
    pub async fn as_phone(&mut self, is_phone: bool) {
        let phone = json!({"width": 390, "height": 844, "deviceScaleFactor": 2, "mobile": true});
        let (method, size) = match is_phone {
            true => ("Emulation.setDeviceMetricsOverride", phone),
            false => ("Emulation.clearDeviceMetricsOverride", json!({})),
        };
        self.ask(method, size).await;
    }

    async fn capture(&mut self, file: &Path) {
        use base64::{Engine, engine::general_purpose::STANDARD};
        // What fades in or slides is at its place by then.
        tokio::time::sleep(Duration::from_millis(400)).await;
        let taken = self.ask("Page.captureScreenshot", json!({})).await;
        let bytes = STANDARD.decode(taken["data"].as_str().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }
}
