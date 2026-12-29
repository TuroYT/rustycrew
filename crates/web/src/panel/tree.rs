//! Folders and files in rows, for the Files tab and beside the changes. Styles:
//! `styles/files.css`.

use super::FileIcon;
use crate::ui::{Glyph, Icon, refocus, scroll_to};
use leptos::html;
use leptos::prelude::*;
use leptos::tachys::html::attribute::custom::custom_attribute;
use rustycrew_i18n::t;
use wasm_bindgen::JsCast;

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
        // not translated
        ("Home", _) => go(rows.iter().find(|row| row.is_entry())),
        // not translated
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

/// How the row of a file differs from the others.
#[derive(Default)]
pub struct Look {
    pub class: &'static str,
    /// Shown at the end of the row.
    pub end: Option<AnyView>,
}

/// Everything that can happen to a row.
#[derive(Clone, Copy)]
pub struct TreeActions {
    pub toggle: Callback<String>,
    /// A press on a file, or Enter. True for a second press: open it to stay.
    pub pick: Callback<(String, bool)>,
    /// More entries of this folder, or another try at reading it.
    pub more: Option<Callback<String>>,
    /// The context menu of a file, or of a folder when true.
    pub menu: Option<Callback<(web_sys::MouseEvent, String, bool)>>,
    /// Called for every file shown. May track signals.
    pub look: Option<Callback<String, Look>>,
    /// The text a file or folder leaves where it is dropped.
    pub drag: Option<fn(&str) -> String>,
}

#[component]
pub fn TreeView(
    rows: Memo<Vec<TreeRow>>,
    #[prop(into)] label: Signal<String>,
    /// Path of the file on screen.
    #[prop(into)]
    selected: Signal<Option<String>>,
    actions: TreeActions,
) -> impl IntoView {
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
    let element = move |path: &str| {
        let items = list
            .get_untracked()?
            .query_selector_all("[data-path]")
            .ok()?;
        (0..items.length())
            .filter_map(|at| items.item(at)?.dyn_into::<web_sys::HtmlElement>().ok())
            .find(|item| item.get_attribute("data-path").as_deref() == Some(path))
    };
    Effect::new(move || {
        if let Some(path) = selected.get() {
            current.set(path.clone());
            // Its folders may be opening right now.
            request_animation_frame(move || {
                if let Some(row) = element(&path) {
                    scroll_to(&row);
                }
            });
        }
    });
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.ctrl_key() || event.meta_key() || event.alt_key() {
            return;
        }
        let step = rows
            .with_untracked(|rows| on_arrow(rows, &tab_stop.get_untracked(), event.key().as_str()));
        if let Some(step) = step {
            event.prevent_default();
            match step {
                Move::To(path) => {
                    current.set(path.clone());
                    refocus(element(&path).as_ref());
                }
                Move::Toggle(path) => actions.toggle.run(path),
            }
        }
    };
    let row_view = move |row: TreeRow| {
        view! { <RowView row current tab_stop selected actions/> }
    };
    view! {
        <div class="tree" role="tree" aria-label=label node_ref=list on:keydown=on_key>
            <For each=move || rows.get() key=|row| row.clone() children=row_view/>
        </div>
    }
}

