//! The folders of the workspace, and the field that finds a file in them: the Files tab,
//! and the list beside an open file.

use super::folders::Folders;
use super::search::Search;
use crate::panel::nested;
use crate::panel::tree::{TreeActions, TreeView};
use crate::panel::{Surface, copy_path};
use crate::thread::editor;
use crate::ui::{Glyph, Icon, IconButton, MenuEntry, Size};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::{common, t};
use std::collections::BTreeSet;
use wasm_bindgen::JsCast;

/// Files a search lists.
const RESULTS: u32 = 200;

/// Opens a file of the thread's workspace, to stay or only to be looked at.
pub fn open(folders: Folders, path: String, line: Option<u32>, keep: bool) {
    let surface = Surface::File { path, line };
    let app = folders.app;
    if keep {
        folders
            .thread_id
            .with_value(|id| crate::panel::open_to_stay(app, id, surface));
    } else {
        crate::panel::open(app, surface);
    }
}

fn mention(path: &str) -> String {
    format!("{} ", crate::composer::text::mention(path))
}

fn menu(folders: Folders, path: &str, is_folder: bool) -> Vec<MenuEntry> {
    let app = folders.app;
    let mut entries = Vec::new();
    if !is_folder {
        let path = path.to_owned();
        entries.push(
            MenuEntry::item(
                t!("Open in new tab", "Ouvrir dans un nouvel onglet"),
                move || {
                    open(folders, path.clone(), None, true);
                },
            )
            .icon(Icon::File)
            .into(),
        );
    }
    entries.push(copy_path(app, path));
    entries.extend(
        folders
            .thread_id
            .with_value(|id| editor::reveal(app, id, path)),
    );
    let text = mention(path);
    let copied = text.trim_end().to_owned();
    entries.push(
        MenuEntry::item(t!("Copy mention", "Copier la mention"), move || {
            crate::ui::copy(app, copied.clone(), t!("Mention", "Mention"));
        })
        .icon(Icon::AtSign)
        .into(),
    );
    entries.push(
        MenuEntry::item(t!("Add to chat", "Ajouter à la discussion"), move || {
            crate::composer::insert(app, &text)
        })
        .icon(Icon::MessageSquarePlus)
        .into(),
    );
    entries
}

#[component]
pub fn Browser(
    folders: Folders,
    /// The file on screen.
    selected: Memo<Option<String>>,
) -> impl IntoView {
    let app = folders.app;
    let search = Search::new(
        app,
        move || {
            let id = folders.thread_id.get_value();
            let thread = app.shell.thread_untracked(&id)?;
            Some((thread.project_id, Some(id)))
        },
        RESULTS,
    );
    Effect::new(move || {
        if let Some(path) = selected.get() {
            folders.reveal(&path);
        }
    });
    let searching = Memo::new(move |_| search.name.with(|name| !name.is_empty()));
    let closed = RwSignal::new(BTreeSet::<String>::new());
    let rows = Memo::new(move |_| {
        if !searching.get() {
            return folders.rows();
        }
        search.found.with(|found| match found {
            Some(Ok(paths)) => {
                closed.with(|closed| nested::rows(paths.iter().map(String::as_str), closed))
            }
            _ => Vec::new(),
        })
    });
    let actions = TreeActions {
        toggle: Callback::new(move |path: String| {
            if !searching.get_untracked() {
                return folders.toggle(&path);
            }
            closed.update(|closed| {
                if !closed.remove(&path) {
                    closed.insert(path);
                }
            });
        }),
        pick: Callback::new(move |(path, keep): (String, bool)| {
            open(folders, path, search.line(), keep);
        }),
        more: Some(Callback::new(move |folder: String| folders.more(folder))),
        menu: Some(Callback::new(
            move |(event, path, is_folder): (web_sys::MouseEvent, String, bool)| {
                app.ui.context_menu(&event, menu(folders, &path, is_folder));
            },
        )),
        look: None,
        drag: Some(mention),
    };
    let list = NodeRef::<html::Div>::new();
    view! {
        <div class="files-bar">
            <Bar folders search searching list/>
        </div>
        <Notes search searching/>
        <div class="tree-scroll" node_ref=list>
            <TreeView rows label={common::FILES.get()} selected actions/>
        </div>
    }
}

