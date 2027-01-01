//! Addresses: pure parsing and formatting, and the browser history behind them.
//!
//! Settings and usage open over the screen before them, which stays as it was:
//! [`Router::workspace`] still names it.
//!
//! A Connect server shows a machine at `/m/{id}/`. Everything here then happens under that path,
//! its base, which only the address bar and the links of [`Router::href`] carry.

use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{ProjectId, ThreadId};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, JsValue};

/// The client of the site is one file in a folder of a static host, which knows no other
/// address. It keeps the screen in the query, `?at=/t/abc`, so that a reload finds it again.
pub const ONE_PAGE: bool = cfg!(feature = "demo");

/// Where a file next to the page is.
pub fn file(name: &str) -> String {
    match ONE_PAGE {
        true => name.to_owned(),
        false => format!("/{name}"),
    }
}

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
    /// `/pull-requests`
    PullRequests,
    NotFound,
}

impl Route {
    /// Whether it opens over the current screen instead of replacing it.
    pub fn is_modal(&self) -> bool {
        matches!(self, Self::Settings(_) | Self::Usage)
    }
}

/// Names the sections in addresses and on screen.
macro_rules! sections {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $slug:literal, ($label:literal, $fr:literal);)+ }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($(#[$vdoc])* $variant),+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];
            pub fn slug(self) -> &'static str {
                match self { $(Self::$variant => $slug),+ }
            }
            pub fn label(self) -> &'static str {
                match self { $(Self::$variant => t!($label, $fr)),+ }
            }
            pub fn from_slug(slug: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|value| value.slug() == slug)
            }
        }
    };
}

sections! {
    /// A page of the settings, in the order of their navigation.
    Section {
        General = "general", ("General", "Général");
        Appearance = "appearance", ("Appearance", "Apparence");
        Chat = "chat", ("Chat", "Conversation");
        Diffs = "diffs", ("Diffs & pull requests", "Diffs et pull requests");
        Keybindings = "keybindings", ("Keybindings", "Raccourcis clavier");
        Providers = "providers", ("Providers", "Fournisseurs");
        Tools = "tools", ("MCP & skills", "MCP et compétences");
        Threads = "threads", ("Threads", "Fils");
        ScheduledTasks = "scheduled-tasks", ("Scheduled tasks", "Tâches planifiées");
        Projects = "projects", ("Projects", "Projets");
        SourceControl = "source-control", ("Source control", "Contrôle de source");
        Worktrees = "worktrees", ("Worktrees", "Worktrees");
        Access = "access", ("Sharing & access", "Partage et accès");
        About = "about", ("About", "À propos");
        Archive = "archived", ("Archive", "Archive");
    }
}