#[component]
fn RowView(
    row: TreeRow,
    current: RwSignal<String>,
    tab_stop: Memo<String>,
    selected: Signal<Option<String>>,
    actions: TreeActions,
) -> impl IntoView {
    let depth = row.depth.to_string();
    let path = StoredValue::new(row.path.clone());
    let level = custom_attribute("aria-level", (row.depth + 1).to_string());
    let folder = match row.kind {
        Kind::Folder { open } => Some(open),
        Kind::File => None,
        kind => return message(kind, depth, path, actions).into_any(),
    };
    let is_selected = move || selected.with(|on| path.with_value(|path| on.as_ref() == Some(path)));
    let look = move || {
        let look = actions.look.filter(|_| folder.is_none());
        look.map(|look| look.run(path.get_value()))
            .unwrap_or_default()
    };
    let class = Memo::new(move |_| look().class);
    let on_click = move |event: web_sys::MouseEvent| {
        current.set(path.get_value());
        if folder.is_some() {
            actions.toggle.run(path.get_value());
        } else {
            actions.pick.run((path.get_value(), event.detail() > 1));
        }
    };
    let on_menu = move |event: web_sys::MouseEvent| {
        if let Some(menu) = actions.menu {
            menu.run((event, path.get_value(), folder.is_some()));
        }
    };
    let on_drag = move |event: web_sys::DragEvent| {
        if let (Some(text), Some(data)) = (actions.drag, event.data_transfer()) {
            let _ = data.set_data("text/plain", &path.with_value(|path| text(path)));
            data.set_effect_allowed("copy");
        }
    };
    view! {
        <button
            type="button" role="treeitem" data-path=row.path.clone()
            class=move || format!("tree-row {}", class.get())
            style=("--depth", depth)
            aria-expanded=folder.map(|open| open.to_string())
            aria-selected=move || folder.is_none().then(|| is_selected().to_string())
            tabindex=move || if path.with_value(|p| *p == tab_stop.get()) { "0" } else { "-1" }
            draggable=actions.drag.is_some().then_some("true")
            {..level}
            on:click=on_click on:contextmenu=on_menu on:dragstart=on_drag
        >
            {match folder {
                Some(true) => view! { <Glyph icon=Icon::ChevronDown/> }.into_any(),
                Some(false) => view! { <Glyph icon=Icon::ChevronRight/> }.into_any(),
                None => view! { <FileIcon path=&row.path/> }.into_any(),
            }}
            <span class="tree-name truncate">{row.name}</span>
            {move || look().end}
        </button>
    }
    .into_any()
}

/// What a folder has instead of entries, or after them.
fn message(
    kind: Kind,
    depth: String,
    folder: StoredValue<String>,
    actions: TreeActions,
) -> impl IntoView {
    let more = move |_| {
        if let Some(more) = actions.more {
            more.run(folder.get_value());
        }
    };
    let note = |text: &'static str, depth: String| {
        view! { <p class="tree-note" style=("--depth", depth)>{text}</p> }
    };
    match kind {
        Kind::Failed(text) => view! {
            <button type="button" class="tree-note tree-failure" style=("--depth", depth) on:click=more>
                {text}{t!(" Click to retry.", " Cliquez pour réessayer.")}
            </button>
        }
        .into_any(),
        Kind::More(left) => view! {
            <button type="button" class="tree-row tree-more" style=("--depth", depth) on:click=more>
                {t!(format!("Show more ({left} left)"), format!("Afficher plus (encore {left})"))}
            </button>
        }
        .into_any(),
        Kind::Nothing => note(t!("Empty folder", "Dossier vide"), depth).into_any(),
        Kind::Waiting | Kind::Folder { .. } | Kind::File => note(t!("Loading…", "Chargement…"), depth).into_any(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(path: &str, depth: usize, kind: Kind) -> TreeRow {
        TreeRow {
            path: path.into(),
            name: path.into(),
            depth,
            kind,
        }
    }

    fn sample() -> Vec<TreeRow> {
        vec![
            row("src", 0, Kind::Folder { open: true }),
            row("src/ui", 1, Kind::Folder { open: false }),
            row("src/lib.rs", 1, Kind::File),
            row("tmp", 0, Kind::Folder { open: true }),
            row("tmp", 1, Kind::Nothing),
            row("a.md", 0, Kind::File),
        ]
    }

    #[test]
    fn arrows_walk_the_tree() {
        let rows = sample();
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
    fn parents_are_outermost_first() {
        assert_eq!(parents("a/é/c.rs"), ["a", "a/é"]);
        assert!(parents("c.rs").is_empty());
        assert!(parents("").is_empty());
    }
}
