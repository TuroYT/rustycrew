//! Browsing the folders of the server.

use crate::app::use_app;
use crate::ui::{Glyph, Icon, unique};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::rpc::{FolderListing, FoldersBrowse};
use std::time::Duration;

/// Follows what is typed once it stops changing for this long.
const TYPING_PAUSE: Duration = Duration::from_millis(250);

/// Shows folders and keeps `path` at the one being looked at, or at what is being typed.
/// `path` stays empty until the server has listed the first folder, the user's home.
#[component]
pub fn FolderBrowser(path: RwSignal<String>, label: &'static str) -> impl IntoView {
    let app = use_app();
    let listing = RwSignal::new(None::<FolderListing>);
    let typed = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let last = StoredValue::new(0_u32);
    let list = NodeRef::<html::Div>::new();

    // Only ever the newest request may answer. `None` once the dialog is closed, which
    // makes the browser fire a last "change" on the field it removes.
    let next_ticket = move || {
        let ticket = last.try_get_value()? + 1;
        last.set_value(ticket);
        Some(ticket)
    };
    let show = move |found: FolderListing| {
        error.set(None);
        listing.set(Some(found));
        if let Some(list) = list.get_untracked() {
            list.set_scroll_top(0);
        }
    };
    let browse = move |to: Option<String>| {
        let Some(ticket) = next_ticket() else {
            return;
        };
        app.net.call_then(FoldersBrowse { path: to }, move |reply| {
            // A slow answer must not replace a newer one, nor outlive the dialog.
            if last.try_get_value() != Some(ticket) {
                return;
            }
            match reply {
                Ok(found) => {
                    typed.set(found.path.clone());
                    path.set(found.path.clone());
                    show(found);
                }
                Err(failed) => error.set(Some(failed.message)),
            }
        });
    };
    // The button next to this browser acts on `path`, so it follows every keystroke. The
    // list comes along when it can: half a path is not a mistake yet.
    let follow = move || {
        let Some(ticket) = next_ticket() else {
            return;
        };
        let to = typed.get_untracked().trim().to_owned();
        path.set(to.clone());
        set_timeout(
            move || {
                if to.is_empty() || last.try_get_value() != Some(ticket) {
                    return;
                }
                app.net
                    .call_then(FoldersBrowse { path: Some(to) }, move |reply| {
                        if let Ok(found) = reply
                            && last.try_get_value() == Some(ticket)
                        {
                            show(found);
                        }
                    });
            },
            TYPING_PAUSE,
        );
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
                on:input=move |_| follow()
                on:keydown=move |event| {
                    if event.key() == "Enter" {
                        event.prevent_default();
                        browse(Some(typed.get_untracked().trim().to_owned()));
                    }
                }
                on:change=move |_| {
                    if let Some(typed) = typed.try_get_untracked() {
                        browse(Some(typed.trim().to_owned()));
                    }
                }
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
