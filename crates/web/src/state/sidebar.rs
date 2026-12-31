//! Which threads the sidebar lists, in which section and order, and what each is doing.

use super::shell::Shell;
use crate::prefs::{Prefs, ProjectOrder, Shelf};
use leptos::prelude::*;
use rustycrew_i18n::{common, t};
use rustycrew_proto::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

/// How long a thread that just stopped working stays on its shelf, so that it does not jump
/// from under the pointer.
const STAY: Millis = 2_000;
/// A turn that ended longer ago than this leaves at once: the news is old.
const OLD_END: Millis = 60_000;
/// Settled threads listed at first, and added by "Show more".
pub const SETTLED_FIRST: usize = 10;
pub const SETTLED_MORE: usize = 25;
/// Threads of a folder listed before "Show more".
pub const FOLDER_FIRST: usize = 6;

/// Where a thread is listed. The first section that fits wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Pinned,
    Active,
    Working,
    Snoozed,
    Settled,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sections {
    pub pinned: Vec<ThreadId>,
    pub active: Vec<ThreadId>,
    pub working: Vec<ThreadId>,
    pub snoozed: Vec<ThreadId>,
    pub settled: Vec<ThreadId>,
}

impl Sections {
    pub fn of(&self, place: Place) -> &[ThreadId] {
        match place {
            Place::Pinned => &self.pinned,
            Place::Active => &self.active,
            Place::Working => &self.working,
            Place::Snoozed => &self.snoozed,
            Place::Settled => &self.settled,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.has_no_cards() && self.snoozed.is_empty() && self.settled.is_empty()
    }

    /// Nothing to see without opening a shelf of threads put aside.
    pub fn has_no_cards(&self) -> bool {
        self.pinned.is_empty() && self.active.is_empty() && self.working.is_empty()
    }
}

/// What the user chose about the list.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    pub working_shelf: bool,
    /// Folder mode: threads sort by the last message the user sent.
    pub folders: bool,
    /// Projects to show. Empty for all.
    pub filter: &'a BTreeSet<ProjectId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed {
    pub sections: Sections,
    /// Threads kept on the shelf of working ones until this time, though they stopped.
    pub leaving: BTreeMap<ThreadId, Millis>,
}

fn place(thread: &Thread, options: &Options<'_>, leaving: bool) -> Option<Place> {
    if thread.archived_at.is_some() || thread.parent().is_some() {
        return None;
    }
    if !options.filter.is_empty() && !options.filter.contains(&thread.project_id) {
        return None;
    }
    Some(if thread.is_snoozed() {
        Place::Snoozed
    } else if thread.settled_at.is_some() {
        Place::Settled
    } else if thread.pinned {
        Place::Pinned
    } else if options.working_shelf && !options.folders && (thread.is_working() || leaving) {
        Place::Working
    } else {
        Place::Active
    })
}

/// Until when a thread that was on the shelf of working ones stays there.
fn stays_until(thread: &Thread, before: &Listed, now: Millis) -> Option<Millis> {
    if thread.is_working() || thread.status.needs_user() {
        return None;
    }
    let until = match before.leaving.get(&thread.id) {
        Some(&until) => until,
        None => {
            let was_there = before.sections.working.contains(&thread.id);
            let fresh = thread
                .last_turn_ended_at
                .is_some_and(|end| now.saturating_sub(end) <= OLD_END);
            if !was_there || !fresh {
                return None;
            }
            now + STAY
        }
    };
    (until > now).then_some(until)
}

