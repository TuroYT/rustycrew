//! Addresses: pure parsing and formatting, and the browser history behind them.
//!
//! The path says which screen is open, the query which panel tab is.

use leptos::prelude::*;
use rustycrew_proto::{ProjectId, ThreadId};
use serde::{Deserialize, Serialize};
use wasm_bindgen::{JsCast, JsValue};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    /// `/`, or `/?project={id}` with that project preselected.
    New {
        project: Option<ProjectId>,
    },
    /// `/t/{id}`
    Thread(ThreadId),
    /// `/settings/{section}`
    Settings(Section),
    /// `/usage`
    Usage,
    /// `/schedules`
    Schedules,
    NotFound,
}

/// Names a fixed set of values in addresses and on screen.
macro_rules! named {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $slug:literal, $label:literal;)+ }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($(#[$vdoc])* $variant),+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];
            pub fn slug(self) -> &'static str {
                match self { $(Self::$variant => $slug),+ }
            }
            pub fn label(self) -> &'static str {
                match self { $(Self::$variant => $label),+ }
            }
            pub fn from_slug(slug: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|value| value.slug() == slug)
            }
        }
    };
}

named! {
    /// A page of the settings.
    Section {
        General = "general", "General";
        Appearance = "appearance", "Appearance";
        Agents = "agents", "Agents";
        Git = "git", "Git";
        Keyboard = "keyboard", "Keyboard";
        Devices = "devices", "Devices";
        Archive = "archive", "Archive";
        About = "about", "About";
    }
}

named! {
    /// A tab of the right panel.
    PanelTab {
        Diff = "diff", "Changes";
        Files = "files", "Files";
        Git = "git", "Git";
        Terminal = "terminal", "Terminal";
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub route: Route,
    pub panel: Option<PanelTab>,
    /// Keeps the debug-only demo mode across navigation.
    pub demo: bool,
}

impl Address {
    pub fn parse(path: &str, query: &str) -> Self {
        let query = parse_query(query);
        let get = |name: &str| {
            query
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let segments: Vec<String> = path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(decode)
            .collect();
        let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
        let route = match segments[..] {
            [] => Route::New {
                project: get("project")
                    .filter(|id| !id.is_empty())
                    .map(ProjectId::from),
            },
            ["t", id] => Route::Thread(id.into()),
            ["settings"] => Route::Settings(Section::General),
            ["settings", slug] => Section::from_slug(slug).map_or(Route::NotFound, Route::Settings),
            ["usage"] => Route::Usage,
            ["schedules"] => Route::Schedules,
            _ => Route::NotFound,
        };
        Self {
            route,
            panel: get("panel").and_then(PanelTab::from_slug),
            demo: get("demo") == Some("1"),
        }
    }

    pub fn href(&self) -> String {
        let (path, project) = match &self.route {
            Route::New { project } => ("/".to_owned(), project.as_ref()),
            Route::Thread(id) => (format!("/t/{}", encode(id.as_str())), None),
            Route::Settings(section) => (format!("/settings/{}", section.slug()), None),
            Route::Usage => ("/usage".to_owned(), None),
            Route::Schedules => ("/schedules".to_owned(), None),
            Route::NotFound => ("/not-found".to_owned(), None),
        };
        let mut pairs = Vec::new();
        if let Some(project) = project {
            pairs.push(format!("project={}", encode(project.as_str())));
        }
        if let Some(panel) = self.panel {
            pairs.push(format!("panel={}", panel.slug()));
        }
        if self.demo {
            pairs.push("demo=1".to_owned());
        }
        if pairs.is_empty() {
            path
        } else {
            format!("{path}?{}", pairs.join("&"))
        }
    }
}

fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .trim_start_matches('?')
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let plain = |text: &str| decode(&text.replace('+', " "));
            (plain(key), plain(value))
        })
        .collect()
}

