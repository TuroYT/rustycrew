//! The web view: which pages it shows, and what they may do.

#[cfg(target_os = "linux")]
use crate::drop::{self, Dropped};
#[cfg(windows)]
use crate::message::Choice;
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
use rustycrew_i18n::t;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tao::{
    event_loop::EventLoopProxy,
    window::{Theme, Window},
};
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
    /// The path to come back to when the server works again.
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
                #[cfg(not(target_os = "macos"))]
                let proxy = proxy.clone();
                move |url| {
                    let place = links::place(&url, shown.site().as_deref());
                    match place {
                        Place::Outside => links::open(&url),
                        // On macOS the web view downloads such a link by itself.
                        #[cfg(not(target_os = "macos"))]
                        Place::Download => {
                            let _ = proxy.send_event(Event::Download(url));
                        }
                        _ => {}
                    }
                    // The web view makes a download of a link to a file by itself.
                    matches!(place, Place::Here | Place::Made)
                }
            })
            .with_new_window_req_handler({
                let (shown, proxy) = (shown.clone(), proxy.clone());
                move |url, _| {
                    match links::place(&url, shown.site().as_deref()) {
                        Place::Outside => links::open(&url),
                        Place::Download => {
                            let _ = proxy.send_event(Event::Download(url));
                        }
                        Place::Here | Place::Made | Place::Nowhere => {}
                    }
                    NewWindowResponse::Deny
                }
            })
            .with_permission_handler(permission)
            .with_download_started_handler({
                let shown = shown.clone();
                move |url, path| {
                    let place = links::place(&url, shown.site().as_deref());
                    let ours = matches!(place, Place::Download | Place::Made);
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
        #[cfg(windows)]
        {
            use wry::WebViewBuilderExtWindows;
            // Those of `page.js` are the only ones, as on the other systems.
            builder = builder.with_browser_accelerator_keys(false);
        }
        // Before the first start nobody told: the colours of `local.css`, not white.
        let (red, green, blue) = remembered.background.unwrap_or(match window.theme() {
            Theme::Dark => (0x18, 0x1b, 0x1f),
            _ => (0xff, 0xff, 0xff),
        });
        builder = builder.with_background_color((red, green, blue, u8::MAX));
        let web = build(builder, window).context(t!(
            "cannot show web pages",
            "impossible d’afficher des pages web"
        ))?;
        #[cfg(target_os = "linux")]
        linux::prepare(&web, &shown, proxy);
        #[cfg(windows)]
        crate::windows::watch(&web, {
            let proxy = proxy.clone();
            move |stopped| {
                let _ = proxy.send_event(Event::PageStopped(stopped));
            }
        })?;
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
        let current = self.web.url().unwrap_or_default();
        let (before, left) = {
            let mut shown = self.shown.get();
            let before = shown.site.replace(site.url.clone());
            (before, shown.left.take())
        };
        if links::within(&current, &site.url).is_some() {
            self.web.reload()?;
            return Ok(());
        }
        // Another server for the same data may have another port, but has the same threads.
        let here = path_on(&current, &before).or(left);
        let path = here.unwrap_or_else(|| "/".into());
        self.web.load_url(&format!("{}{path}", site.url))?;
        Ok(())
    }

    pub fn fail(&self, reason: String) {
        let current = self.web.url().unwrap_or_default();
        {
            let mut shown = self.shown.get();
            shown.failure = Failure { reason };
            if let Some(path) = path_on(&current, &shown.site) {
                shown.left = Some(path);
            }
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

    #[cfg(not(target_os = "linux"))]
    pub fn download(&self, url: &str) {
        // Goes on in the handlers above, under the name that the server gives.
        self.run(&format!(
            r#"Object.assign(document.createElement("a"), {{ href: {}, download: "" }}).click();"#,
            serde_json::json!(url)
        ));
    }

    #[cfg(target_os = "linux")]
    pub fn download(&self, url: &str) {
        use webkit2gtk::WebViewExt;
        use wry::WebViewExtUnix;
        // Goes on in the handlers above.
        let _ = self.web.webview().download_uri(url);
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
            // not translated: a script
            "window.Notification?.requestPermission().then(\
             () => new Notification({title}, {{ body: {body} }}));"
        ));
    }

    fn run(&self, script: &str) {
        if let Err(error) = self.web.evaluate_script(script) {
            tracing::warn!("could not run a script: {error}");
        }
    }

    /// What shows until a page has drawn itself.
    pub fn paint_behind(&self, colour: (u8, u8, u8, u8)) {
        if let Err(error) = self.web.set_background_color(colour) {
            tracing::warn!("could not colour the window: {error}");
        }
    }

    /// For the menus and the scroll bars that the web view draws itself.
    #[cfg(windows)]
    pub fn set_theme(&self, choice: Choice) {
        use wry::{Theme, WebViewExtWindows};
        let theme = match choice {
            Choice::System => Theme::Auto,
            Choice::Light => Theme::Light,
            Choice::Dark => Theme::Dark,
        };
        if let Err(error) = self.web.set_theme(theme) {
            tracing::warn!("could not change the look of the web view: {error}");
        }
    }

    /// Takes the place of a web view that is of no use any more.
    #[cfg(windows)]
    pub fn replace(&mut self, new: Self, window: &Window) -> anyhow::Result<()> {
        use tao::platform::windows::WindowExtWindows;
        use wry::WebViewExtWindows;
        let _ = self.web.set_visible(false);
        *self = new;
        // The old one has just stopped following the size of the window, which counts for
        // both. This makes the new one follow it.
        Ok(self.web.reparent(window.hwnd())?)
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

fn path_on(url: &str, site: &Option<String>) -> Option<String> {
    links::within(url, site.as_deref()?).map(str::to_owned)
}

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

fn permission(kind: PermissionKind) -> PermissionResponse {
    match kind {
        // Reading the clipboard is for the terminal. Only Windows has a kind for it, and one
        // for the second file that is saved in a row. The microphone is for dictation, which
        // only asks once its button is pressed.
        PermissionKind::Microphone
        | PermissionKind::Notifications
        | PermissionKind::ClipboardRead
        | PermissionKind::AutomaticDownloads
        | PermissionKind::Other => PermissionResponse::Allow,
        _ => PermissionResponse::Deny,
    }
}

#[cfg(target_os = "linux")]
fn build(builder: wry::WebViewBuilder, window: &Window) -> anyhow::Result<WebView> {
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilderExtUnix;
    let container = window
        .default_vbox()
        .context(t!("the window is empty", "la fenêtre est vide"))?;
    Ok(builder.build_gtk(container)?)
}

#[cfg(not(target_os = "linux"))]
fn build(builder: wry::WebViewBuilder, window: &Window) -> anyhow::Result<WebView> {
    Ok(builder.build(window)?)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use webkit2gtk::{SecurityOrigin, SettingsExt, WebContextExt, WebViewExt};
    use wry::WebViewExtUnix;

    /// Before the first page: a page learns what it may do when its process starts.
    pub(super) fn prepare(web: &WebView, shown: &Shared, proxy: &EventLoopProxy<Event>) {
        let web = web.webview();
        let follows = web
            .settings()
            .is_some_and(|all| crate::pace::follow_screen(&all));
        tracing::info!(follows, "pace of the screen");
        if let Some(settings) = web.settings() {
            // Without it the page has no microphone to ask for, which dictation needs.
            settings.set_enable_media_stream(true);
        }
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
}