/// Sorts every listed thread into its section. `before` is the previous result.
pub fn list<'a>(
    threads: impl IntoIterator<Item = &'a Thread>,
    options: &Options<'_>,
    before: &Listed,
    now: Millis,
) -> Listed {
    let mut leaving = BTreeMap::new();
    let mut lists: [Vec<&Thread>; 5] = Default::default();
    for thread in threads {
        let until = stays_until(thread, before, now);
        let Some(place) = place(thread, options, until.is_some()) else {
            continue;
        };
        if let Some(until) = until.filter(|_| place == Place::Working) {
            leaving.insert(thread.id.clone(), until);
        }
        lists[place as usize].push(thread);
    }
    let [
        mut pinned,
        mut active,
        mut working,
        mut snoozed,
        mut settled,
    ] = lists;
    let last_sent = |t: &Thread| Reverse(t.last_user_message_at.unwrap_or(t.created_at));
    pinned.sort_by(|a, b| a.cmp_pinned(b));
    if options.folders {
        active.sort_by(|a, b| (last_sent(a), &a.id).cmp(&(last_sent(b), &b.id)));
    } else {
        // The key is built from the thread's dates: once each, not at every comparison.
        active.sort_by_cached_key(|t| (t.active_key(), t.id.clone()));
    }
    working.sort_by(|a, b| (last_sent(a), &a.id).cmp(&(last_sent(b), &b.id)));
    snoozed.sort_by(|a, b| (a.snoozed_until, &a.id).cmp(&(b.snoozed_until, &b.id)));
    settled
        .sort_by(|a, b| (Reverse(settled_time(a)), &a.id).cmp(&(Reverse(settled_time(b)), &b.id)));
    let ids = |threads: Vec<&Thread>| threads.into_iter().map(|t| t.id.clone()).collect();
    Listed {
        sections: Sections {
            pinned: ids(pinned),
            active: ids(active),
            working: ids(working),
            snoozed: ids(snoozed),
            settled: ids(settled),
        },
        leaving,
    }
}

/// The time shown on a settled thread, which also sorts it.
pub fn settled_time(thread: &Thread) -> Millis {
    thread.settled_at.unwrap_or(thread.last_activity_at)
}

/// The projects to show, empty for all. One removed elsewhere must not leave an empty list.
pub fn filter(shell: Shell, prefs: Prefs) -> Memo<BTreeSet<ProjectId>> {
    Memo::new(move |_| {
        let mut chosen = prefs.with(|p| p.project_filter.clone());
        shell
            .projects
            .with(|known| chosen.retain(|id| known.iter().any(|project| project.id == *id)));
        chosen
    })
}

/// The sections as a signal that follows threads, choices and the clock.
pub fn follow(shell: Shell, prefs: Prefs, filter: Memo<BTreeSet<ProjectId>>) -> Memo<Listed> {
    let shelf = prefs.memo(|p| (p.working_shelf, p.folder_mode));
    let due = RwSignal::new(0_u32);
    let listed = Memo::new(move |before: Option<&Listed>| {
        due.track();
        let threads = shell.threads.get();
        let threads: Vec<_> = threads.values().map(|thread| thread.read()).collect();
        let filter = filter.read();
        let (working_shelf, folders) = shelf.get();
        let options = Options {
            working_shelf,
            folders,
            filter: &filter,
        };
        let none = Listed::default();
        let threads = threads.iter().map(|thread| &**thread);
        list(
            threads,
            &options,
            before.unwrap_or(&none),
            crate::clock::now(),
        )
    });
    Effect::new(move || {
        let next = listed.with(|listed| listed.leaving.values().min().copied());
        let Some(next) = next else { return };
        let wait = u64::try_from(next - crate::clock::now()).unwrap_or(0) + 20;
        let again = move || due.update(|due| *due = due.wrapping_add(1));
        if let Ok(timer) = set_timeout_with_handle(again, Duration::from_millis(wait)) {
            on_cleanup(move || timer.clear());
        }
    });
    listed
}

/// What shows of a shelf: all of it, or the open thread alone while it is closed.
pub fn on_shelf(ids: &[ThreadId], open: bool, current: Option<&ThreadId>) -> Vec<ThreadId> {
    if open {
        return ids.to_vec();
    }
    ids.iter()
        .filter(|id| Some(*id) == current)
        .cloned()
        .collect()
}

/// The first `most` of a list, and the open thread wherever it is.
pub fn first(ids: &[ThreadId], most: usize, current: Option<&ThreadId>) -> Vec<ThreadId> {
    let (shown, rest) = ids.split_at(most.min(ids.len()));
    let mut shown = shown.to_vec();
    shown.extend(rest.iter().find(|id| Some(*id) == current).cloned());
    shown
}

