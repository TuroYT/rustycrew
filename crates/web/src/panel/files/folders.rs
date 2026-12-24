//! The folders of a workspace, listed as they are opened. What was listed, and which were
//! open, outlives the tab.

use crate::app::App;
use crate::panel::tree::{Kind, TreeRow, parents};
use crate::panel::{Load, workspace_changes};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::FilesList;
use rustycrew_proto::{DirEntry, RpcError, ThreadId};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Entries of one folder shown at first, and added by each "Show more".
const PAGE: usize = 400;

/// Folder path to its entries. The workspace itself is the empty path.
type Listings = BTreeMap<String, Load<Vec<DirEntry>>>;

/// Folders first, then by name whatever the case.
fn sort(entries: &mut [DirEntry]) {
    entries.sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
}

/// The rows on screen, top to bottom.
fn flatten(
    listings: &Listings,
    open: &BTreeSet<String>,
    shown: &BTreeMap<String, usize>,
) -> Vec<TreeRow> {
    let mut rows = Vec::new();
    push_folder("", 0, listings, open, shown, &mut rows);
    rows
}

fn push_folder(
    folder: &str,
    depth: usize,
    listings: &Listings,
    open: &BTreeSet<String>,
    shown: &BTreeMap<String, usize>,
    rows: &mut Vec<TreeRow>,
) {
    let message = |kind| TreeRow {
        path: folder.to_owned(),
        name: String::new(),
        depth,
        kind,
    };
    let entries = match listings.get(folder) {
        None | Some(Load::Waiting) => return rows.push(message(Kind::Waiting)),
        Some(Load::Failed(RpcError { message: text, .. })) => {
            return rows.push(message(Kind::Failed(text.clone())));
        }
        Some(Load::Ready(entries)) => entries,
    };
    if entries.is_empty() {
        rows.push(message(Kind::Nothing));
    }
    let limit = shown.get(folder).copied().unwrap_or(PAGE);
    for entry in entries.iter().take(limit) {
        let is_open = entry.is_dir && open.contains(&entry.path);
        rows.push(TreeRow {
            path: entry.path.clone(),
            name: entry.name.clone(),
            depth,
            kind: if entry.is_dir {
                Kind::Folder { open: is_open }
            } else {
                Kind::File
            },
        });
        if is_open {
            push_folder(&entry.path, depth + 1, listings, open, shown, rows);
        }
    }
    if entries.len() > limit {
        rows.push(message(Kind::More(entries.len() - limit)));
    }
}

/// What a thread's folders look like, on screen or not.
#[derive(Clone, Default)]
struct Kept {
    listings: ArcRwSignal<Listings>,
    expanded: ArcRwSignal<BTreeSet<String>>,
    /// How many entries of a folder show, once more than [`PAGE`].
    shown: ArcRwSignal<BTreeMap<String, usize>>,
}

thread_local! {
    static KEPT: RefCell<HashMap<ThreadId, Kept>> = RefCell::default();
}

/// `Copy`: hand it to the rows.
#[derive(Clone, Copy)]
pub struct Folders {
    pub app: App,
    pub thread_id: StoredValue<ThreadId>,
    listings: RwSignal<Listings>,
    expanded: RwSignal<BTreeSet<String>>,
    shown: RwSignal<BTreeMap<String, usize>>,
    /// Folders being listed.
    asking: RwSignal<usize>,
}

impl Folders {
    pub fn new(app: App, thread_id: &ThreadId) -> Self {
        let kept = KEPT.with_borrow_mut(|kept| kept.entry(thread_id.clone()).or_default().clone());
        let folders = Self {
            app,
            thread_id: StoredValue::new(thread_id.clone()),
            listings: kept.listings.into(),
            expanded: kept.expanded.into(),
            shown: kept.shown.into(),
            asking: RwSignal::new(0),
        };
        let revision = workspace_changes(app, thread_id);
        Effect::new(move || {
            if revision.get() != 0 {
                folders.refresh();
            }
        });
        folders
    }

    /// The rows on screen. Tracked.
    pub fn rows(self) -> Vec<TreeRow> {
        self.listings.with(|listings| {
            self.expanded
                .with(|open| self.shown.with(|shown| flatten(listings, open, shown)))
        })
    }

    /// Tracked.
    pub fn is_asking(self) -> bool {
        self.asking.get() > 0
    }

    /// Whether some folder is open. Tracked.
    pub fn is_any_open(self) -> bool {
        self.expanded.with(|open| !open.is_empty())
    }

    /// Whether the workspace has folders at its top. Tracked.
    pub fn has_folders(self) -> bool {
        self.listings.with(|listings| match listings.get("") {
            Some(Load::Ready(entries)) => entries.iter().any(|entry| entry.is_dir),
            _ => false,
        })
    }

    /// The entries of one folder, asked for when they are not known. Tracked.
    pub fn entries(self, folder: &str) -> Load<Vec<DirEntry>> {
        let known = self.listings.with(|listings| listings.get(folder).cloned());
        known.unwrap_or(Load::Waiting)
    }

    /// Lists a folder unless its entries are known.
    pub fn need(self, folder: &str) {
        let known = self
            .listings
            .with_untracked(|listings| matches!(listings.get(folder), Some(Load::Ready(_))));
        if !known {
            self.list(folder.to_owned());
        }
    }

    /// Opens the folders a file is in.
    pub fn reveal(self, path: &str) {
        let parents = parents(path);
        let missing = |open: &BTreeSet<String>| parents.iter().any(|folder| !open.contains(folder));
        if self.expanded.with_untracked(missing) {
            self.expanded.update(|open| open.extend(parents));
            self.read_missing();
        }
    }

    pub fn toggle(self, folder: &str) {
        self.expanded.update(|open| {
            if !open.remove(folder) {
                open.insert(folder.to_owned());
            }
        });
        self.read_missing();
    }

