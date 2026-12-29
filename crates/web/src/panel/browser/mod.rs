//! The browser of the panel: each page is a tab, which the person and the agent share. The
//! browser itself runs on the machine of the server, which sends pictures of the page. Styles:
//! `styles/browser.css`.

mod ask;
mod attach;
mod bar;
mod input;
mod links;
mod pick;
mod place;
mod screen;
mod start;

pub use links::{follow as follow_links, is_local, open_link};
use rustycrew_i18n::t;

use super::Surface;
use crate::app::{App, use_app};
use crate::ui::{Button, Glyph, Icon, Size, Spinner};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::rpc::{BrowserClose, BrowserGo, BrowserOpen};
use rustycrew_proto::{BrowserMove, BrowserState, BrowserTab, BrowserTabId, ThreadId};

/// One page on screen, `Copy` for its handlers.
#[derive(Clone, Copy)]
struct Page {
    app: App,
    id: StoredValue<BrowserTabId>,
    /// `None` once it is closed.
    tab: Memo<Option<BrowserTab>>,
    /// The field that receives the keys.
    keyboard: NodeRef<html::Textarea>,
    /// The next press picks an element for the message.
    picking: RwSignal<bool>,
}

impl Page {
    fn new(app: App, id: BrowserTabId) -> Self {
        let id = StoredValue::new(id);
        Self {
            app,
            id,
            tab: Memo::new(move |_| id.with_value(|id| tab(app, id))),
            keyboard: NodeRef::new(),
            picking: RwSignal::new(false),
        }
    }

    fn id(self) -> BrowserTabId {
        self.id.get_value()
    }

    /// Follows one thing of the page. A closed one has the default of everything.
    fn read<T: Default + PartialEq + Send + Sync + 'static>(
        self,
        read: impl Fn(&BrowserTab) -> T + Send + Sync + 'static,
    ) -> Memo<T> {
        Memo::new(move |_| {
            self.tab
                .with(|tab| tab.as_ref().map(&read).unwrap_or_default())
        })
    }

    fn now<T: Default>(self, read: impl FnOnce(&BrowserTab) -> T) -> T {
        let read = |tab: &Option<BrowserTab>| tab.as_ref().map(read).unwrap_or_default();
        self.tab.try_with_untracked(read).unwrap_or_default()
    }

    fn go(self, to: BrowserMove) {
        self.app.run(BrowserGo { id: self.id(), to });
    }

    /// Whether the page is the agent's for the moment.
    fn is_taken(self) -> bool {
        self.now(|tab| tab.agent_acts && !tab.held)
    }

    fn focus(self) {
        if let Some(field) = self.keyboard.try_get_untracked().flatten() {
            let options = web_sys::FocusOptions::new();
            options.set_prevent_scroll(true);
            let _ = field.focus_with_options(&options);
        }
    }
}

/// Tracked.
fn tab(app: App, id: &BrowserTabId) -> Option<BrowserTab> {
    app.shell
        .browser_tabs
        .with(|tabs| tabs.iter().find(|tab| tab.id == *id).cloned())
}

/// The address of a page, once it has one. Tracked.
pub fn address(app: App, id: &BrowserTabId) -> Option<String> {
    tab(app, id)
        .filter(|tab| !tab.is_blank())
        .map(|tab| tab.url)
}

/// More of a host than this would push its end out of sight.
const LONG_HOST: usize = 40;

/// What a page without a title is called: its address without what goes for every one.
fn short(url: &str) -> String {
    short_in(url, LONG_HOST)
}

/// The same where a host has room for so many characters.
fn short_in(url: &str, room: usize) -> String {
    let url = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    shown(url.strip_suffix('/').unwrap_or(url), room)
}

/// An address after its scheme, as it can be trusted at a glance. The name of somebody before
/// the host may pass for another site, and so may the beginning of a long one: its owner is
/// named at its end.
fn shown(address: &str, room: usize) -> String {
    let end = address.find(['/', '?', '#']).unwrap_or(address.len());
    let (host, rest) = address.split_at(end);
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let over = host.chars().count().saturating_sub(room);
    if over == 0 {
        return format!("{host}{rest}");
    }
    let end: String = host.chars().skip(over).collect();
    format!("…{end}{rest}")
}

