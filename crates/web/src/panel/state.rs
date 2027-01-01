//! What the right panel shows, remembered for each thread.

use crate::prefs::storage;
use crate::router::{Route, Router};
use crate::ui::Icon;
use leptos::prelude::*;
use rustycrew_i18n::common;
use rustycrew_proto::{BrowserTabId, DiffScope, Millis, ProjectId, TerminalId, ThreadId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Something that opens as a tab of the right panel, through [`super::open`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
    /// The changes of the thread.
    Diff {
        /// `None` keeps the scope chosen last.
        scope: Option<DiffScope>,
        /// Scrolls to this file.
        path: Option<String>,
    },
    /// The tree of files.
    Files,
    File {
        /// Relative to the thread's workspace.
        path: String,
        /// 1-based.
        line: Option<u32>,
    },
    Terminal(TerminalId),
    PullRequest(u64),
    /// A page of the browser.
    Browser(BrowserTabId),
    /// The subagents and workflows of the thread.
    Crew,
    /// A conversation beside the thread.
    Side(ThreadId),
}

impl Surface {
    pub const DIFF: Self = Self::Diff {
        scope: None,
        path: None,
    };

    /// Two surfaces with the same id are the same tab.
    pub fn id(&self) -> String {
        match self {
            Self::Diff { .. } => "diff".into(),
            Self::Files => "files".into(),
            Self::File { path, .. } => format!("file:{path}"),
            Self::Terminal(id) => format!("terminal:{id}"),
            Self::PullRequest(number) => format!("pull-request:{number}"),
            Self::Browser(id) => format!("browser:{id}"),
            Self::Crew => "crew".into(),
            Self::Side(id) => format!("side:{id}"),
        }
    }

    /// The title of the tab. Those of terminals, pages and side conversations are live: see `tabs::title`.
    pub fn title(&self) -> String {
        match self {
            Self::Diff { .. } => "Diff".into(), // not translated
            Self::Files => common::FILES.get().into(),
            Self::File { path, .. } => super::split_path(path).1.to_owned(),
            Self::Terminal(_) => "Terminal".into(), // not translated
            Self::PullRequest(number) => format!("#{number}"),
            Self::Browser(_) => common::BROWSER.get().into(),
            Self::Crew => "Crew".into(), // not translated
            Self::Side(_) => super::side::name(None),
        }
    }

    pub fn icon(&self) -> Icon {
        match self {
            Self::Diff { .. } => Icon::FileDiff,
            Self::Files => Icon::Files,
            Self::File { .. } => Icon::File,
            Self::Terminal(_) => Icon::SquareTerminal,
            Self::PullRequest(_) => Icon::GitPullRequestArrow,
            Self::Browser(_) => Icon::Globe,
            Self::Crew => Icon::Bot,
            Self::Side(_) => Icon::MessageCircle,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub surface: Surface,
    /// A file only looked at: the next one takes its place, until it is kept.
    #[serde(default)]
    pub preview: bool,
}

impl Tab {
    pub fn id(&self) -> String {
        self.surface.id()
    }
}

/// How many closed tabs can be reopened.
const REMEMBERED: usize = 20;

/// The right panel of one thread.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadPanel {
    pub open: bool,
    pub tabs: Vec<Tab>,
    /// Id of the tab that shows. `None` shows the launcher.
    pub active: Option<String>,
    /// The panel takes the place of the conversation.
    pub maximized: bool,
    /// Whether the thread details card shows, once the user chose.
    pub details: Option<bool>,
    /// Width in pixels, once changed.
    pub width: Option<f64>,
    /// The terminals show under the conversation.
    pub drawer: bool,
    /// The last ones closed, newest last.
    closed: Vec<Surface>,
    used_at: Millis,
}

impl ThreadPanel {
    pub fn active(&self) -> Option<&Tab> {
        let active = self.active.as_ref()?;
        self.tabs.iter().find(|tab| tab.id() == *active)
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id() == id)
    }

    /// Opens the panel on a surface. With `preview` a file takes the place of the last one
    /// that was only looked at.
    pub fn show(&mut self, surface: Surface, preview: bool) {
        let id = surface.id();
        let preview = preview && matches!(surface, Surface::File { .. });
        let known = self.position(&id);
        let looked_at = || self.tabs.iter().position(|tab| tab.preview);
        match known.or_else(|| looked_at().filter(|_| preview)) {
            Some(at) => {
                let tab = &mut self.tabs[at];
                tab.preview &= preview;
                tab.surface = surface;
            }
            None => self.tabs.push(Tab { surface, preview }),
        }
        self.active = Some(id);
        self.open = true;
    }

    /// Adds a tab at the end without showing it.
    pub fn add(&mut self, surface: Surface) {
        if self.position(&surface.id()).is_none() {
            self.tabs.push(Tab {
                surface,
                preview: false,
            });
        }
    }

    pub fn activate(&mut self, id: &str) {
        if self.position(id).is_some() {
            self.active = Some(id.to_owned());
        }
    }

    /// Has a tab for each of these pages and for no other. The one that just arrived shows,
    /// unless something else than a page is being looked at.
    pub fn match_pages(&mut self, pages: &[BrowserTabId], arrived: Option<&BrowserTabId>) {
        let gone: Vec<String> = self
            .tabs
            .iter()
            .filter(|tab| matches!(&tab.surface, Surface::Browser(id) if !pages.contains(id)))
            .map(Tab::id)
            .collect();
        if !gone.is_empty() {
            self.close(&gone);
        }
        for id in pages {
            self.add(Surface::Browser(id.clone()));
        }
        let is_free = |tab: &Tab| matches!(tab.surface, Surface::Browser(_));
        let is_free = !self.open || self.active().is_none_or(is_free);
        if let Some(id) = arrived.filter(|_| is_free) {
            self.show(Surface::Browser(id.clone()), false);
        }
    }

    /// Makes a tab that was only looked at stay.
    pub fn keep(&mut self, id: &str) {
        if let Some(at) = self.position(id) {
            self.tabs[at].preview = false;
        }
    }

    /// Closes tabs. The one that takes the place of the active one shows, and closing the
    /// last one closes the panel.
    pub fn close(&mut self, ids: &[String]) {
        let at = self.active.as_ref().and_then(|id| self.position(id));
        let kept_before = at.map(|at| {
            let before = self.tabs[..at].iter();
            before.filter(|tab| !ids.contains(&tab.id())).count()
        });
        let (gone, kept): (Vec<Tab>, Vec<Tab>) = std::mem::take(&mut self.tabs)
            .into_iter()
            .partition(|tab| ids.contains(&tab.id()));
        self.tabs = kept;
        // A closed terminal or page is gone.
        let gone = gone.into_iter().map(|tab| tab.surface);
        self.closed.extend(
            gone.filter(|surface| !matches!(surface, Surface::Terminal(_) | Surface::Browser(_))),
        );
        let excess = self.closed.len().saturating_sub(REMEMBERED);
        self.closed.drain(..excess);
        if self.active().is_none() {
            let next = kept_before.and_then(|at| self.tabs.get(at).or(self.tabs.last()));
            self.active = next.map(Tab::id);
        }
        if self.tabs.is_empty() {
            self.open = false;
            self.maximized = false;
        }
    }

    /// The side conversations it has a tab for, or could open again.
    pub fn sides(&self) -> Vec<ThreadId> {
        let open = self.tabs.iter().map(|tab| &tab.surface);
        let known = open
            .chain(&self.closed)
            .filter_map(|surface| match surface {
                Surface::Side(id) => Some(id.clone()),
                _ => None,
            });
        known.collect()
    }

    /// Leaves nothing of side conversations that were deleted.
    pub fn forget_sides(&mut self, gone: &[ThreadId]) {
        let is_gone = |surface: &Surface| matches!(surface, Surface::Side(id) if gone.contains(id));
        let tabs = self.tabs.iter().filter(|tab| is_gone(&tab.surface));
        let tabs: Vec<String> = tabs.map(Tab::id).collect();
        if !tabs.is_empty() {
            self.close(&tabs);
        }
        self.closed.retain(|surface| !is_gone(surface));
    }

    /// Opens again the tab closed last. False when there is none.
    pub fn reopen(&mut self) -> bool {
        let Some(surface) = self.closed.pop() else {
            return false;
        };
        self.show(surface, false);
        true
    }

    /// Puts tabs right before another one, or last, in the order they have.
    pub fn move_before(&mut self, ids: &[String], before: Option<&str>) {
        let (moved, mut rest): (Vec<Tab>, Vec<Tab>) = std::mem::take(&mut self.tabs)
            .into_iter()
            .partition(|tab| ids.contains(&tab.id()));
        let at = before
            .and_then(|before| rest.iter().position(|tab| tab.id() == before))
            .unwrap_or(rest.len());
        rest.splice(at..at, moved);
        self.tabs = rest;
    }

    /// Whether there is nothing worth remembering.
    fn is_untouched(&self) -> bool {
        let same = Self {
            used_at: 0,
            ..self.clone()
        };
        same == Self::default()
    }
}

const KEY: &str = "rustycrew:right-panel-state:v2";
/// The panels of the threads left alone longest are forgotten beyond this.
const MOST: usize = 100;

type All = BTreeMap<ThreadId, ThreadPanel>;

fn prune(all: &mut All) {
    all.retain(|_, panel| !panel.is_untouched());
    let excess = all.len().saturating_sub(MOST);
    let mut ages: Vec<(Millis, ThreadId)> =
        all.iter().map(|(id, p)| (p.used_at, id.clone())).collect();
    ages.sort();
    for (_, id) in ages.into_iter().take(excess) {
        all.remove(&id);
    }
}

/// The right panels of every thread.
#[derive(Clone, Copy)]
pub struct Panels {
    all: RwSignal<All>,
    router: Router,
    /// The one of the thread on screen. `None` when no thread is.
    pub current: Memo<Option<ThreadPanel>>,
    /// The project whose terminals show under the form of a new thread.
    drawer_of: RwSignal<Option<ProjectId>>,
    /// The user just opened the drawer, which has yet to appear.
    drawer_called: StoredValue<bool>,
}

impl Panels {
    pub fn start(router: Router) -> Self {
        let mut stored: All = storage::get_json(KEY).unwrap_or_default();
        prune(&mut stored);
        let all = RwSignal::new(stored);
        let current = Memo::new(move |_| {
            let id = router.thread()?;
            Some(all.with(|all| all.get(&id).cloned().unwrap_or_default()))
        });
        Self {
            all,
            router,
            current,
            drawer_of: RwSignal::new(None),
            drawer_called: StoredValue::new(false),
        }
    }

    /// Reads one thing of the current panel. Tracked, but a view depending on it runs
    /// again at each change: put it in a memo.
    pub fn read<T: Default>(&self, read: impl FnOnce(&ThreadPanel) -> T) -> T {
        self.current
            .with(|panel| panel.as_ref().map(read).unwrap_or_default())
    }

    pub fn is_open(&self) -> bool {
        self.read(|panel| panel.open)
    }

    /// Changes the panel of a thread, and remembers it.
    pub fn update(&self, id: &ThreadId, change: impl FnOnce(&mut ThreadPanel)) {
        self.preview(id, change);
        self.all.update_untracked(prune);
        self.all.with_untracked(|all| storage::set(KEY, all));
    }

    /// Same, without writing it down yet: while a border is dragged.
    pub fn preview(&self, id: &ThreadId, change: impl FnOnce(&mut ThreadPanel)) {
        self.all.update(|all| {
            let panel = all.entry(id.clone()).or_default();
            change(panel);
            panel.used_at = crate::clock::now();
        });
    }

    /// See [`ThreadPanel::match_pages`].
    pub fn match_pages(
        &self,
        thread: &ThreadId,
        pages: &[BrowserTabId],
        arrived: Option<&BrowserTabId>,
    ) {
        let before = self
            .all
            .with_untracked(|all| all.get(thread).cloned())
            .unwrap_or_default();
        let mut after = before.clone();
        after.match_pages(pages, arrived);
        if after != before {
            self.update(thread, |panel| *panel = after);
        }
    }

    /// Changes the panel of the thread on screen. Nothing happens without one.
    pub fn update_current(&self, change: impl FnOnce(&mut ThreadPanel)) {
        if let Some(id) = self.router.thread_untracked() {
            self.update(&id, change);
        }
    }

    /// Whether the terminals of what is on screen show. Tracked.
    pub fn drawer(&self) -> bool {
        self.router.workspace.with(|route| match route {
            Route::Thread(_) => self.read(|panel| panel.drawer),
            Route::New { project } => {
                project.is_some() && self.drawer_of.with(|open| open == project)
            }
            _ => false,
        })
    }

    /// Shows or hides the terminals of a thread, or those of a project without one.
    pub fn set_drawer(&self, thread: Option<&ThreadId>, project: &ProjectId, open: bool) {
        match thread {
            Some(id) => self.update(id, |panel| panel.drawer = open),
            None => self.drawer_of.set(open.then(|| project.clone())),
        }
    }

    pub fn toggle_drawer(&self) {
        let open = !untrack(|| self.drawer());
        self.drawer_called.set_value(open);
        self.show_drawer(open);
    }

    pub fn hide_drawer(&self) {
        self.show_drawer(false);
    }

    fn show_drawer(&self, open: bool) {
        match self.router.workspace.get_untracked() {
            Route::Thread(id) => self.update(&id, |panel| panel.drawer = open),
            Route::New { project } => self.drawer_of.set(project.filter(|_| open)),
            _ => {}
        }
    }

    /// Whether the user opened the drawer that appears now, rather than going to a thread
    /// where it was open.
    pub fn take_drawer_call(&self) -> bool {
        self.drawer_called
            .try_update_value(std::mem::take)
            .unwrap_or(false)
    }

    /// Whether the details card shows. `by_default` tells for a thread where the user
    /// never chose. Tracked.
    pub fn details(&self, by_default: bool) -> bool {
        self.read(|panel| Some(panel.details.unwrap_or(by_default)))
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> Surface {
        Surface::File {
            path: path.into(),
            line: None,
        }
    }

    /// Files named by one letter each, the last one active.
    fn panel(files: &str) -> ThreadPanel {
        let mut panel = ThreadPanel::default();
        for name in files.chars() {
            panel.show(file(&name.to_string()), false);
        }
        panel
    }

    fn id(name: &str) -> String {
        file(name).id()
    }

    /// The names of the tabs, with the active one after a colon.
    fn look(panel: &ThreadPanel) -> String {
        let names: String = panel.tabs.iter().map(|tab| tab.surface.title()).collect();
        let active = panel.active().map(|tab| tab.surface.title());
        format!("{names}:{}", active.unwrap_or_default())
    }

    fn close_all(panel: &mut ThreadPanel) {
        let ids: Vec<String> = panel.tabs.iter().map(Tab::id).collect();
        panel.close(&ids);
    }

    #[test]
    fn a_surface_opens_once() {
        let mut panel = panel("ab");
        panel.show(Surface::DIFF, false);
        panel.show(file("a"), false);
        assert_eq!(look(&panel), "abDiff:a");
        let at_path = Surface::Diff {
            scope: None,
            path: Some("a".into()),
        };
        panel.show(at_path.clone(), false);
        assert_eq!(look(&panel), "abDiff:Diff");
        assert_eq!(panel.active().unwrap().surface, at_path);
        assert!(panel.open);
    }

    #[test]
    fn a_file_looked_at_gives_way_to_the_next_one() {
        let mut panel = panel("a");
        panel.show(file("b"), true);
        panel.show(file("c"), true);
        assert_eq!(look(&panel), "ac:c");
        // Looking again at a tab that stays does not make it leave.
        panel.show(file("a"), true);
        panel.show(file("d"), true);
        assert_eq!(look(&panel), "ad:d");
        panel.keep(&id("d"));
        panel.show(file("e"), true);
        assert_eq!(look(&panel), "ade:e");
        // Opening it for good keeps it.
        panel.show(file("e"), false);
        panel.show(file("f"), true);
        assert_eq!(look(&panel), "adef:f");
        // Only files are looked at.
        panel.show(Surface::Files, true);
        assert!(!panel.active().unwrap().preview);
    }

    #[test]
    fn closing_shows_what_comes_after_or_the_last() {
        let mut panel = panel("abc");
        panel.activate(&id("b"));
        panel.close(&[id("b")]);
        assert_eq!(look(&panel), "ac:c");
        panel.close(&[id("c")]);
        assert_eq!(look(&panel), "a:a");
        panel.close(&[id("nope")]);
        assert_eq!(look(&panel), "a:a");
        panel.maximized = true;
        panel.close(&[id("a")]);
        assert_eq!(look(&panel), ":");
        assert!(!panel.open && !panel.maximized);
    }

    #[test]
    fn pages_opened_and_closed_elsewhere_are_followed() {
        let page = |id: &str| Surface::Browser(id.into());
        let mut panel = ThreadPanel::default();
        // Those found when the thread is opened do not open the panel.
        panel.match_pages(&["a".into()], None);
        assert!(!panel.open && panel.tabs.len() == 1);
        // The agent opens one.
        panel.match_pages(&["a".into(), "b".into()], Some(&"b".into()));
        assert!(panel.open);
        assert_eq!(panel.active, Some(page("b").id()));
        // Not over a file that is being read.
        panel.show(Surface::Files, false);
        panel.match_pages(&["a".into(), "b".into(), "c".into()], Some(&"c".into()));
        assert_eq!(panel.active, Some(Surface::Files.id()));
        assert_eq!(panel.tabs.len(), 4);
        // Nothing of it can be reopened, and what else is there stays.
        panel.match_pages(&[], None);
        assert_eq!(panel.tabs.len(), 1);
        assert!(panel.open && !panel.reopen());
        // Without a page there is nothing to close.
        let mut empty = ThreadPanel {
            open: true,
            ..ThreadPanel::default()
        };
        empty.match_pages(&[], None);
        assert!(empty.open);
    }

    #[test]
    fn a_deleted_side_conversation_leaves_no_tab_to_reopen() {
        let side = |id: &str| Surface::Side(id.into());
        let mut panel = panel("a");
        panel.show(side("s"), false);
        panel.show(side("s"), false);
        panel.show(side("t"), false);
        assert_eq!(panel.tabs.len(), 3);
        // Closing the tab of one that goes on lets it come back.
        panel.close(&[side("t").id()]);
        assert_eq!(panel.sides(), ["s".into(), "t".into()]);
        panel.forget_sides(&["s".into(), "t".into()]);
        assert!(panel.sides().is_empty() && !panel.reopen());
        assert_eq!(look(&panel), "a:a");
        // The last tab takes the panel with it, and an unknown one changes nothing.
        let mut alone = ThreadPanel::default();
        alone.show(side("s"), false);
        alone.forget_sides(&["other".into()]);
        assert!(alone.open);
        alone.forget_sides(&["s".into()]);
        assert!(!alone.open);
        // An empty panel that is open stays so.
        alone.open = true;
        alone.forget_sides(&["s".into()]);
        assert!(alone.open);
    }

    #[test]
    fn closing_another_tab_keeps_the_active_one() {
        let mut panel = panel("abc");
        panel.close(&[id("a")]);
        assert_eq!(look(&panel), "bc:c");
        let mut panel = self::panel("abcd");
        panel.activate(&id("c"));
        panel.close(&[id("a"), id("c")]);
        assert_eq!(look(&panel), "bd:d");
    }

    #[test]
    fn closed_tabs_come_back_but_not_terminals() {
        let mut panel = panel("ab");
        panel.show(Surface::Terminal("t".into()), false);
        close_all(&mut panel);
        assert!(panel.reopen());
        assert_eq!(look(&panel), "b:b");
        assert!(panel.reopen());
        assert_eq!(look(&panel), "ba:a");
        assert!(!panel.reopen());
        for n in 0..REMEMBERED + 1 {
            panel.show(file(&n.to_string()), false);
        }
        close_all(&mut panel);
        assert_eq!(panel.closed.len(), REMEMBERED);
    }

    #[test]
    fn tabs_move_together_in_their_order() {
        let mut panel = panel("abcd");
        panel.move_before(&[id("c"), id("a")], Some(&id("d")));
        assert_eq!(look(&panel), "bacd:d");
        panel.move_before(&[id("b")], None);
        assert_eq!(look(&panel), "acdb:d");
        // Before itself, or before one that is gone: last.
        panel.move_before(&[id("a")], Some(&id("a")));
        assert_eq!(look(&panel), "cdba:d");
    }

    #[test]
    fn only_so_many_threads_are_remembered() {
        let mut all = All::new();
        for n in 0..MOST + 3 {
            let mut panel = panel("a");
            panel.used_at = n as Millis;
            all.insert(format!("{n}").into(), panel);
        }
        all.insert(
            "untouched".into(),
            ThreadPanel {
                used_at: 9999,
                ..Default::default()
            },
        );
        prune(&mut all);
        assert_eq!(all.len(), MOST);
        assert!(!all.contains_key(&"2".into()) && all.contains_key(&"3".into()));
        assert!(!all.contains_key(&"untouched".into()));
    }

    #[test]
    fn what_was_stored_reads_back() {
        let mut panel = panel("é");
        panel.show(Surface::DIFF, false);
        panel.show(Surface::Terminal("t".into()), false);
        let text = serde_json::to_string(&panel).unwrap();
        assert_eq!(serde_json::from_str::<ThreadPanel>(&text).unwrap(), panel);
        assert_eq!(
            serde_json::from_str::<ThreadPanel>("{}").unwrap(),
            ThreadPanel::default()
        );
    }
}