impl Section {
    /// The slug, or one that an older version used.
    fn from_address(slug: &str) -> Option<Self> {
        Self::from_slug(slug).or(match slug {
            "agents" => Some(Self::Providers),
            "git" => Some(Self::SourceControl),
            "keyboard" => Some(Self::Keybindings),
            "devices" => Some(Self::Access),
            "archive" => Some(Self::Archive),
            _ => None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub route: Route,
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
            ["settings", slug] => {
                Section::from_address(slug).map_or(Route::NotFound, Route::Settings)
            }
            ["usage"] => Route::Usage,
            ["schedules"] => Route::Settings(Section::ScheduledTasks),
            ["pull-requests"] => Route::PullRequests,
            _ => Route::NotFound,
        };
        Self {
            route,
            demo: get("demo") == Some("1"),
        }
    }

    pub fn href(&self) -> String {
        let (path, project) = match &self.route {
            Route::New { project } => ("/".to_owned(), project.as_ref()),
            Route::Thread(id) => (format!("/t/{}", encode(id.as_str())), None),
            Route::Settings(section) => (format!("/settings/{}", section.slug()), None),
            Route::Usage => ("/usage".to_owned(), None),
            Route::PullRequests => ("/pull-requests".to_owned(), None),
            Route::NotFound => ("/not-found".to_owned(), None),
        };
        let mut pairs = Vec::new();
        if let Some(project) = project {
            pairs.push(format!("project={}", encode(project.as_str())));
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

/// An address as [`ONE_PAGE`] writes it.
fn to_query(href: &str) -> String {
    match href {
        "/" => "./".to_owned(),
        href => format!("?at={}", encode(href).replace("%2F", "/")),
    }
}

/// The address in a query of [`ONE_PAGE`], as a path and its own query.
fn from_query(query: &str) -> (String, String) {
    let at = parse_query(query).into_iter().find(|(key, _)| key == "at");
    let at = at.map_or_else(|| "/".to_owned(), |(_, at)| at);
    let (path, query) = at.split_once('?').unwrap_or((&at, ""));
    (path.to_owned(), query.to_owned())
}

/// Reads what [`shown`] wrote, without the base.
fn read(path: &str, query: &str) -> Address {
    if !ONE_PAGE {
        return Address::parse(path, query);
    }
    let (path, query) = from_query(query);
    Address::parse(&path, &query)
}

/// An address as it stands in links and in the address bar.
fn shown(address: &Address) -> String {
    match ONE_PAGE {
        true => to_query(&address.href()),
        false => base() + &address.href(),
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

thread_local! {
    static BASE: RefCell<String> = RefCell::default();
}

/// From now on the app is at `base`, such as `/m/mac_1`, and not at the top of its origin. Call
/// it before [`Router::start`].
pub fn use_base(base: String) {
    BASE.set(base);
}

/// The base, empty when the app is at the top.
pub fn base() -> String {
    BASE.with_borrow(Clone::clone)
}

/// The part of `path` under `base`, `None` when it leads elsewhere.
fn under_base<'a>(base: &str, path: &'a str) -> Option<&'a str> {
    let rest = path.strip_prefix(base)?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// The open address.
#[derive(Clone, Copy)]
pub struct Router {
    address: RwSignal<Address>,
    pub route: Memo<Route>,
    /// The screen under the settings or the usage when they are open, else the route.
    pub workspace: Memo<Route>,
    /// The open modal was opened from this page, so Back closes it.
    modal_pushed: StoredValue<bool>,
}

/// The screen to show under `route`, after `before`.
fn under(route: &Route, before: Option<&Route>) -> Route {
    match before {
        _ if !route.is_modal() => route.clone(),
        Some(before) => before.clone(),
        None => Route::New { project: None },
    }
}

impl Router {
    /// Reads the window's address and follows the back and forward buttons.
    pub fn start() -> Self {
        let address = RwSignal::new(current());
        window_event_listener(leptos::ev::popstate, move |_| address.set(current()));
        let workspace = Memo::new(move |before: Option<&Route>| {
            address.with(|address| under(&address.route, before))
        });
        // Read at each change, or it could miss a screen that nobody looked at.
        Effect::new(move || workspace.with(|_| ()));
        Self {
            address,
            route: Memo::new(move |_| address.with(|a| a.route.clone())),
            workspace,
            modal_pushed: StoredValue::new(false),
        }
    }

    pub fn is_demo(&self) -> bool {
        self.address.with_untracked(|a| a.demo)
    }

    /// The thread on screen, also while settings or usage cover it.
    pub fn thread(&self) -> Option<ThreadId> {
        self.workspace.with(|route| match route {
            Route::Thread(id) => Some(id.clone()),
            _ => None,
        })
    }

    /// Same as [`Router::thread`], without tracking it.
    pub fn thread_untracked(&self) -> Option<ThreadId> {
        untrack(|| self.thread())
    }

    /// The link to a screen.
    pub fn href(&self, route: Route) -> String {
        shown(&self.address_of(route))
    }

    fn address_of(&self, route: Route) -> Address {
        Address {
            demo: self.is_demo(),
            route,
        }
    }

    /// Opens a screen as a new history entry.
    pub fn go(&self, route: Route) {
        self.push(self.address_of(route));
    }

    /// Opens a screen in place of the current one, which Back then skips.
    pub fn replace(&self, route: Route) {
        self.write(self.address_of(route), true);
    }

    /// Goes back to the screen under the settings or the usage.
    pub fn close_modal(&self) {
        if !self
            .address
            .with_untracked(|address| address.route.is_modal())
        {
            return;
        }
        if self.modal_pushed.get_value() {
            self.back();
        } else {
            self.replace(self.workspace.get_untracked());
        }
    }

    pub fn back(&self) {
        if let Ok(history) = window().history() {
            let _ = history.back();
        }
    }

    pub fn forward(&self) {
        if let Ok(history) = window().history() {
            let _ = history.forward();
        }
    }

    /// Follows a link of this app, given as a path with its query.
    pub fn follow(&self, path: &str, query: &str) {
        let mut address = read(path, query);
        address.demo |= self.is_demo();
        self.push(address);
    }

    fn push(&self, address: Address) {
        let from_modal = self.address.with_untracked(|now| now.route.is_modal());
        // From one page of the settings to another: one Back closes them all.
        let within = from_modal && address.route.is_modal();
        if !within {
            self.modal_pushed.set_value(address.route.is_modal());
        }
        self.write(address, within);
    }

    fn write(&self, address: Address, replace: bool) {
        if self.address.with_untracked(|now| *now == address) {
            return;
        }
        let href = Some(shown(&address));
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
            let own = is_own(&link);
            let elsewhere = link.has_attribute("target") || link.has_attribute("download");
            if !own || elsewhere || link.pathname().starts_with("/api/") {
                return;
            }
            let path = link.pathname();
            // Another machine, or the pages of the Connect server.
            let Some(path) = under_base(&base(), &path) else {
                return;
            };
            event.prevent_default();
            self.follow(path, &link.search());
        });
    }
}

/// Whether a link leads to this page's own place. Browsers give no origin to the links of a scheme
/// that they do not know, such as the one of the iPhone app, so its parts are compared.
pub fn is_own(link: &web_sys::HtmlAnchorElement) -> bool {
    let here = location();
    here.protocol()
        .is_ok_and(|protocol| protocol == link.protocol())
        && here.host().is_ok_and(|host| host == link.host())
}

fn current() -> Address {
    let location = location();
    let path = location.pathname().unwrap_or_default();
    read(
        under_base(&base(), &path).unwrap_or_default(),
        &location.search().unwrap_or_default(),
    )
}

/// Reads the pairing code of the address and removes it from the bar and the history.
pub fn take_pairing_code() -> Option<String> {
    let code = pairing_code(&location().hash().ok()?)?;
    if let Ok(history) = window().history() {
        let clean = shown(&current());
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
            "/t/abc?demo=1",
            "/t/a%2Fb%20%C3%A9",
            "/settings/keybindings",
            "/usage?demo=1",
            "/pull-requests",
        ] {
            assert_eq!(parse(address).href(), address);
        }
    }

    #[test]
    fn one_page_keeps_every_address_in_its_query() {
        for (address, query) in [
            ("/", "./"),
            ("/t/abc", "?at=/t/abc"),
            ("/?project=p1", "?at=/%3Fproject%3Dp1"),
            ("/t/a%2Fb%20%C3%A9", "?at=/t/a%252Fb%2520%25C3%25A9"),
            ("/settings/about", "?at=/settings/about"),
        ] {
            assert_eq!(to_query(address), query);
            let (path, rest) = from_query(query.trim_start_matches("./"));
            assert_eq!(Address::parse(&path, &rest).href(), address);
        }
        // What the page around it adds is left alone.
        assert_eq!(from_query("?theme=dark&at=/usage").0, "/usage");
        assert_eq!(from_query("?theme=dark"), ("/".into(), "".into()));
        assert_eq!(from_query("?at="), ("".into(), "".into()));
    }

    #[test]
    fn unknown_addresses_are_not_found() {
        for address in ["/nope", "/t", "/t/a/b", "/settings/nope", "/usage/x"] {
            assert_eq!(parse(address).route, Route::NotFound, "{address}");
        }
        assert_eq!(parse("/t/a?panel=diff").href(), "/t/a");
        assert_eq!(parse("/t/a/").route, Route::Thread("a".into()));
        assert_eq!(parse("/settings").route, Route::Settings(Section::General));
        assert_eq!(parse("/?project=").route, Route::New { project: None });
    }

    #[test]
    fn addresses_of_older_versions_still_open() {
        let sections = [
            ("/schedules", Section::ScheduledTasks),
            ("/settings/agents", Section::Providers),
            ("/settings/git", Section::SourceControl),
            ("/settings/keyboard", Section::Keybindings),
            ("/settings/devices", Section::Access),
            ("/settings/archive", Section::Archive),
        ];
        for (address, section) in sections {
            assert_eq!(parse(address).route, Route::Settings(section), "{address}");
        }
    }

    #[test]
    fn only_what_is_under_the_base_belongs_to_the_app() {
        assert_eq!(under_base("", "/t/a"), Some("/t/a"));
        assert_eq!(under_base("/m/mac_1", "/m/mac_1/t/a"), Some("/t/a"));
        assert_eq!(under_base("/m/mac_1", "/m/mac_1"), Some(""));
        for elsewhere in ["/", "/m/mac_12/t/a", "/m/mac_2", "/settings"] {
            assert_eq!(under_base("/m/mac_1", elsewhere), None, "{elsewhere}");
        }
    }

    #[test]
    fn settings_and_usage_leave_the_screen_under_them() {
        let thread = Route::Thread("a".into());
        let settings = Route::Settings(Section::General);
        assert_eq!(under(&settings, Some(&thread)), thread);
        assert_eq!(under(&Route::Usage, None), Route::New { project: None });
        assert_eq!(
            under(&Route::PullRequests, Some(&thread)),
            Route::PullRequests
        );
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