fn name(tab: &BrowserTab) -> String {
    if !tab.title.is_empty() {
        tab.title.clone()
    } else if tab.is_blank() {
        t!("New page", "Nouvelle page").to_owned()
    } else {
        short(&tab.url)
    }
}

/// The title of the tab in the panel. Tracked.
pub fn title(app: App, id: &BrowserTabId) -> String {
    tab(app, id).map_or_else(|| t!("Browser", "Navigateur").to_owned(), |tab| name(&tab))
}

/// Opens a page in the panel of the thread on screen. Without an address one can be typed.
pub fn open(app: App, address: Option<String>) {
    let Some(thread_id) = app.router.thread_untracked() else {
        return;
    };
    let is_empty = address.is_none();
    let call = BrowserOpen { thread_id, address };
    app.run_then(call, move |tab| {
        let (id, thread) = (tab.id.clone(), tab.thread_id.clone());
        // The news of it may come after this answer.
        app.shell.know_page(tab);
        if is_empty {
            app.pages.focus(id.clone());
        }
        if app.router.thread_untracked() == Some(thread) {
            super::open(app, Surface::Browser(id));
        }
    });
}

/// Closes pages for good.
pub fn close(app: App, pages: &[BrowserTabId]) {
    for id in pages {
        // Those closed elsewhere are gone already.
        if untrack(|| tab(app, id)).is_some() {
            app.shell.forget_page(id);
            app.run(BrowserClose { id: id.clone() });
        }
    }
}

/// The pages of the thread on screen. Tracked.
fn pages(app: App) -> Option<(ThreadId, Vec<BrowserTabId>)> {
    let thread = app.router.thread()?;
    let ids = app.shell.browser_tabs.with(|tabs| {
        let own = tabs.iter().filter(|tab| tab.thread_id == thread);
        own.map(|tab| tab.id.clone()).collect()
    });
    Some((thread, ids))
}

/// Keeps the tabs of the panel in step with the pages there are: the agent opens some, pages
/// open others, and another device may close them.
pub fn follow(app: App) {
    let pages = Memo::new(move |_| pages(app));
    let narrow = crate::layout::media(crate::layout::NARROW);
    Effect::new(
        move |before: Option<Option<(ThreadId, Vec<BrowserTabId>)>>| {
            let now = pages.get();
            if let Some((thread, ids)) = &now {
                let known = before
                    .flatten()
                    .filter(|(before, _)| before == thread)
                    .map(|(_, ids)| ids);
                // Those that were there before the thread was opened show nothing new.
                let arrived = known
                    .and_then(|known| ids.iter().rfind(|id| !known.contains(id)).cloned())
                    // A sheet over the conversation comes only when it is asked for.
                    .filter(|_| !narrow.get_untracked());
                app.panels.match_pages(thread, ids, arrived.as_ref());
            }
            now
        },
    );
}

/// The icon of a page: a robot while the agent uses it.
#[component]
pub fn PageIcon(id: BrowserTabId) -> impl IntoView {
    let page = Page::new(use_app(), id);
    let state = page.read(|tab| (tab.agent_acts, tab.state == BrowserState::Loading));
    move || match state.get() {
        (true, _) => view! { <Glyph icon=Icon::Bot/> }.into_any(),
        (false, true) => view! { <Spinner/> }.into_any(),
        (false, false) => view! { <Glyph icon=Icon::Globe/> }.into_any(),
    }
}

/// What takes the place of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Body {
    Closed,
    /// Nothing was opened in it yet.
    Start,
    Crashed,
    Failed(String),
    Page,
}

fn body(tab: Option<&BrowserTab>) -> Body {
    let Some(tab) = tab else {
        return Body::Closed;
    };
    if let Some(error) = &tab.error {
        Body::Failed(error.clone())
    } else if tab.state == BrowserState::Crashed {
        Body::Crashed
    } else if tab.is_blank() {
        Body::Start
    } else {
        Body::Page
    }
}

