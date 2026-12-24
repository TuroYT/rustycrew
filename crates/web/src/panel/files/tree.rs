//! The folders of the workspace, read as they are opened.

use super::Files;
use crate::panel::{Load, drafts};
use crate::ui::{Glyph, Icon, refocus};
use leptos::html;
use leptos::prelude::*;
use leptos::tachys::html::attribute::custom::custom_attribute;
use rustycrew_proto::{DirEntry, RpcError};
use std::collections::{BTreeMap, BTreeSet};
use wasm_bindgen::JsCast;

/// Entries of one folder shown at first, and added by each "Show more".
const PAGE: usize = 400;

/// Folder path to its entries. The workspace itself is the empty path.
pub type Listings = BTreeMap<String, Load<Vec<DirEntry>>>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder {
        open: bool,
    },
    File,
    Waiting,
    Failed(String),
    Nothing,
    /// How many entries are left out.
    More(usize),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TreeRow {
    /// Of the entry, or of the folder a message is about.
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub kind: Kind,
}

impl TreeRow {
    fn is_entry(&self) -> bool {
        matches!(self.kind, Kind::Folder { .. } | Kind::File)
    }
}

/// Folders first, then by name whatever the case.
pub fn sort(entries: &mut [DirEntry]) {
    entries.sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
}

