//! The web view: which pages it shows, and what they may do.

#[cfg(target_os = "linux")]
use crate::drop::{self, Dropped};
use crate::{
    app::Event,
    folder::Folder,
    links::{self, Place},
    local::{self, Failure},
    message::{self, Message},
    site::Site,
    window::Remembered,
};
use anyhow::Context;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tao::{event_loop::EventLoopProxy, window::Window};
use wry::{NewWindowResponse, PermissionKind, PermissionResponse, WebContext, WebView};

/// What a page says about changes that leaving would lose, as if it was being left.
const HAS_UNSAVED: &str = r#"!dispatchEvent(new Event("beforeunload", { cancelable: true }))"#;
/// The web client follows the history like a click on one of its links.
const OPEN_SETTINGS: &str = r#"history.pushState(null, "", "/settings/general");
dispatchEvent(new PopStateEvent("popstate"));"#;

/// What the handlers of the web view need to know.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Shown>>);

impl Shared {
    fn get(&self) -> MutexGuard<'_, Shown> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn site(&self) -> Option<String> {
        self.get().site.clone()
    }
}

#[derive(Default)]
struct Shown {
    /// Origin of the server, once there is one.
    site: Option<String>,
    failure: Failure,
    /// The address to come back to when the server works again.
    left: Option<String>,
}

pub struct View {
    // Dropped before the context it lives in.
    web: WebView,
    _context: WebContext,
    shown: Shared,
}

impl View {
    pub fn new(
        window: &Window,
        folder: &Folder,
        remembered: &Remembered,
        proxy: &EventLoopProxy<Event>,
    ) -> anyhow::Result<Self> {
        let shown = Shared::default();
        let mut context = WebContext::new(Some(folder.path("webview")));
        let mut builder = wry::WebViewBuilder::new_with_web_context(&mut context)
            .with_custom_protocol(local::SCHEME.into(), {
                let (shown, logs) = (shown.clone(), folder.logs());
                move |_, request| local::serve(request.uri().path(), &shown.get().failure, &logs)
            })
            .with_initialization_script_for_main_only(include_str!("page.js"), true)
            .with_ipc_handler({
                let (shown, proxy) = (shown.clone(), proxy.clone());
                move |request| {
                    let from = request.uri().to_string();
                    if let Some(message) = accept(&from, request.body(), &shown.site()) {
                        let _ = proxy.send_event(Event::Page(message));
                    }
                }
            })
            .with_navigation_handler({
                let shown = shown.clone();
                move |url| {
                    let place = links::place(&url, shown.site().as_deref());
                    if place == Place::Outside {
                        links::open(&url);
                    }
                    place == Place::Here
                }
            })
            .with_new_window_req_handler({
                let shown = shown.clone();
                move |url, _| {
                    if links::place(&url, shown.site().as_deref()) == Place::Outside {
                        links::open(&url);
                    }
                    NewWindowResponse::Deny
                }
            })
            .with_permission_handler(permission)
            .with_download_started_handler({
                let shown = shown.clone();
                move |url, path| {
                    let ours = is_download(&url, &shown.site());
                    if let Some(folder) = path.parent().filter(|_| ours) {
                        let _ = std::fs::create_dir_all(folder);
                    }
                    ours
                }
            })
            .with_download_completed_handler({
                let proxy = proxy.clone();
                move |_, path, done| {
                    let name = path.and_then(|path| Some(path.file_name()?.display().to_string()));
                    let _ = proxy.send_event(Event::Downloaded { name, done });
                }
            })
            .with_clipboard(true)
            .with_devtools(cfg!(debug_assertions));
        #[cfg(target_os = "linux")]
        {
            let proxy = proxy.clone();
            builder = builder.with_drag_drop_handler(move |event| {
                if let Some(drag) = drop::follow(event) {
                    let _ = proxy.send_event(Event::Dragged(drag));
                }
                // The web view goes on with what the page itself drags.
                false
            });
        }
        if let Some((red, green, blue)) = remembered.background {
            builder = builder.with_background_color((red, green, blue, u8::MAX));
        }
        #[cfg(windows)]
        {
            use wry::WebViewBuilderExtWindows;
            builder = builder.with_browser_accelerator_keys(false);
        }
        let web = build(builder, window).context(ADVICE)?;
        #[cfg(target_os = "linux")]
        linux::prepare(&web, &shown, proxy);
        let view = Self {
            web,
            _context: context,
            shown,
        };
        view.zoom(remembered.zoom);
        view.start();
        Ok(view)
    }

