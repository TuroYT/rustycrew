//! Browsing the folders of the server.

use crate::app::use_app;
use crate::ui::{Glyph, Icon, unique};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::rpc::{FolderListing, FoldersBrowse};

/// Shows folders and keeps `path` at the one being looked at. `path` stays empty until
/// the server has listed the first folder, the user's home.
#[component]
pub fn FolderBrowser(path: RwSignal<String>, label: &'static str) -> impl IntoView {
    let app = use_app();
    let listing = RwSignal::new(None::<FolderListing>);
    let typed = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let last = StoredValue::new(0_u32);
    let list = NodeRef::<html::Div>::new();

    let browse = move |to: Option<String>| {
        let ticket = last.get_value() + 1;
        last.set_value(ticket);
        app.net.call_then(FoldersBrowse { path: to }, move |reply| {
            // A slow answer must not replace a newer one, nor outlive the dialog.
            if last.try_get_value() != Some(ticket) {
                return;
            }
            match reply {
                Ok(found) => {
                    error.set(None);
                    typed.set(found.path.clone());
                    path.set(found.path.clone());
                    listing.set(Some(found));
                    if let Some(list) = list.get_untracked() {
                        list.set_scroll_top(0);
                    }
                }
                Err(failed) => error.set(Some(failed.message)),
            }
        });
    };
    let start = path.get_untracked();
    browse((!start.is_empty()).then_some(start));

    let id = format!("folder-{}", unique());
    let folders = move || {
        listing.get().map(|FolderListing { parent, folders, .. }| {
            let up = parent.map(|parent| {
                view! {
                    <button type="button" class="folder" on:click=move |_| browse(Some(parent.clone()))>
                        <Glyph icon=Icon::ArrowUp/>
                        <span>"Up one folder"</span>
                    </button>
                }
            });
            let empty = folders.is_empty();
            let rows = folders
                .into_iter()
                .map(|folder| {
                    let path = folder.path;
                    view! {
                        <button type="button" class="folder" on:click=move |_| browse(Some(path.clone()))>
                            <Glyph icon=Icon::Folder/>
                            <span class="folder-name" dir="auto">{folder.name}</span>
                            {folder.is_git.then(|| view! { <small>"Git"</small> })}
                        </button>
                    }
                })
                .collect_view();
            view! {
                {up}
                {rows}
                {empty.then(|| view! { <p class="picker-empty">"No folders in here"</p> })}
            }
        })
    };
    view! {
        <div class="field">
            <label for=id.clone()>{label}</label>
            <input
                id=id type="text" class="input mono" autocomplete="off" autocapitalize="none" spellcheck="false"
                aria-invalid=move || error.get().map(|_| "true")
                bind:value=typed
                on:keydown=move |event| {
                    if event.key() == "Enter" {
                        event.prevent_default();
                        browse(Some(typed.get_untracked().trim().to_owned()));
                    }
                }
                on:change=move |_| browse(Some(typed.get_untracked().trim().to_owned()))
            />
            <p class="note" class:note-error=move || error.get().is_some()>{error}</p>
            <div class="folders" node_ref=list>{folders}</div>
        </div>
    }
}

/// The last part of a path, or the path itself for a root.
pub fn folder_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    match trimmed.rsplit(['/', '\\']).next() {
        Some(name) if !name.is_empty() => name,
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_the_last_part_of_a_path() {
        for (path, name) in [
            ("/home/u/été", "été"),
            ("/home/u/app/", "app"),
            (r"C:\code\app", "app"),
            ("/", "/"),
            ("", ""),
            ("app", "app"),
        ] {
            assert_eq!(folder_name(path), name);
        }
    }
}