/// A page with its address and its buttons.
#[component]
pub fn BrowserPanel(id: BrowserTabId) -> impl IntoView {
    let app = use_app();
    let page = Page::new(app, id);
    let shown = Memo::new(move |_| page.tab.with(|tab| body(tab.as_ref())));
    let closed = Memo::new(move |_| shown.with(|shown| *shown == Body::Closed));
    let close_tab = move |_| {
        let id = Surface::Browser(page.id()).id();
        app.panels.update_current(|panel| panel.close(&[id]));
    };
    view! {
        <Show
            when=move || !closed.get()
            fallback=move || view! {
                <div class="empty">
                    <p>{t!("This page is closed.", "Cette page est fermée.")}</p>
                    <Button size=Size::Sm on:click=close_tab>{t!("Close the tab", "Fermer l’onglet")}</Button>
                </div>
            }
        >
            <div class="browser">
                <bar::Bar page/>
                <div class="browser-stage">
                    {move || match shown.get() {
                        Body::Closed => ().into_any(),
                        Body::Start => view! { <start::Start page/> }.into_any(),
                        Body::Page => view! { <screen::Screen page/> }.into_any(),
                        Body::Failed(error) => view! {
                            <Problem title={t!("This page did not open", "Cette page ne s’est pas ouverte")} text=error page action={t!("Try again", "Réessayer")}/>
                        }.into_any(),
                        Body::Crashed => view! {
                            <Problem
                                title={t!("The page stopped", "La page s’est arrêtée")} page action={t!("Start again", "Relancer")}
                                text={t!("The page or its browser ended by itself. What was typed in it is lost.", "La page ou son navigateur s’est arrêté tout seul. Ce qui y était saisi est perdu.")}
                            />
                        }.into_any(),
                    }}
                    <ask::Notes page/>
                    <ask::Dialog page/>
                </div>
            </div>
        </Show>
    }
}

#[component]
fn Problem(
    title: &'static str,
    #[prop(into)] text: String,
    page: Page,
    action: &'static str,
) -> impl IntoView {
    view! {
        <div class="empty browser-problem" role="status">
            <h2>{title}</h2>
            <p>{text}</p>
            <Button size=Size::Sm on:click=move |_| page.go(BrowserMove::Reload)>{action}</Button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(url: &str, title: &str) -> BrowserTab {
        BrowserTab {
            url: url.into(),
            title: title.into(),
            ..BrowserTab::new("p".into(), "t".into(), 0)
        }
    }

    #[test]
    fn a_page_is_called_by_its_title_or_its_address() {
        assert_eq!(name(&page(BrowserTab::BLANK, "")), "New page");
        assert_eq!(name(&page("http://localhost:5173/", "")), "localhost:5173");
        assert_eq!(name(&page("https://a.org/b/", "")), "a.org/b");
        assert_eq!(name(&page("http://localhost:5173/", "Ledger")), "Ledger");
    }

    #[test]
    fn an_address_shows_whose_it_is() {
        for (url, expected) in [
            ("https://google.com@evil.example/", "evil.example"),
            ("https://a:b@evil.example/x@y?z", "evil.example/x@y?z"),
            ("https://a.org/@me", "a.org/@me"),
            ("https://a.org?q=b@c", "a.org?q=b@c"),
            ("about:blank", "about:blank"),
        ] {
            assert_eq!(short(url), expected, "{url}");
        }
        let long = format!(
            "https://accounts.google.com.{}.evil.example/a",
            "x".repeat(60)
        );
        let shown = short(&long);
        assert!(
            shown.starts_with('…') && shown.ends_with("x.evil.example/a"),
            "{shown}"
        );
        assert_eq!(shown.chars().count(), 1 + LONG_HOST + 2);
        let host = "é".repeat(LONG_HOST);
        assert_eq!(short(&format!("https://{host}/")), host);
    }

    #[test]
    fn a_failure_shows_before_anything_else() {
        assert_eq!(body(None), Body::Closed);
        let mut tab = page(BrowserTab::BLANK, "");
        assert_eq!(body(Some(&tab)), Body::Start);
        tab.url = "http://localhost:1/".into();
        // A sleeping page wakes up when it shows.
        assert_eq!(body(Some(&tab)), Body::Page);
        tab.state = BrowserState::Crashed;
        assert_eq!(body(Some(&tab)), Body::Crashed);
        tab.error = Some("Nothing answers.".into());
        assert_eq!(body(Some(&tab)), Body::Failed("Nothing answers.".into()));
    }
}
