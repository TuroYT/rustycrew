//! Where the open file is, and the folders on the way there.

use super::browser::open;
use super::folders::Folders;
use crate::panel::{FileIcon, Load};
use crate::ui::{Glyph, Icon, Popover, step_focus};
use leptos::prelude::*;
use leptos::tachys::html::attribute::custom::custom_attribute;
use rustycrew_i18n::t;
use rustycrew_proto::DirEntry;

/// The folder this one is in. Nothing for the workspace itself.
fn parent(folder: &str) -> Option<&str> {
    if folder.is_empty() {
        return None;
    }
    Some(folder.rsplit_once('/').map_or("", |(parent, _)| parent))
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Every folder a file is in, the workspace first, then the file itself.
fn trail(path: &str) -> Vec<String> {
    let folders = path.match_indices('/').map(|(at, _)| path[..at].to_owned());
    std::iter::once(String::new())
        .chain(folders.filter(|folder| !folder.is_empty()))
        .chain([path.to_owned()])
        .collect()
}

#[component]
pub fn Breadcrumbs(folders: Folders, path: String) -> impl IntoView {
    let app = folders.app;
    let project = Memo::new(move |_| {
        let thread = folders.thread_id.with_value(|id| app.shell.thread(id));
        let project = thread.and_then(|thread| app.shell.project(&thread.project_id));
        project.map(|project| project.name).unwrap_or_default()
    });
    let label = move |folder: &str| match name(folder) {
        "" => project.get(),
        name => name.to_owned(),
    };
    let trail = trail(&path);
    let last = trail.len() - 1;
    let crumbs = trail.into_iter().enumerate().map(|(at, crumb)| {
        let shown = {
            let crumb = crumb.clone();
            move || label(&crumb)
        };
        if at == last {
            let current = custom_attribute("aria-current", "page");
            return view! {
                <li><span class="crumb current truncate" data-tip=crumb dir="auto" {..current}>{shown}</span></li>
            }
            .into_any();
        }
        let tip = (!crumb.is_empty()).then(|| crumb.clone());
        let browse = {
            let crumb = crumb.clone();
            Signal::derive(move || t!(
                    format!("Browse {}", label(&crumb)),
                    format!("Parcourir {}", label(&crumb))
                ))
        };
        let current = path.clone();
        view! {
            <li>
                <span class="crumb truncate" data-tip=tip dir="auto">{shown}</span>
                <Popover
                    label=browse class="crumb-open" panel="crumb-panel" tip=browse
                    content=move |close| {
                        let (root, current) = (crumb.clone(), current.clone());
                        view! { <Contents folders root current project close/> }.into_any()
                    }
                ><Glyph icon=Icon::ChevronRight/></Popover>
            </li>
        }
        .into_any()
    });
    view! {
        <nav class="file-crumbs" aria-label={t!("File path", "Chemin du fichier")}>
            <ol>{crumbs.collect_view()}</ol>
        </nav>
    }
}

/// What a folder holds. Folders in it open in place.
#[component]
fn Contents(
    folders: Folders,
    root: String,
    /// The file on screen.
    current: String,
    project: Memo<String>,
    close: Callback<()>,
) -> impl IntoView {
    let at = RwSignal::new(root.clone());
    let root = StoredValue::new(root);
    let current = StoredValue::new(current);
    let up = move || {
        at.with(|at| {
            let deeper = root.with_value(|root| at != root);
            parent(at).filter(|_| deeper).map(str::to_owned)
        })
    };
    Effect::new(move || at.with(|at| folders.need(at)));
    // A folder that opens in place takes the focus with it.
    Effect::new(move |before: Option<()>| {
        at.track();
        if before.is_some() {
            request_animation_frame(|| step_focus(".crumb-panel button", 1));
        }
    });
    let on_key = move |event: web_sys::KeyboardEvent| {
        match event.key().as_str() {
            "ArrowDown" => step_focus(".crumb-panel button", 1),
            "ArrowUp" => step_focus(".crumb-panel button", -1),
            "ArrowLeft" => {
                let Some(up) = untrack(up) else { return };
                at.set(up);
            }
            _ => return,
        }
        event.prevent_default();
    };
    let entry = move |entry: DirEntry| {
        let path = StoredValue::new(entry.path.clone());
        let is_current = current.with_value(|current| *current == entry.path);
        let press = move |_| {
            if entry.is_dir {
                at.set(path.get_value());
            } else {
                close.run(());
                open(folders, path.get_value(), None, false);
            }
        };
        view! {
            <button type="button" class="tree-row" class:current=is_current on:click=press>
                {if entry.is_dir {
                    view! { <Glyph icon=Icon::Folder/> }.into_any()
                } else {
                    view! { <FileIcon path=&entry.path/> }.into_any()
                }}
                <span class="tree-name truncate" dir="auto">{entry.name}</span>
                {entry.is_dir.then(|| view! { <Glyph icon=Icon::ChevronRight/> })}
            </button>
        }
    };
    let contents = Memo::new(move |_| at.with(|at| folders.entries(at)));
    view! {
        <div on:keydown=on_key>
            {move || up().map(|up| {
                let to = match name(&up) {
                    "" => project.get(),
                    name => name.to_owned(),
                };
                view! {
                    <button type="button" class="tree-row crumb-back" on:click=move |_| at.set(up.clone())>
                        <Glyph icon=Icon::ArrowLeft/>
                        <span class="truncate">{t!(format!("Back to {to}"), format!("Retour à {to}"))}</span>
                    </button>
                }
            })}
            {move || match contents.get() {
                Load::Waiting => view! { <p class="files-note" role="status">{t!("Loading folder…", "Chargement du dossier…")}</p> }.into_any(),
                Load::Failed(error) => view! {
                    <button
                        type="button" class="files-note tree-failure"
                        on:click=move |_| at.with_untracked(|at| folders.need(at))
                    >{error.message}{t!(" Retry loading folder.", " Recharger le dossier.")}</button>
                }
                .into_any(),
                Load::Ready(entries) if entries.is_empty() => {
                    view! { <p class="files-note">{t!("This folder is empty.", "Ce dossier est vide.")}</p> }.into_any()
                }
                Load::Ready(entries) => entries.into_iter().map(entry).collect_view().into_any(),
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trail_starts_at_the_workspace() {
        assert_eq!(trail("a/é/c.rs"), ["", "a", "a/é", "a/é/c.rs"]);
        assert_eq!(trail("c.rs"), ["", "c.rs"]);
        assert_eq!(trail("/etc/x"), ["", "/etc", "/etc/x"]);
    }

    #[test]
    fn every_folder_but_the_workspace_has_a_parent() {
        assert_eq!(parent("a/b"), Some("a"));
        assert_eq!(parent("a"), Some(""));
        assert_eq!(parent(""), None);
    }
}