    /// Shows the server, or reloads it if it is already there.
    pub fn show(&self, site: &Site) -> anyhow::Result<()> {
        // Before the address: the first request must carry it.
        self.web.set_cookie(&site.cookie()?)?;
        let left = {
            let mut shown = self.shown.get();
            shown.site = Some(site.url.clone());
            shown.left.take()
        };
        let current = self.web.url().unwrap_or_default();
        if links::within(&current, &site.url).is_some() {
            self.web.reload()?;
            return Ok(());
        }
        let back = left.filter(|url| links::within(url, &site.url).is_some());
        self.web
            .load_url(&back.unwrap_or_else(|| format!("{}/", site.url)))?;
        Ok(())
    }

    pub fn fail(&self, reason: String) {
        let current = self.web.url().ok().filter(|url| !local::is_ours(url));
        {
            let mut shown = self.shown.get();
            shown.failure = Failure { reason };
            shown.left = current.or(shown.left.take());
        }
        self.load(local::FAILED);
    }

    pub fn start(&self) {
        self.load(local::STARTING);
    }

    fn load(&self, url: &str) {
        if let Err(error) = self.web.load_url(url) {
            tracing::error!("could not show {url}: {error}");
        }
    }

    pub fn is_on_site(&self) -> bool {
        let url = self.web.url().unwrap_or_default();
        let site = self.shown.site();
        site.is_some_and(|site| links::within(&url, &site).is_some())
    }

    pub fn open_settings(&self) {
        if self.is_on_site() {
            self.run(OPEN_SETTINGS);
        }
    }

    /// Calls `answer` with whether leaving the page loses something. A page that hangs
    /// never answers.
    pub fn check_unsaved(&self, answer: impl Fn(bool) + Send + 'static) {
        let asked = self
            .web
            .evaluate_script_with_callback(HAS_UNSAVED, move |value| answer(value == "true"));
        if let Err(error) = asked {
            tracing::warn!("could not ask the page about unsaved changes: {error}");
        }
    }

    /// Repeats a drag to the page, with a file if it is a drop.
    #[cfg(target_os = "linux")]
    pub fn drag(&self, step: &str, dropped: Option<&Dropped>) {
        if self.is_on_site() {
            let (step, dropped) = (serde_json::json!(step), serde_json::json!(dropped));
            self.run(&format!("rustycrewDrag({step}, {dropped})"));
        }
    }

    /// A notification of the system, through the one the page has.
    pub fn notify(&self, title: &str, body: &str) {
        let (title, body) = (serde_json::json!(title), serde_json::json!(body));
        self.run(&format!(
            "if (window.Notification) new Notification({title}, {{ body: {body} }});"
        ));
    }

    fn run(&self, script: &str) {
        if let Err(error) = self.web.evaluate_script(script) {
            tracing::warn!("could not run a script: {error}");
        }
    }

    pub fn zoom(&self, factor: f64) {
        if let Err(error) = self.web.zoom(factor) {
            tracing::warn!("could not zoom: {error}");
        }
    }

    pub fn focus(&self) {
        let _ = self.web.focus();
    }

    #[cfg(debug_assertions)]
    pub fn inspect(&self) {
        self.web.open_devtools();
    }
}

const ADVICE: &str = if cfg!(windows) {
    "cannot show web pages, install the WebView2 runtime"
} else {
    "cannot show web pages"
};