/// One project of folder mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub id: ProjectId,
    pub threads: Vec<ThreadId>,
}

/// The active threads under their projects. Pinned projects come first.
pub fn folders(
    projects: &[Project],
    active: &[ThreadId],
    thread: impl Fn(&ThreadId) -> Option<(ProjectId, Millis)>,
    filter: &BTreeSet<ProjectId>,
    order: ProjectOrder,
) -> Vec<Folder> {
    let mut by_project: HashMap<ProjectId, (Millis, Vec<ThreadId>)> = HashMap::new();
    for id in active {
        if let Some((project, at)) = thread(id) {
            let (latest, ids) = by_project.entry(project).or_default();
            *latest = (*latest).max(at);
            ids.push(id.clone());
        }
    }
    let mut found: Vec<(&Project, Millis, Vec<ThreadId>)> = projects
        .iter()
        .filter(|project| filter.is_empty() || filter.contains(&project.id))
        .map(|project| {
            let (latest, ids) = by_project.remove(&project.id).unwrap_or_default();
            (project, latest.max(project.created_at), ids)
        })
        .collect();
    match order {
        ProjectOrder::Activity => found.sort_by_key(|(_, latest, _)| Reverse(*latest)),
        ProjectOrder::Created => found.sort_by_key(|(project, ..)| Reverse(project.created_at)),
        ProjectOrder::Manual => {}
    }
    found.sort_by_key(|(project, ..)| !project.pinned);
    found
        .into_iter()
        .map(|(project, _, threads)| Folder {
            id: project.id.clone(),
            threads,
        })
        .collect()
}

/// The shelves that are open, and how far the last one goes.
#[derive(Clone, Debug)]
pub struct Opened<'a> {
    pub shelves: &'a BTreeSet<Shelf>,
    pub settled: usize,
    pub current: Option<&'a ThreadId>,
}

/// The rows on screen from top to bottom, `active` as the list or the folders show it.
pub fn visible(sections: &Sections, active: &[ThreadId], opened: &Opened<'_>) -> Vec<ThreadId> {
    let shelf = |ids: &[ThreadId], shelf: Shelf| {
        on_shelf(ids, opened.shelves.contains(&shelf), opened.current)
    };
    let mut rows = sections.pinned.clone();
    rows.extend_from_slice(active);
    rows.extend(shelf(&sections.working, Shelf::Working));
    rows.extend(shelf(&sections.snoozed, Shelf::Snoozed));
    rows.extend(first(
        &shelf(&sections.settled, Shelf::Settled),
        opened.settled,
        opened.current,
    ));
    rows
}

/// The thread `step` rows after `current`, going round. Without a current one, the first or
/// the last. `None` when there is nowhere else to go.
pub fn neighbour(rows: &[ThreadId], current: Option<&ThreadId>, step: isize) -> Option<ThreadId> {
    let at = current.and_then(|current| rows.iter().position(|id| id == current));
    let Some(at) = at else {
        let end = if step < 0 { rows.last() } else { rows.first() };
        return end.cloned();
    };
    let next = (at as isize + step).rem_euclid(rows.len() as isize) as usize;
    (next != at).then(|| rows[next].clone())
}

/// Where to go once the open thread and others were put aside: the next card, else the one
/// above.
pub fn after_leaving(
    cards: &[ThreadId],
    current: &ThreadId,
    gone: &BTreeSet<ThreadId>,
) -> Option<ThreadId> {
    let at = cards.iter().position(|id| id == current).unwrap_or(0);
    let stays = |id: &&ThreadId| *id != current && !gone.contains(id);
    let below = cards[at.min(cards.len())..].iter().find(stays);
    below
        .or_else(|| cards[..at.min(cards.len())].iter().rev().find(stays))
        .cloned()
}

