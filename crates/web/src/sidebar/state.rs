//! What the sidebar remembers while the page is open, reachable from every screen.

use super::drag::Drag;
use super::undo::Undo;
use crate::app::App;
use crate::prefs::Prefs;
use crate::sessions::Offer;
use crate::state::shell::Shell;
use crate::state::sidebar::{self as rows, Folder, Listed, Opened, SETTLED_FIRST};
use leptos::prelude::*;
use rustycrew_proto::{ProjectId, ThreadId};
use std::collections::BTreeSet;

/// `Copy`, like the app that holds it.
#[derive(Clone, Copy)]
pub struct SidebarState {
    /// Only threads of these projects are listed. Empty for all.
    pub filter: Memo<BTreeSet<ProjectId>>,
    pub listed: Memo<Listed>,
    /// The active threads by project, in folder mode.
    pub folders: Memo<Option<Vec<Folder>>>,
    /// Folders that show all their threads.
    pub unfolded: RwSignal<BTreeSet<ProjectId>>,
    /// How many settled threads are listed.
    pub settled_shown: RwSignal<usize>,
    /// Text of the search field.
    pub query: RwSignal<String>,
    pub selected: RwSignal<BTreeSet<ThreadId>>,
    /// Where a range of selected rows starts.
    pub anchor: RwSignal<Option<ThreadId>>,
    /// Threads the snooze dialog is open for.
    pub snoozing: RwSignal<Option<Vec<ThreadId>>>,
    /// Threads whose title is being written again.
    pub retitling: RwSignal<BTreeSet<ThreadId>>,
    /// The rows numbered while Ctrl or Cmd is held, in the order they had then.
    pub jumps: RwSignal<Option<Vec<ThreadId>>>,
    pub undo: Undo,
    /// Past sessions of projects that were just added.
    pub offers: RwSignal<Vec<Offer>>,
    /// The row being moved.
    pub drag: RwSignal<Option<Drag>>,
}

impl SidebarState {
    pub fn new(shell: Shell, prefs: Prefs) -> Self {
        let filter = rows::filter(shell, prefs);
        let listed = rows::follow(shell, prefs, filter);
        let order = prefs.memo(|p| p.folder_mode.then_some(p.project_order));
        let folders = Memo::new(move |_| {
            let order = order.get()?;
            let filter = filter.read();
            let find = |id: &ThreadId| {
                let thread = shell.threads.with(|threads| threads.get(id).cloned())?;
                Some(thread.with(|t| (t.project_id.clone(), t.last_activity_at)))
            };
            let mut projects = shell.projects.get();
            let scratch = shell.scratch.get();
            let aside = scratch.as_ref().map(|scratch| scratch.id.clone());
            projects.extend(scratch);
            let mut folders = listed.with(|listed| {
                rows::folders(&projects, &listed.sections.active, find, &filter, order)
            });
            // Threads without a project only take room when there are any.
            folders
                .retain(|folder| !folder.threads.is_empty() || Some(&folder.id) != aside.as_ref());
            Some(folders)
        });
        Self {
            filter,
            listed,
            folders,
            unfolded: RwSignal::new(BTreeSet::new()),
            settled_shown: RwSignal::new(SETTLED_FIRST),
            query: RwSignal::new(String::new()),
            selected: RwSignal::new(BTreeSet::new()),
            anchor: RwSignal::new(None),
            snoozing: RwSignal::new(None),
            retitling: RwSignal::new(BTreeSet::new()),
            jumps: RwSignal::new(None),
            undo: Undo::new(),
            offers: RwSignal::new(Vec::new()),
            drag: RwSignal::new(None),
        }
    }

    pub fn clear_selection(&self) {
        if self
            .selected
            .with_untracked(|selected| !selected.is_empty())
        {
            self.selected.set(BTreeSet::new());
        }
    }
}

/// The rows of a folder that show.
pub fn folder_rows(app: App, folder: &Folder, current: Option<&ThreadId>) -> Vec<ThreadId> {
    let closed = app.prefs.with(|p| p.collapsed.contains(&folder.id));
    let all = app.sidebar.unfolded.with(|open| open.contains(&folder.id));
    let most = match (closed, all) {
        (true, _) => 0,
        (false, true) => folder.threads.len(),
        (false, false) => rows::FOLDER_FIRST,
    };
    rows::first(&folder.threads, most, current)
}

/// The threads on screen from top to bottom, for shortcuts and ranges. Read when needed.
pub fn visible(app: App) -> Vec<ThreadId> {
    untrack(|| {
        let current = app.router.thread();
        let active: Vec<ThreadId> = match app.sidebar.folders.get() {
            Some(folders) => folders
                .iter()
                .flat_map(|folder| folder_rows(app, folder, current.as_ref()))
                .collect(),
            None => app.sidebar.listed.with(|l| l.sections.active.clone()),
        };
        app.prefs.with(|prefs| {
            let opened = Opened {
                shelves: &prefs.shelves_open,
                settled: app.sidebar.settled_shown.get(),
                current: current.as_ref(),
            };
            app.sidebar
                .listed
                .with(|listed| rows::visible(&listed.sections, &active, &opened))
        })
    })
}