/// Percent-encodes everything but unreserved characters.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Reverses [`encode`]. Malformed escapes are kept as they are.
pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = (bytes[at] == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(escaped.unwrap_or(bytes[at]));
        at += if escaped.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Takes the pairing code out of a fragment such as `#pair=ABCD-1234`.
pub fn pairing_code(fragment: &str) -> Option<String> {
    parse_query(fragment.trim_start_matches('#'))
        .into_iter()
        .find(|(key, code)| key == "pair" && !code.trim().is_empty())
        .map(|(_, code)| code.trim().to_owned())
}

/// The open address. Reading `route` or `panel` in a view tracks only that part.
#[derive(Clone, Copy)]
pub struct Router {
    address: RwSignal<Address>,
    pub route: Memo<Route>,
    pub panel: Memo<Option<PanelTab>>,
}

impl Router {
    /// Reads the window's address and follows the back and forward buttons.
    pub fn start() -> Self {
        let address = RwSignal::new(current());
        window_event_listener(leptos::ev::popstate, move |_| address.set(current()));
        Self {
            address,
            route: Memo::new(move |_| address.with(|a| a.route.clone())),
            panel: Memo::new(move |_| address.with(|a| a.panel)),
        }
    }

    pub fn is_demo(&self) -> bool {
        self.address.with_untracked(|a| a.demo)
    }

    /// The open thread, if a thread is open.
    pub fn thread(&self) -> Option<ThreadId> {
        self.route.with(|route| match route {
            Route::Thread(id) => Some(id.clone()),
            _ => None,
        })
    }

    /// Same as [`Router::thread`], without tracking it.
    pub fn thread_untracked(&self) -> Option<ThreadId> {
        untrack(|| self.thread())
    }

    /// The link to a screen. The panel stays open from one thread to another.
    pub fn href(&self, route: Route) -> String {
        self.address_of(route).href()
    }

    fn address_of(&self, route: Route) -> Address {
        self.address.with_untracked(|now| Address {
            panel: now
                .panel
                .filter(|_| matches!((&now.route, &route), (Route::Thread(_), Route::Thread(_)))),
            demo: now.demo,
            route,
        })
    }

    /// Opens a screen as a new history entry.
    pub fn go(&self, route: Route) {
        self.push(self.address_of(route));
    }

    /// Opens a screen in place of the current one, which Back then skips.
    pub fn replace(&self, route: Route) {
        self.write(self.address_of(route), true);
    }

    /// Opens, switches or closes (`None`) the right panel. No history entry is
    /// added: Back leaves the thread and does not replay every tab.
    pub fn set_panel(&self, panel: Option<PanelTab>) {
        let mut address = self.address.get_untracked();
        address.panel = panel;
        self.write(address, true);
    }

    /// Follows a link of this app, given as a path with its query.
    pub fn follow(&self, path: &str, query: &str) {
        let mut address = Address::parse(path, query);
        address.demo |= self.is_demo();
        self.push(address);
    }

    fn push(&self, address: Address) {
        self.write(address, false);
    }

    fn write(&self, address: Address, replace: bool) {
        if self.address.with_untracked(|now| *now == address) {
            return;
        }
        let href = Some(address.href());
        if let Ok(history) = window().history() {
            // Browsers throttle runaway navigation by throwing; the screen still changes.
            let _ = if replace {
                history.replace_state_with_url(&JsValue::NULL, "", href.as_deref())
            } else {
                history.push_state_with_url(&JsValue::NULL, "", href.as_deref())
            };
        }
        self.address.set(address);
    }

    /// Makes plain `<a href="/…">` elements navigate without loading the page again.
    pub fn intercept_links(self) {
        window_event_listener(leptos::ev::click, move |event| {
            let modified =
                event.ctrl_key() || event.meta_key() || event.shift_key() || event.alt_key();
            if event.default_prevented() || event.button() != 0 || modified {
                return;
            }
            let Some(link) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
                .and_then(|element| element.closest("a[href]").ok().flatten())
                .and_then(|element| element.dyn_into::<web_sys::HtmlAnchorElement>().ok())
            else {
                return;
            };
            let own = link.origin() == location().origin().unwrap_or_default();
            let elsewhere = link.has_attribute("target") || link.has_attribute("download");
            if !own || elsewhere || link.pathname().starts_with("/api/") {
                return;
            }
            event.prevent_default();
            self.follow(&link.pathname(), &link.search());
        });
    }
}

fn current() -> Address {
    let location = location();
    Address::parse(
        &location.pathname().unwrap_or_default(),
        &location.search().unwrap_or_default(),
    )
}

/// Reads the pairing code of the address and removes it from the bar and the history.
pub fn take_pairing_code() -> Option<String> {
    let code = pairing_code(&location().hash().ok()?)?;
    if let Ok(history) = window().history() {
        let clean = current().href();
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&clean));
    }
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(address: &str) -> Address {
        let (path, query) = address.split_once('?').unwrap_or((address, ""));
        Address::parse(path, query)
    }

    #[test]
    fn addresses_round_trip() {
        for address in [
            "/",
            "/?project=p1",
            "/t/abc?panel=diff",
            "/t/a%2Fb%20%C3%A9",
            "/settings/keyboard",
            "/usage?demo=1",
            "/schedules",
        ] {
            assert_eq!(parse(address).href(), address);
        }
    }

    #[test]
    fn unknown_addresses_are_not_found_and_unknown_tabs_closed() {
        for address in ["/nope", "/t", "/t/a/b", "/settings/nope", "/usage/x"] {
            assert_eq!(parse(address).route, Route::NotFound, "{address}");
        }
        assert_eq!(parse("/t/a?panel=nope").panel, None);
        assert_eq!(parse("/t/a/").route, Route::Thread("a".into()));
        assert_eq!(parse("/settings").route, Route::Settings(Section::General));
        assert_eq!(parse("/?project=").route, Route::New { project: None });
    }

    #[test]
    fn decoding_survives_malformed_escapes() {
        assert_eq!(decode("%C3%A9"), "é");
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%4"), "%4");
        assert_eq!(decode("%zz%+1"), "%zz%+1");
        assert_eq!(decode("é%é"), "é%é");
        assert_eq!(decode("%FF"), "\u{fffd}");
        assert_eq!(decode(""), "");
    }

    #[test]
    fn pairing_codes_come_from_the_fragment_only_when_present() {
        assert_eq!(pairing_code("#pair=AB-12").as_deref(), Some("AB-12"));
        assert_eq!(pairing_code("#a=1&pair=%20x%20").as_deref(), Some("x"));
        for none in ["", "#", "#pair", "#pair=", "#pair=%20", "#repair=x"] {
            assert_eq!(pairing_code(none), None, "{none}");
        }
    }
}