/// Every row from `anchor` to `to`, whichever comes first.
pub fn range(rows: &[ThreadId], anchor: Option<&ThreadId>, to: &ThreadId) -> Vec<ThreadId> {
    let at = |id: &ThreadId| rows.iter().position(|row| row == id);
    match (anchor.and_then(at), at(to)) {
        (Some(from), Some(to)) => rows[from.min(to)..=from.max(to)].to_vec(),
        _ => vec![to.clone()],
    }
}

/// What a thread is doing, in the corner of its row. Nothing to say shows the time instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    Approval,
    Input,
    SettingUp,
    Working,
    /// Commands or agents left behind still run.
    Waiting,
    Limited,
    Failed,
    Woke,
    Done,
}

impl Label {
    pub fn of(thread: &Thread) -> Option<Self> {
        Some(match thread.status {
            ThreadStatus::NeedsApproval => Self::Approval,
            ThreadStatus::NeedsAnswer => Self::Input,
            ThreadStatus::Starting if thread.reason == Some(StatusReason::SettingUp) => {
                Self::SettingUp
            }
            ThreadStatus::Starting | ThreadStatus::Running => Self::Working,
            _ if thread.is_working() => Self::Waiting,
            ThreadStatus::Failed
                if matches!(thread.reason, Some(StatusReason::UsageLimited { .. })) =>
            {
                Self::Limited
            }
            // Seen or not, until it works again or is put away.
            ThreadStatus::Failed if thread.settled_at.is_none() => Self::Failed,
            _ if thread.has_woken() => Self::Woke,
            _ if thread.is_done() => Self::Done,
            _ => return None,
        })
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Approval => t!("Approval", "Autorisation"),
            Self::Input => t!("Input", "Réponse"),
            Self::SettingUp => t!("Setting up", "Préparation"),
            Self::Working => t!("Working", "En cours"),
            // No turn is open, yet the thread works.
            Self::Waiting => t!("Working", "En cours"),
            Self::Limited => t!("Limited", "Limité"),
            Self::Failed => common::FAILED.get(),
            Self::Woke => t!("Woke", "Réveillé"),
            Self::Done => common::DONE.get(),
        }
    }

    /// Whether it goes with how long it has lasted.
    pub fn is_timed(self) -> bool {
        matches!(self, Self::SettingUp | Self::Working | Self::Waiting)
    }

    /// The thread waits for the user.
    pub fn needs_user(self) -> bool {
        matches!(self, Self::Approval | Self::Input)
    }
}

/// Whether a row steps back: nothing in it asks to be read.
pub fn recedes(thread: &Thread) -> bool {
    match Label::of(thread) {
        Some(Label::SettingUp | Label::Working | Label::Waiting) => true,
        // Read once, those are known about.
        Some(Label::Approval | Label::Failed) => !thread.is_unread(),
        Some(_) => false,
        None => true,
    }
}

/// The dot of a closed folder: the most pressing of its threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Dot {
    NeedsYou,
    Failed,
    Limited,
    Done,
    Working,
}

impl Dot {
    pub fn of(thread: &Thread) -> Option<Self> {
        Some(match Label::of(thread)? {
            Label::Approval | Label::Input => Self::NeedsYou,
            Label::Failed => Self::Failed,
            Label::Limited => Self::Limited,
            Label::Done | Label::Woke => Self::Done,
            Label::SettingUp | Label::Working | Label::Waiting => Self::Working,
        })
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::NeedsYou => t!("needs you", "action requise"),
            Self::Failed => t!("failed", "échec"),
            Self::Limited => t!("limited", "limité"),
            Self::Done => t!("done", "terminé"),
            Self::Working => t!("working", "en cours"),
        }
    }
}

/// `Shop` or `these projects`, for the texts of an empty list.
pub fn filter_name(names: &[String]) -> String {
    match names {
        [one] => one.clone(),
        _ => t!("these projects", "ces projets").into(),
    }
}