/// The button that reads the folders again, the field, and the one that closes them.
#[component]
fn Bar(
    folders: Folders,
    search: Search,
    searching: Memo<bool>,
    list: NodeRef<html::Div>,
) -> impl IntoView {
    let asking = Memo::new(move |_| folders.is_asking() || search.asking.get());
    let any_open = Memo::new(move |_| folders.is_any_open());
    let has_folders = Memo::new(move |_| folders.has_folders());
    let refresh = move |_| {
        folders.refresh();
        search.refresh();
    };
    let first = move |selector: &str| {
        let row = list.get_untracked()?.query_selector(selector).ok()??;
        row.dyn_into::<web_sys::HtmlElement>().ok()
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        match event.key().as_str() {
            "ArrowDown" => {
                if let Some(row) = first("[role=treeitem][tabindex=\"0\"]") {
                    let _ = row.focus();
                }
            }
            "Enter" if searching.get_untracked() => {
                let best = search.found.with_untracked(|found| match found {
                    Some(Ok(paths)) => paths.first().cloned(),
                    _ => None,
                });
                if let Some(path) = best {
                    open(folders, path, search.line(), false);
                }
            }
            "Escape" if !search.typed.with_untracked(String::is_empty) => {
                search.typed.set(String::new());
            }
            _ => return,
        }
        event.prevent_default();
        event.stop_propagation();
    };
    view! {
        <span class:refreshing=move || asking.get()>
            <IconButton
                icon=Icon::RefreshCw
                label=Signal::derive(move || {
                    if asking.get() { t!("Refreshing…", "Actualisation…") } else { t!("Refresh files", "Actualiser les fichiers") }.to_owned()
                })
                on:click=refresh
            />
        </span>
        <label class="files-search">
            <Glyph icon=Icon::Search/>
            <input
                type="search" aria-label={t!("Search files", "Rechercher des fichiers")} placeholder={t!("Search files", "Rechercher des fichiers")}
                autocomplete="off" spellcheck="false" autocapitalize="none"
                bind:value=search.typed on:keydown=on_key
            />
        </label>
        <Show when=move || has_folders.get() && !searching.get()>
            <IconButton
                icon=Signal::derive(move || {
                    if any_open.get() { Icon::ChevronsDownUp } else { Icon::ChevronsUpDown }
                })
                label=Signal::derive(move || {
                    if any_open.get() { t!("Collapse all folders", "Replier tous les dossiers") } else { t!("Expand all folders", "Déplier tous les dossiers") }.to_owned()
                })
                size=Size::Xs
                on:click=move |_| folders.toggle_all()
            />
        </Show>
    }
}

/// What the list of a search cannot say.
#[component]
fn Notes(search: Search, searching: Memo<bool>) -> impl IntoView {
    #[derive(Clone, PartialEq)]
    enum Note {
        Nothing,
        Loading,
        None,
        More,
        Failed(String),
    }
    let note = Memo::new(move |_| {
        if !searching.get() {
            return Note::Nothing;
        }
        search.found.with(|found| match found {
            None => Note::Loading,
            Some(Err(message)) => Note::Failed(message.clone()),
            Some(Ok(paths)) if paths.is_empty() && search.asking.get() => Note::Loading,
            Some(Ok(paths)) if paths.is_empty() => Note::None,
            Some(Ok(paths)) if paths.len() >= RESULTS as usize => Note::More,
            Some(Ok(_)) => Note::Nothing,
        })
    });
    move || {
        match note.get() {
        Note::Nothing => ().into_any(),
        Note::Loading => view! { <p class="files-note" role="status">{t!("Loading files…", "Chargement des fichiers…")}</p> }.into_any(),
        Note::None => view! { <p class="files-note" role="status">{t!("No matching files.", "Aucun fichier trouvé.")}</p> }.into_any(),
        Note::More => {
            view! { <p class="files-note">{t!("More matches available. Refine your search.", "D’autres résultats existent. Précisez votre recherche.")}</p> }.into_any()
        }
        Note::Failed(message) => view! {
            <button type="button" class="files-note tree-failure" on:click=move |_| search.refresh()>
                {message}{t!(" Click to retry.", " Cliquez pour réessayer.")}
            </button>
        }
        .into_any(),
    }
    }
}