/// The rows on screen, top to bottom.
pub fn flatten(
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

/// `a/b/c.rs` gives `a` and `a/b`.
pub fn parents(path: &str) -> Vec<String> {
    path.match_indices('/')
        .map(|(at, _)| path[..at].to_owned())
        .filter(|parent| !parent.is_empty())
        .collect()
}

/// What a key does in the tree.
#[derive(Debug, PartialEq, Eq)]
enum Move {
    To(String),
    Toggle(String),
}

fn on_arrow(rows: &[TreeRow], current: &str, key: &str) -> Option<Move> {
    let at = rows
        .iter()
        .position(|row| row.is_entry() && row.path == current);
    let go = |row: Option<&TreeRow>| row.map(|row| Move::To(row.path.clone()));
    let Some(at) = at else {
        return go(rows.iter().find(|row| row.is_entry()));
    };
    let before = || rows[..at].iter().rev().filter(|row| row.is_entry());
    let after = || rows[at + 1..].iter().filter(|row| row.is_entry());
    let row = &rows[at];
    let toggle = Move::Toggle(row.path.clone());
    match (key, &row.kind) {
        ("ArrowDown", _) => go(after().next()),
        ("ArrowUp", _) => go(before().next()),
        ("Home", _) => go(rows.iter().find(|row| row.is_entry())),
        ("End", _) => go(rows.iter().rfind(|row| row.is_entry())),
        ("ArrowRight", Kind::Folder { open: false }) => Some(toggle),
        ("ArrowRight", Kind::Folder { open: true }) => {
            go(after().next().filter(|next| next.depth > row.depth))
        }
        ("ArrowLeft", Kind::Folder { open: true }) => Some(toggle),
        ("ArrowLeft", _) => go(before().find(|other| other.depth < row.depth)),
        _ => None,
    }
}

#[component]
pub fn Tree(files: Files) -> impl IntoView {
    let shown = RwSignal::new(BTreeMap::<String, usize>::new());
    let rows = Memo::new(move |_| {
        files.listings.with(|listings| {
            files
                .expanded
                .with(|open| shown.with(|shown| flatten(listings, open, shown)))
        })
    });
    let list = NodeRef::<html::Div>::new();
    let current = RwSignal::new(String::new());
    let tab_stop = Memo::new(move |_| {
        rows.with(|rows| {
            let current = current.get();
            let known = rows.iter().any(|row| row.is_entry() && row.path == current);
            let first = rows.iter().find(|row| row.is_entry());
            if known {
                current
            } else {
                first.map(|row| row.path.clone()).unwrap_or_default()
            }
        })
    });
    let focus = move |path: String| {
        current.set(path.clone());
        let Some(list) = list.get_untracked() else {
            return;
        };
        let Ok(items) = list.query_selector_all("[data-path]") else {
            return;
        };
        let item = (0..items.length())
            .filter_map(|at| items.item(at)?.dyn_into::<web_sys::HtmlElement>().ok())
            .find(|item| item.get_attribute("data-path").as_deref() == Some(&path));
        refocus(item.as_ref());
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.ctrl_key() || event.meta_key() || event.alt_key() {
            return;
        }
        let step = rows
            .with_untracked(|rows| on_arrow(rows, &tab_stop.get_untracked(), event.key().as_str()));
        if let Some(step) = step {
            event.prevent_default();
            match step {
                Move::To(path) => focus(path),
                Move::Toggle(path) => files.toggle(&path),
            }
        }
    };
    let row_view = move |row: TreeRow| {
        let indent = format!("{}px", 8 + row.depth * 14);
        let path = StoredValue::new(row.path.clone());
        let level = (row.depth + 1).to_string();
        let message = |text: String, class: &'static str| {
            view! { <p class=class style:padding-inline-start=indent.clone()>{text}</p> }
        };
        match row.kind {
            Kind::Waiting => message("Loading…".into(), "tree-note").into_any(),
            Kind::Nothing => message("Empty folder".into(), "tree-note").into_any(),
            Kind::Failed(text) => message(text, "tree-note panel-failure").into_any(),
            Kind::More(left) => view! {
                <button
                    type="button" class="tree-row tree-more" style:padding-inline-start=indent
                    on:click=move |_| shown.update(|shown| {
                        *shown.entry(path.get_value()).or_insert(PAGE) += PAGE;
                    })
                >{format!("Show more ({left} left)")}</button>
            }
            .into_any(),
            Kind::Folder { open } => view! {
                <button
                    type="button" class="tree-row" role="treeitem" style:padding-inline-start=indent
                    aria-expanded=open.to_string() data-path=row.path
                    tabindex=move || if path.with_value(|p| *p == tab_stop.get()) { "0" } else { "-1" }
                    on:click=move |_| {
                        current.set(path.get_value());
                        path.with_value(|path| files.toggle(path));
                    }
                    {..custom_attribute("aria-level", level)}
                >
                    <Glyph icon=if open { Icon::ChevronDown } else { Icon::ChevronRight }/>
                    <span class="tree-name">{row.name}</span>
                </button>
            }
            .into_any(),
            Kind::File => {
                let is_open = move || {
                    path.with_value(|path| files.open.with(|o| o.as_ref().is_some_and(|o| o.path == *path)))
                };
                let edited = move || {
                    files.edits.track();
                    let edited = files.thread_id.with_value(drafts::files);
                    path.with_value(|path| edited.contains(path))
                };
                view! {
                    <button
                        type="button" class="tree-row" role="treeitem" style:padding-inline-start=indent
                        aria-selected=move || is_open().to_string() data-path=row.path
                        tabindex=move || if path.with_value(|p| *p == tab_stop.get()) { "0" } else { "-1" }
                        on:click=move |_| {
                            current.set(path.get_value());
                            files.show(path.get_value(), None);
                        }
                        {..custom_attribute("aria-level", level)}
                    >
                        <Glyph icon=Icon::File/>
                        <span class="tree-name">{row.name}</span>
                        {move || edited().then(|| view! { <span class="tree-edited">"not saved"</span> })}
                    </button>
                }
                .into_any()
            }
        }
    };
    view! {
        <div class="tree" role="tree" aria-label="Files" node_ref=list on:keydown=on_key>
            <For each=move || rows.get() key=|row| row.clone() children=row_view/>
        </div>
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
    fn arrows_walk_the_tree() {
        let (listings, open) = sample();
        let rows = flatten(&listings, &open, &BTreeMap::new());
        let go = |path: &str| Some(Move::To(path.to_owned()));
        assert_eq!(on_arrow(&rows, "src/lib.rs", "ArrowDown"), go("tmp"));
        // Skips the message inside the empty folder.
        assert_eq!(on_arrow(&rows, "tmp", "ArrowDown"), go("a.md"));
        assert_eq!(on_arrow(&rows, "a.md", "ArrowUp"), go("tmp"));
        assert_eq!(on_arrow(&rows, "src", "ArrowUp"), None);
        assert_eq!(on_arrow(&rows, "src", "ArrowRight"), go("src/ui"));
        assert_eq!(on_arrow(&rows, "tmp", "ArrowRight"), None);
        assert_eq!(
            on_arrow(&rows, "src/ui", "ArrowRight"),
            Some(Move::Toggle("src/ui".into()))
        );
        assert_eq!(on_arrow(&rows, "src/lib.rs", "ArrowLeft"), go("src"));
        assert_eq!(
            on_arrow(&rows, "src", "ArrowLeft"),
            Some(Move::Toggle("src".into()))
        );
        assert_eq!(on_arrow(&rows, "a.md", "Home"), go("src"));
        assert_eq!(on_arrow(&rows, "src", "End"), go("a.md"));
        assert_eq!(on_arrow(&rows, "gone", "ArrowDown"), go("src"));
        assert_eq!(on_arrow(&rows, "src", "x"), None);
        assert_eq!(on_arrow(&[], "", "ArrowDown"), None);
    }

    #[test]
    fn folders_come_first_and_case_is_ignored() {
        let mut entries = vec![entry("b", false), entry("A", false), entry("Z", true)];
        sort(&mut entries);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Z", "A", "b"]);
    }

    #[test]
    fn parents_are_outermost_first() {
        assert_eq!(parents("a/é/c.rs"), ["a", "a/é"]);
        assert!(parents("c.rs").is_empty());
        assert!(parents("").is_empty());
    }
}