/// Title of the browser tab. The number of threads waiting for the user comes first, where
/// it stays readable in a narrow tab.
pub fn page_title(waiting: usize, screen: Option<&str>) -> String {
    let count = match waiting {
        0 => String::new(),
        n => format!("({n}) "),
    };
    match screen.map(str::trim).filter(|title| !title.is_empty()) {
        Some(title) => format!("{count}{title} · {PRODUCT}"),
        None => format!("{count}{PRODUCT}"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn project(id: &str, position: i64) -> Project {
        Project {
            id: id.into(),
            name: format!("Project {id}"),
            path: format!("/{id}"),
            is_git: true,
            default_branch: None,
            missing: false,
            pinned: false,
            position,
            created_at: 0,
            default_config: None,
            default_workspace: None,
            actions: Vec::new(),
            scratch: false,
            agent_browser: None,
        }
    }

    pub(crate) fn thread(id: &str, project: &str) -> Thread {
        let workspace = Workspace {
            kind: WorkspaceKind::Local,
            path: "/srv".into(),
            branch: None,
            base_branch: None,
            borrowed: false,
        };
        let config = Settings::default().default_config;
        Thread::new(
            id.into(),
            project.into(),
            format!("Thread {id}"),
            config,
            workspace,
            0,
        )
    }

    fn ids(list: &[&str]) -> Vec<ThreadId> {
        list.iter().map(|id| ThreadId::from(*id)).collect()
    }

    fn sort(threads: &[Thread], before: &Listed, now: Millis) -> Listed {
        let filter = BTreeSet::new();
        let options = Options {
            working_shelf: true,
            folders: false,
            filter: &filter,
        };
        list(threads, &options, before, now)
    }

    fn sections(threads: &[Thread]) -> Sections {
        sort(threads, &Listed::default(), 1_000_000).sections
    }

    fn working(id: &str) -> Thread {
        let mut thread = thread(id, "p");
        thread.status = ThreadStatus::Running;
        thread
    }

    #[test]
    fn the_first_section_that_fits_wins() {
        let mut snoozed = thread("snoozed", "p");
        snoozed.pinned = true;
        snoozed.settled_at = Some(1);
        snoozed.snoozed_until = Some(9);
        let mut settled = working("settled");
        settled.pinned = true;
        settled.settled_at = Some(1);
        let mut pinned = working("pinned");
        pinned.pinned = true;
        let mut archived = thread("archived", "p");
        archived.archived_at = Some(1);
        let mut child = working("child");
        child.origin = Some(ThreadOrigin {
            kind: OriginKind::Delegate,
            thread_id: Some("pinned".into()),
        });
        let mut waiting = thread("waiting", "p");
        waiting.status = ThreadStatus::NeedsApproval;
        let all = [
            snoozed,
            settled,
            pinned,
            archived,
            child,
            waiting,
            working("busy"),
        ];
        let found = sections(&all);
        assert_eq!(found.snoozed, ids(&["snoozed"]));
        assert_eq!(found.settled, ids(&["settled"]));
        assert_eq!(found.pinned, ids(&["pinned"]));
        assert_eq!(found.working, ids(&["busy"]));
        assert_eq!(found.active, ids(&["waiting"]));
        assert!(!found.has_no_cards());
        assert!(sections(&[]).is_empty());
    }

    #[test]
    fn the_shelf_and_the_filter_are_choices() {
        let threads = [working("a"), thread("b", "q")];
        let only = |project: &str| BTreeSet::from([ProjectId::from(project)]);
        let list = |working_shelf, folders, filter: BTreeSet<ProjectId>| {
            let options = Options {
                working_shelf,
                folders,
                filter: &filter,
            };
            list(&threads, &options, &Listed::default(), 0).sections
        };
        assert_eq!(list(true, false, only("q")).active, ids(&["b"]));
        assert!(list(true, false, only("q")).working.is_empty());
        assert_eq!(list(false, false, only("p")).active, ids(&["a"]));
        assert_eq!(list(true, true, only("p")).active, ids(&["a"]));
        assert!(list(true, false, only("gone")).is_empty());
    }

    #[test]
    fn a_thread_that_stopped_stays_two_seconds() {
        let now = 1_000_000;
        let before = sort(&[working("t")], &Listed::default(), now);
        let mut done = thread("t", "p");
        done.last_turn_ended_at = Some(now);
        let done = [done];
        let after = sort(&done, &before, now);
        assert_eq!(after.sections.working, ids(&["t"]));
        assert_eq!(after.leaving[&"t".into()], now + STAY);
        // Another change in between does not make it stay longer.
        let later = sort(&done, &after, now + 1_000);
        assert_eq!(later.leaving[&"t".into()], now + STAY);
        let end = sort(&done, &later, now + STAY);
        assert!(end.leaving.is_empty());
        assert_eq!(end.sections.active, ids(&["t"]));
        // It does not come back on its own.
        assert_eq!(sort(&done, &end, now + STAY).sections.active, ids(&["t"]));
    }

    #[test]
    fn old_news_and_questions_leave_the_shelf_at_once() {
        let now = 1_000_000;
        let before = sort(&[working("t")], &Listed::default(), now);
        let mut done = thread("t", "p");
        for (end, stays) in [(now - OLD_END, true), (now - OLD_END - 1, false)] {
            done.last_turn_ended_at = Some(end);
            let after = sort(std::slice::from_ref(&done), &before, now);
            assert_eq!(!after.leaving.is_empty(), stays, "{end}");
        }
        done.last_turn_ended_at = Some(now);
        done.status = ThreadStatus::NeedsAnswer;
        let after = sort(std::slice::from_ref(&done), &before, now);
        assert_eq!(after.sections.active, ids(&["t"]));
    }

    #[test]
    fn each_section_has_its_order() {
        let with = |id: &str, change: fn(&mut Thread)| {
            let mut thread = thread(id, "p");
            change(&mut thread);
            thread
        };
        let found = sections(&[
            with("w1", |t| {
                t.status = ThreadStatus::Running;
                t.last_user_message_at = Some(1);
            }),
            with("w2", |t| {
                t.status = ThreadStatus::Running;
                t.last_user_message_at = Some(2);
            }),
            with("late", |t| t.snoozed_until = Some(SNOOZE_FOREVER)),
            with("soon", |t| t.snoozed_until = Some(5)),
            with("old", |t| t.settled_at = Some(5)),
            with("b-new", |t| t.settled_at = Some(6)),
            with("a-new", |t| t.settled_at = Some(6)),
            with("a1", |t| t.unsettled_at = Some(5)),
            with("a2", |t| t.last_turn_ended_at = Some(6)),
        ]);
        assert_eq!(found.working, ids(&["w2", "w1"]));
        assert_eq!(found.snoozed, ids(&["soon", "late"]));
        assert_eq!(found.settled, ids(&["a-new", "b-new", "old"]));
        assert_eq!(found.active, ids(&["a2", "a1"]));
    }

    #[test]
    fn a_closed_shelf_keeps_the_open_thread() {
        let all = ids(&["a", "b", "c"]);
        let b = ThreadId::from("b");
        assert_eq!(on_shelf(&all, true, None), all);
        assert_eq!(on_shelf(&all, false, Some(&b)), ids(&["b"]));
        assert!(on_shelf(&all, false, None).is_empty());
        let c = ThreadId::from("c");
        assert_eq!(first(&all, 2, None), ids(&["a", "b"]));
        assert_eq!(first(&all, 2, Some(&c)), all);
        assert_eq!(first(&all, 1, Some(&c)), ids(&["a", "c"]));
        assert_eq!(first(&all, 3, Some(&c)), all);
        assert_eq!(first(&[], 3, Some(&c)), ids(&[]));
    }

    #[test]
    fn rows_follow_what_is_open() {
        let sections = Sections {
            pinned: ids(&["p"]),
            active: ids(&["a"]),
            working: ids(&["w"]),
            snoozed: ids(&["z"]),
            settled: ids(&["s1", "s2"]),
        };
        let current = ThreadId::from("z");
        let mut opened = Opened {
            shelves: &BTreeSet::new(),
            settled: 1,
            current: Some(&current),
        };
        assert_eq!(
            visible(&sections, &sections.active, &opened),
            ids(&["p", "a", "z"])
        );
        let all = BTreeSet::from([Shelf::Working, Shelf::Settled]);
        opened.shelves = &all;
        assert_eq!(
            visible(&sections, &sections.active, &opened),
            ids(&["p", "a", "w", "z", "s1"])
        );
    }

    #[test]
    fn neighbours_go_round() {
        let rows = ids(&["a", "b", "c"]);
        let step = |current: &str, step| neighbour(&rows, Some(&current.into()), step);
        assert_eq!(step("a", 1), Some("b".into()));
        assert_eq!(step("c", 1), Some("a".into()));
        assert_eq!(step("a", -1), Some("c".into()));
        assert_eq!(step("gone", 1), Some("a".into()));
        assert_eq!(neighbour(&rows, None, -1), Some("c".into()));
        assert_eq!(neighbour(&rows[..1], Some(&"a".into()), 1), None);
        assert_eq!(neighbour(&[], None, 1), None);
    }

    #[test]
    fn leaving_goes_down_then_up() {
        let cards = ids(&["a", "b", "c"]);
        let go = |current: &str, gone: &[&str]| {
            after_leaving(&cards, &current.into(), &ids(gone).into_iter().collect())
        };
        assert_eq!(go("a", &["a"]), Some("b".into()));
        assert_eq!(go("a", &["a", "b"]), Some("c".into()));
        assert_eq!(go("c", &["c"]), Some("b".into()));
        assert_eq!(go("b", &["a", "b", "c"]), None);
        // Not among the cards: a settled thread that is archived.
        assert_eq!(go("x", &["x"]), Some("a".into()));
        assert_eq!(after_leaving(&[], &"a".into(), &BTreeSet::new()), None);
    }

    #[test]
    fn a_range_goes_both_ways() {
        let rows = ids(&["a", "b", "c"]);
        let to = |from: Option<&str>, to: &str| {
            let from = from.map(ThreadId::from);
            range(&rows, from.as_ref(), &to.into())
        };
        assert_eq!(to(Some("a"), "c"), rows);
        assert_eq!(to(Some("c"), "b"), ids(&["b", "c"]));
        assert_eq!(to(Some("b"), "b"), ids(&["b"]));
        assert_eq!(to(None, "b"), ids(&["b"]));
        assert_eq!(to(Some("gone"), "b"), ids(&["b"]));
    }

    #[test]
    fn labels_by_urgency() {
        let labelled = |change: fn(&mut Thread)| {
            let mut thread = thread("t", "p");
            thread.last_turn_ended_at = Some(5);
            change(&mut thread);
            (Label::of(&thread), recedes(&thread))
        };
        let read = |t: &mut Thread| t.last_visited_at = Some(5);
        assert_eq!(labelled(|_| {}), (None, true));
        assert_eq!(
            labelled(|t| t.status = ThreadStatus::NeedsApproval),
            (Some(Label::Approval), false)
        );
        assert_eq!(
            labelled(|t| {
                t.status = ThreadStatus::NeedsApproval;
                t.last_visited_at = Some(5);
            }),
            (Some(Label::Approval), true)
        );
        assert_eq!(
            labelled(|t| {
                t.status = ThreadStatus::NeedsAnswer;
                t.last_visited_at = Some(5);
            }),
            (Some(Label::Input), false)
        );
        assert_eq!(
            labelled(|t| t.status = ThreadStatus::Starting).0,
            Some(Label::Working)
        );
        assert_eq!(
            labelled(|t| {
                t.status = ThreadStatus::Starting;
                t.reason = Some(StatusReason::SettingUp);
            }),
            (Some(Label::SettingUp), true)
        );
        assert_eq!(
            labelled(|t| t.reason = Some(StatusReason::Background {
                count: 1,
                quiet: false,
            })),
            (Some(Label::Waiting), true)
        );
        assert_eq!(
            labelled(|t| {
                t.status = ThreadStatus::Failed;
                t.reason = Some(StatusReason::UsageLimited { resets_at: None });
            })
            .0,
            Some(Label::Limited)
        );
        assert_eq!(
            labelled(|t| t.status = ThreadStatus::Failed),
            (Some(Label::Failed), false)
        );
        assert_eq!(
            labelled(|t| {
                t.status = ThreadStatus::Failed;
                t.last_visited_at = Some(5);
            }),
            (Some(Label::Failed), true)
        );
        assert_eq!(
            labelled(|t| {
                t.status = ThreadStatus::Failed;
                t.settled_at = Some(6);
            }),
            (None, true)
        );
        assert_eq!(
            labelled(|t| t.woke_at = Some(6)),
            (Some(Label::Woke), false)
        );
        let mut done = thread("t", "p");
        done.last_turn_ended_at = Some(5);
        done.last_turn_outcome = Some(TurnOutcome::Completed);
        assert_eq!(Label::of(&done), Some(Label::Done));
        read(&mut done);
        assert_eq!((Label::of(&done), recedes(&done)), (None, true));
    }

    #[test]
    fn folders_keep_the_order_asked_for() {
        let mut projects = vec![project("a", 1), project("b", 2), project("c", 3)];
        projects[2].created_at = 7;
        let active = ids(&["b1", "a1", "b2", "lost"]);
        let find = |id: &ThreadId| match id.as_str() {
            "a1" => Some(("a".into(), 5)),
            "b1" => Some(("b".into(), 9)),
            "b2" => Some(("b".into(), 2)),
            _ => None,
        };
        let order = |projects: &[Project], order, filter: &BTreeSet<ProjectId>| {
            folders(projects, &active, find, filter, order)
                .into_iter()
                .map(|folder| (folder.id.to_string(), folder.threads.len()))
                .collect::<Vec<_>>()
        };
        let named = |list: [(&str, usize); 3]| list.map(|(id, n)| (id.to_owned(), n)).to_vec();
        let all = BTreeSet::new();
        assert_eq!(
            order(&projects, ProjectOrder::Activity, &all),
            named([("b", 2), ("c", 0), ("a", 1)])
        );
        assert_eq!(
            order(&projects, ProjectOrder::Created, &all),
            named([("c", 0), ("a", 1), ("b", 2)])
        );
        projects[1].pinned = true;
        assert_eq!(
            order(&projects, ProjectOrder::Manual, &all),
            named([("b", 2), ("a", 1), ("c", 0)])
        );
        let only = BTreeSet::from([ProjectId::from("a")]);
        assert_eq!(
            order(&projects, ProjectOrder::Manual, &only),
            [("a".to_owned(), 1)]
        );
    }

    #[test]
    fn a_closed_folder_shows_the_most_pressing() {
        let mut asks = thread("a", "p");
        asks.status = ThreadStatus::NeedsAnswer;
        let dots = [working("w"), asks, thread("i", "p")];
        assert_eq!(dots.iter().filter_map(Dot::of).min(), Some(Dot::NeedsYou));
        assert_eq!(Dot::of(&dots[2]), None);
        let mut limited = thread("l", "p");
        limited.status = ThreadStatus::Failed;
        limited.reason = Some(StatusReason::UsageLimited { resets_at: None });
        assert_eq!(Dot::of(&limited), Some(Dot::Limited));
        let mut failed = thread("f", "p");
        failed.status = ThreadStatus::Failed;
        assert_eq!(Dot::of(&failed).min(Dot::of(&limited)), Some(Dot::Failed));
    }

    #[test]
    fn titles_put_the_count_first() {
        assert_eq!(page_title(0, None), PRODUCT);
        assert_eq!(page_title(0, Some("Usage")), format!("Usage · {PRODUCT}"));
        assert_eq!(page_title(2, Some("Fix")), format!("(2) Fix · {PRODUCT}"));
        assert_eq!(page_title(1, None), format!("(1) {PRODUCT}"));
        assert_eq!(filter_name(&["Shop".into()]), "Shop");
        assert_eq!(filter_name(&["A".into(), "B".into()]), "these projects");
    }
}
