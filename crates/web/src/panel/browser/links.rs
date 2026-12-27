//! Links to servers of the machine, which open in the panel: elsewhere they may lead nowhere.

use super::{Page, tab};
use crate::app::App;
use crate::panel::Surface;
use crate::prefs::LocalLinks;
use crate::router::Route;
use leptos::prelude::*;
use rustycrew_proto::rpc::BrowserGo;
use rustycrew_proto::{BrowserMove, BrowserTabId};
use wasm_bindgen::JsCast;

/// Whether an address is one of the machine that it is read on.
pub fn is_local(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Not the name of somebody at a host.
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let host = match host.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or("", |(host, _)| host),
        None => host.split(':').next().unwrap_or_default(),
    };
    let host = host.to_ascii_lowercase();
    let is_v4 = || {
        let parts: Vec<&str> = host.split('.').collect();
        parts.len() == 4 && parts[0] == "127" && parts.iter().all(|part| part.parse::<u8>().is_ok())
    };
    matches!(host.as_str(), "localhost" | "0.0.0.0" | "::1")
        || host.ends_with(".localhost")
        || is_v4()
}

/// Whether this address opens in the panel now.
fn goes_to_panel(app: App, url: &str) -> bool {
    is_local(url)
        && app.prefs.with_untracked(|prefs| prefs.local_links) == LocalLinks::Panel
        && matches!(app.router.route.get_untracked(), Route::Thread(_))
        && untrack(|| app.shell.full_access())
}

/// Opens a link as the person chose: in the panel, or in the browser around this page.
pub fn open_link(app: App, url: &str) {
    if goes_to_panel(app, url) {
        show(app, url);
    } else {
        outside(url);
    }
}

/// Opens an address in the browser around this page.
pub(super) fn outside(url: &str) {
    let _ = window().open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer");
}

/// Goes to the page that has this address already, to an empty one, or opens another.
fn show(app: App, url: &str) {
    let Some((_, ids)) = untrack(|| super::pages(app)) else {
        return;
    };
    let find = |is: &dyn Fn(&rustycrew_proto::BrowserTab) -> bool| -> Option<BrowserTabId> {
        ids.iter()
            .find(|id| untrack(|| tab(app, id)).is_some_and(|tab| is(&tab)))
            .cloned()
    };
    if let Some(id) = find(&|tab| tab.url.trim_end_matches('/') == url.trim_end_matches('/')) {
        crate::panel::open(app, Surface::Browser(id));
    } else if let Some(id) = find(&rustycrew_proto::BrowserTab::is_blank) {
        crate::panel::open(app, Surface::Browser(id.clone()));
        let to = BrowserMove::To { text: url.into() };
        app.run(BrowserGo { id, to });
    } else {
        super::open(app, Some(url.to_owned()));
    }
}

/// Takes the presses on links to this machine, for as long as the page lives. With a key held
/// they do what they do everywhere.
pub fn follow(app: App) {
    window_event_listener(leptos::ev::click, move |event| {
        let modified = event.ctrl_key() || event.meta_key() || event.shift_key() || event.alt_key();
        if event.default_prevented() || event.button() != 0 || modified {
            return;
        }
        let link = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .and_then(|element| element.closest("a[href]").ok().flatten())
            .and_then(|element| element.dyn_into::<web_sys::HtmlAnchorElement>().ok());
        let Some(link) = link else { return };
        // Screens of this app are not pages to show in it.
        let own = link.origin() == location().origin().unwrap_or_default();
        if !own && !link.has_attribute("download") && goes_to_panel(app, &link.href()) {
            event.prevent_default();
            show(app, &link.href());
        }
    });
}

impl Page {
    pub(super) fn open_outside(self) {
        let url = self.now(|tab| tab.url.clone());
        outside(&url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_of_this_machine_are_told_from_others() {
        for url in [
            "http://localhost:5173/",
            "http://localhost",
            "HTTPS://LocalHost/a?b",
            "http://app.localhost:3000",
            "http://127.0.0.1:8080/x",
            "http://127.8.9.1",
            "http://[::1]:5173/",
            "http://0.0.0.0:8000",
            "http://me@localhost:1",
        ] {
            assert!(is_local(url), "{url}");
        }
        for url in [
            "",
            "localhost:5173",
            "ftp://localhost",
            "file:///etc/passwd",
            "https://example.com/localhost",
            "http://localhost.example.com",
            "http://localhost@example.com",
            "http://127.evil.com",
            "http://127.0.0.1.example.com",
            "http://192.168.1.2:3000",
            "http://notlocalhost",
            "http://[::1",
        ] {
            assert!(!is_local(url), "{url}");
        }
    }
}