    /// Closes every folder, or opens those at the top when none is open.
    pub fn toggle_all(self) {
        if untrack(|| self.is_any_open()) {
            self.expanded.set(BTreeSet::new());
            return;
        }
        let top = match untrack(|| self.entries("")) {
            Load::Ready(entries) => entries,
            _ => return,
        };
        let folders = top.into_iter().filter(|entry| entry.is_dir);
        self.expanded.set(folders.map(|entry| entry.path).collect());
        self.read_missing();
    }

    /// Shows more entries of a folder, or tries again to read it.
    pub fn more(self, folder: String) {
        let failed = self
            .listings
            .with_untracked(|listings| matches!(listings.get(&folder), Some(Load::Failed(_))));
        if failed {
            self.list(folder);
        } else {
            self.shown
                .update(|shown| *shown.entry(folder).or_insert(PAGE) += PAGE);
        }
    }

    /// Lists the open folders again. Closed ones are read anew when opened.
    pub fn refresh(self) {
        let wanted = self.wanted();
        self.listings
            .update(|listings| listings.retain(|folder, _| wanted.contains(folder)));
        for folder in wanted {
            self.list(folder);
        }
    }

    /// Lists the open folders that were not, or that could not be.
    fn read_missing(self) {
        for folder in self.wanted() {
            self.need(&folder);
        }
    }

    fn wanted(self) -> Vec<String> {
        self.expanded.with_untracked(|open| {
            std::iter::once(String::new())
                .chain(open.iter().cloned())
                .collect()
        })
    }

    fn list(self, folder: String) {
        self.listings.update(|listings| {
            let known = listings.entry(folder.clone()).or_insert(Load::Waiting);
            if matches!(known, Load::Failed(_)) {
                *known = Load::Waiting;
            }
        });
        self.asking.update(|count| *count += 1);
        let reply = self.app.net.call(FilesList {
            thread_id: self.thread_id.get_value(),
            path: folder.clone(),
        });
        // Kept by the thread, not by the tab: an answer that comes late is still good.
        let id = self.thread_id.get_value();
        let listings = KEPT.with_borrow(|kept| kept.get(&id).map(|kept| kept.listings.clone()));
        spawn_local(async move {
            let reply = reply.await.map(|mut entries| {
                sort(&mut entries);
                entries
            });
            let _ = self
                .asking
                .try_update(|count| *count = count.saturating_sub(1));
            let Some(listings) = listings else { return };
            listings.update(|listings| {
                // A connection lost meanwhile is no reason to empty the tree.
                let keeps = matches!(listings.get(&folder), Some(Load::Ready(_)));
                if reply.is_ok() || !keeps || self.app.net.is_live() {
                    listings.insert(folder, Load::from(reply));
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::ErrorCode;

    fn entry(path: &str, is_dir: bool) -> DirEntry {
        DirEntry {
            name: path.rsplit('/').next().unwrap_or(path).into(),
            path: path.into(),
            is_dir,
            is_git: false,
        }
    }

    fn sample() -> (Listings, BTreeSet<String>) {
        let listings = Listings::from([
            (
                String::new(),
                Load::Ready(vec![
                    entry("src", true),
                    entry("tmp", true),
                    entry("a.md", false),
                ]),
            ),
            (
                "src".into(),
                Load::Ready(vec![entry("src/ui", true), entry("src/lib.rs", false)]),
            ),
            ("tmp".into(), Load::Ready(vec![])),
        ]);
        (listings, BTreeSet::from(["src".into(), "tmp".into()]))
    }

    fn paths(rows: &[TreeRow]) -> Vec<(&str, usize)> {
        rows.iter()
            .map(|row| (row.path.as_str(), row.depth))
            .collect()
    }

    #[test]
    fn open_folders_show_their_entries_in_place() {
        let (listings, open) = sample();
        let rows = flatten(&listings, &open, &BTreeMap::new());
        let expected = [
            ("src", 0),
            ("src/ui", 1),
            ("src/lib.rs", 1),
            ("tmp", 0),
            ("tmp", 1),
            ("a.md", 0),
        ];
        assert_eq!(paths(&rows), expected);
        assert_eq!(rows[4].kind, Kind::Nothing);
    }

    #[test]
    fn unread_and_unreadable_folders_say_so() {
        let mut listings = Listings::new();
        let none = BTreeSet::new();
        let flat = |listings: &Listings| flatten(listings, &none, &BTreeMap::new());
        assert_eq!(flat(&listings)[0].kind, Kind::Waiting);
        let error = RpcError::new(ErrorCode::NotFound, "gone");
        listings.insert(String::new(), Load::Failed(error));
        assert_eq!(flat(&listings)[0].kind, Kind::Failed("gone".into()));
    }

    #[test]
    fn large_folders_are_cut_at_the_limit() {
        let entries = |n: usize| (0..n).map(|n| entry(&n.to_string(), false)).collect();
        for (total, more) in [(PAGE, None), (PAGE + 1, Some(1))] {
            let listings = Listings::from([(String::new(), Load::Ready(entries(total)))]);
            let rows = flatten(&listings, &BTreeSet::new(), &BTreeMap::new());
            let last = rows.last().map(|row| row.kind.clone());
            assert_eq!(last, Some(more.map_or(Kind::File, Kind::More)));
            let all = BTreeMap::from([(String::new(), PAGE * 2)]);
            assert_eq!(flatten(&listings, &BTreeSet::new(), &all).len(), total);
        }
    }

    #[test]
    fn folders_come_first_and_case_is_ignored() {
        let mut entries = vec![entry("b", false), entry("A", false), entry("Z", true)];
        sort(&mut entries);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Z", "A", "b"]);
    }
}
