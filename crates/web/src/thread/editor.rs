//! Opens the workspace and its files in the editors of the computer the server runs on.

use crate::app::App;
use crate::ui::{Brand, Glyph, Icon, Logo, MenuEntry};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{EditorOpen, EditorsList};
use rustycrew_proto::{Editor, FolderRef, ThreadId};

/// The mark of an editor, or a plain one for those without.
pub fn mark(id: &str) -> AnyView {
    match id {
        "vscode" => view! {
            <svg class="icon" viewBox="0 0 100 100" aria-hidden="true">
                <path stroke="none" fill="#0065a9" d="M96.461 10.796 75.857.876a6.23 6.23 0 0 0-7.107 1.207l-67.451 61.5a4.167 4.167 0 0 0 .004 6.162l5.51 5.009a4.167 4.167 0 0 0 5.32.236l81.228-61.62c2.725-2.067 6.639-.124 6.639 3.297v-.24a6.25 6.25 0 0 0-3.539-5.63Z"/>
                <path stroke="none" fill="#007acc" d="m96.461 89.204-20.604 9.92a6.229 6.229 0 0 1-7.107-1.207l-67.451-61.5a4.167 4.167 0 0 1 .004-6.162l5.51-5.009a4.167 4.167 0 0 1 5.32-.236l81.228 61.62c2.725 2.067 6.639.124 6.639-3.297v.24a6.25 6.25 0 0 1-3.539 5.63Z"/>
                <path stroke="none" fill="#1f9cf0" d="M75.858 99.126a6.232 6.232 0 0 1-7.108-1.21c2.306 2.307 6.25.674 6.25-2.588V4.672c0-3.262-3.944-4.895-6.25-2.589a6.232 6.232 0 0 1 7.108-1.21l20.6 9.908A6.25 6.25 0 0 1 100 16.413v67.174a6.25 6.25 0 0 1-3.541 5.633l-20.601 9.906Z"/>
            </svg>
        }
        .into_any(),
        "zed" => view! {
            <svg class="icon icon-brand" viewBox="0 0 96 96" aria-hidden="true">
                <path fill-rule="evenodd" d="M9 6a3 3 0 0 0-3 3v66H0V9a9 9 0 0 1 9-9h80.379c4.009 0 6.016 4.847 3.182 7.682L43.055 57.187H57V51h6v7.688a4.5 4.5 0 0 1-4.5 4.5H37.055L26.743 73.5H73.5V36h6v37.5a6 6 0 0 1-6 6H20.743L10.243 90H87a3 3 0 0 0 3-3V21h6v66a9 9 0 0 1-9 9H6.621c-4.009 0-6.016-4.847-3.182-7.682L52.757 39H39v6h-6v-7.5a4.5 4.5 0 0 1 4.5-4.5h21.257l10.5-10.5H22.5V60h-6V22.5a6 6 0 0 1 6-6h52.757L85.757 6H9Z"/>
            </svg>
        }
        .into_any(),
        "cursor" => view! { <Logo brand=Brand::Cursor/> }.into_any(),
        _ => view! { <Glyph icon=Icon::CodeXml/> }.into_any(),
    }
}

/// The editors that can be opened, asked for once: empty until known, and when this page
/// is on another computer.
pub fn editors(app: App) -> ArcRwSignal<Vec<Editor>> {
    thread_local! {
        static KNOWN: std::cell::OnceCell<ArcRwSignal<Vec<Editor>>> =
            const { std::cell::OnceCell::new() };
    }
    KNOWN.with(|known| {
        known
            .get_or_init(|| {
                let found = ArcRwSignal::new(Vec::new());
                if untrack(|| app.shell.full_access()) {
                    let reply = app.net.call(EditorsList {});
                    let found = found.clone();
                    spawn_local(async move {
                        // Without an answer there is no editor to offer.
                        if let Ok(list) = reply.await {
                            found.set(list);
                        }
                    });
                }
                found
            })
            .clone()
    })
}

/// The one the user prefers, or else the first.
pub fn preferred(editors: &[Editor], wanted: Option<&str>) -> Option<Editor> {
    editors
        .iter()
        .find(|editor| Some(editor.id.as_str()) == wanted)
        .or_else(|| editors.first())
        .cloned()
}

/// The editor to open files in now, if any. Tracked.
pub fn chosen(app: App) -> Option<Editor> {
    let wanted = app.prefs.with(|prefs| prefs.default_editor.clone());
    editors(app).with(|editors| preferred(editors, wanted.as_deref()))
}

/// The id of the file manager among the editors.
pub const FILE_MANAGER: &str = "file-manager";

/// Shows a file in its folder on the disk. `None` when that cannot be done from here.
pub fn reveal(app: App, thread_id: &ThreadId, path: &str) -> Option<MenuEntry> {
    let found = editors(app).with_untracked(|editors| {
        let found = editors.iter().find(|editor| editor.id == FILE_MANAGER);
        found.cloned()
    })?;
    // `File Explorer` and `Finder` are names, `File manager` is not.
    let label = match found.name.as_str() {
        "File manager" => t!(
            "Reveal in file manager",
            "Montrer dans le gestionnaire de fichiers"
        )
        .to_owned(),
        name => t!(format!("Reveal in {name}"), format!("Montrer dans {name}")),
    };
    let folder = FolderRef::Thread(thread_id.clone());
    let path = path.to_owned();
    let run = move || open(app, folder.clone(), &found, Some(&path), None);
    let entry = MenuEntry::item(label, run).icon(Icon::FolderOpen);
    Some(entry.into())
}

/// Opens a file, or the whole folder without one.
pub fn open(app: App, folder: FolderRef, editor: &Editor, path: Option<&str>, line: Option<u32>) {
    app.run(EditorOpen {
        folder,
        editor: editor.id.clone(),
        path: path.map(str::to_owned),
        line,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preferred_editor_comes_first_when_it_is_there() {
        let editor = |id: &str| Editor {
            id: id.into(),
            name: id.into(),
        };
        let all = [editor("a"), editor("b")];
        let id = |wanted| preferred(&all, wanted).map(|editor| editor.id);
        assert_eq!(id(None).as_deref(), Some("a"));
        assert_eq!(id(Some("b")).as_deref(), Some("b"));
        assert_eq!(id(Some("gone")).as_deref(), Some("a"));
        assert!(preferred(&[], Some("a")).is_none());
    }
}
