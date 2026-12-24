//! The changed files in their folders, on the right of the changes.

use super::model::FileModel;
use super::{Changes, Counts};
use crate::panel::explorer::Explorer;
use crate::panel::nested::{folders, rows as nest};
use crate::panel::tree::{Look, TreeActions, TreeView};
use crate::ui::{Icon, IconButton, Size};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::ChangeKind;
use std::collections::BTreeSet;
use std::sync::Arc;

#[component]
pub fn FileTree(changes: Changes, row: NodeRef<html::Div>) -> impl IntoView {
    let prefs = changes.app.prefs;
    let closed = RwSignal::new(BTreeSet::<String>::new());
    let files = changes.listed;
    let rows = Memo::new(move |_| {
        files.with(|files| {
            closed.with(|closed| nest(files.iter().map(|file| file.path.as_str()), closed))
        })
    });
    let all_open = Memo::new(move |_| closed.with(BTreeSet::is_empty));
    let has_folders = Memo::new(move |_| rows.with(|rows| !folders(rows).is_empty()));
    let toggle_all = move |_| {
        if all_open.get_untracked() {
            closed.set(rows.with_untracked(|rows| folders(rows)));
        } else {
            closed.set(BTreeSet::new());
        }
    };
    let look = move |path: String| {
        let file = files.with(|files| files.iter().find(|file| file.path == path).cloned());
        file.map(|file: Arc<FileModel>| Look {
            class: match file.kind {
                ChangeKind::Added => "tree-added",
                ChangeKind::Deleted => "tree-deleted",
                ChangeKind::Modified | ChangeKind::Renamed => "",
            },
            end: Some(
                view! { <Counts additions=file.additions deletions=file.deletions/> }.into_any(),
            ),
        })
        .unwrap_or_default()
    };
    let actions = TreeActions {
        toggle: Callback::new(move |path: String| {
            closed.update(|closed| {
                if !closed.remove(&path) {
                    closed.insert(path);
                }
            });
        }),
        pick: Callback::new(move |(path, _): (String, bool)| changes.reveal(&path)),
        more: None,
        menu: Some(Callback::new(
            move |(event, path, folder): (web_sys::MouseEvent, String, bool)| {
                let file = files
                    .with_untracked(|files| files.iter().find(|file| file.path == path).cloned());
                if let Some(file) = file.filter(|_| !folder) {
                    let entries = super::file::menu(changes, &file);
                    changes.app.ui.context_menu(&event, entries);
                }
            },
        )),
        look: Some(Callback::new(look)),
        drag: Some(|path| format!("{} ", crate::composer::text::mention(path))),
    };
    let fold_label = move || {
        if all_open.get() {
            "Collapse all folders"
        } else {
            "Expand all folders"
        }
    };
    view! {
        <Explorer
            row label="Resize Changes files"
            width=prefs.memo(|p| p.diff_tree_width)
            on_resize_to=move |width| prefs.preview(|p| p.diff_tree_width = width)
            on_done=move |()| prefs.update(|_| {})
        >
            <div class="panel-head explorer-head">
                <span class="explorer-title">"Files"</span>
                <span class="tabular">{move || files.with(Vec::len)}</span>
                <Show when=move || has_folders.get()>
                    <IconButton
                        icon=Signal::derive(move || {
                            if all_open.get() { Icon::ChevronsDownUp } else { Icon::ChevronsUpDown }
                        })
                        label=Signal::derive(move || fold_label().to_owned())
                        size=Size::Xs on:click=toggle_all
                    />
                </Show>
            </div>
            <div class="tree-scroll">
                <TreeView rows label="Changed files" selected=changes.selected actions/>
            </div>
        </Explorer>
    }
}