/// The message, if the page at `from` may send it.
fn accept(from: &str, body: &str, site: &Option<String>) -> Option<Message> {
    let ours = local::is_ours(from);
    let known = ours
        || site
            .as_deref()
            .is_some_and(|site| links::within(from, site).is_some());
    let message = known.then(|| message::parse(body)).flatten();
    if message.is_none() {
        tracing::warn!("ignored a message of a page");
    }
    message.filter(|message| ours || !message.is_ours_alone())
}

/// Files of the conversations, and what the page made itself.
fn is_download(url: &str, site: &Option<String>) -> bool {
    let Some(site) = site else {
        return false;
    };
    let url = url.strip_prefix("blob:").unwrap_or(url);
    links::within(url, site).is_some() || url.starts_with("data:")
}

fn permission(kind: PermissionKind) -> PermissionResponse {
    match kind {
        // Reading the clipboard, for the terminal, has no kind of its own.
        PermissionKind::Notifications | PermissionKind::Other => PermissionResponse::Allow,
        _ => PermissionResponse::Deny,
    }
}

#[cfg(target_os = "linux")]
fn build(builder: wry::WebViewBuilder, window: &Window) -> anyhow::Result<WebView> {
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilderExtUnix;
    let container = window.default_vbox().context("the window is empty")?;
    Ok(builder.build_gtk(container)?)
}

#[cfg(not(target_os = "linux"))]
fn build(builder: wry::WebViewBuilder, window: &Window) -> anyhow::Result<WebView> {
    Ok(builder.build(window)?)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use webkit2gtk::{SecurityOrigin, WebContextExt, WebViewExt};
    use wry::WebViewExtUnix;

    /// Before the first page: a page learns what it may do when its process starts.
    pub(super) fn prepare(web: &WebView, shown: &Shared, proxy: &EventLoopProxy<Event>) {
        let web = web.webview();
        if let Some(context) = web.context() {
            let shown = shown.clone();
            // The web view forgets the permissions it gave, so each start gives them again.
            context.connect_initialize_notification_permissions(move |context| {
                if let Some(site) = shown.site() {
                    let site = SecurityOrigin::for_uri(&site);
                    context.initialize_notification_permissions(&[&site], &[]);
                }
            });
        }
        let proxy = proxy.clone();
        web.connect_web_process_terminated(move |_, reason| {
            tracing::error!("the page stopped: {reason:?}");
            let _ = proxy.send_event(Event::PageStopped);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_only_send_what_is_theirs() {
        let site = Some("http://127.0.0.1:4577".to_owned());
        let (reload, retry) = (r#"{"type":"reload"}"#, r#"{"type":"retry"}"#);
        let page = "http://127.0.0.1:4577/t/a";
        assert_eq!(accept(page, reload, &site), Some(Message::Reload));
        assert_eq!(accept(page, retry, &site), None);
        assert_eq!(accept(local::FAILED, retry, &site), Some(Message::Retry));
        assert_eq!(accept(local::FAILED, retry, &None), Some(Message::Retry));
        assert_eq!(accept(page, reload, &None), None);
        for stranger in ["http://127.0.0.1:45771/", "https://example.com/", ""] {
            assert_eq!(accept(stranger, reload, &site), None, "{stranger}");
        }
    }

    #[test]
    fn downloads_come_from_our_server_only() {
        let site = Some("http://127.0.0.1:4577".to_owned());
        assert!(is_download(
            "http://127.0.0.1:4577/api/attachments/a",
            &site
        ));
        assert!(is_download("blob:http://127.0.0.1:4577/uuid", &site));
        assert!(is_download("data:text/plain,x", &site));
        assert!(!is_download("https://example.com/a.zip", &site));
        assert!(!is_download("file:///etc/passwd", &site));
        assert!(!is_download("data:text/plain,x", &None));
    }
}
