//! Files named in a message: they open beside the conversation or in an editor. Styles:
//! `styles/prose.css`.

use super::links::FileRef;
use crate::app::use_app;
use crate::panel::{FileIcon, Surface};
use crate::paths::join;
use crate::thread::editor;
use crate::ui::{Icon, MenuEntry, copy};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{DiffScope, FolderRef, ThreadId};

/// Names that say too little without their folder.
const COMMON: [&str; 14] = [
    "mod.rs",
    "lib.rs",
    "main.rs",
    "index.ts",
    "index.tsx",
    "index.js",
    "page.tsx",
    "layout.tsx",
    "route.ts",
    "__init__.py",
    "README.md",
    "Cargo.toml",
    "package.json",
    "SKILL.md",
];

/// `chip.rs:12`, `thread/mod.rs`
fn name(file: &FileRef) -> String {
    let path = file.path.trim_end_matches('/');
    let (folder, last) = path.rsplit_once('/').unwrap_or(("", path));
    let mut name = match folder.rsplit('/').next() {
        Some(parent) if !parent.is_empty() && COMMON.contains(&last) => format!("{parent}/{last}"),
        _ => last.to_owned(),
    };
    if let Some(line) = file.line {
        name.push_str(&format!(":{line}"));
    }
    name
}

/// `label` replaces the name of the file, for a link that has a text of its own.
pub fn file_chip(
    label: Option<String>,
    file: FileRef,
    thread: ThreadId,
    root: String,
) -> impl IntoView {
    let app = use_app();
    let label = label.unwrap_or_else(|| name(&file));
    let tip = file.path.clone();
    let icon = view! { <FileIcon path=&file.path/> };
    let file = StoredValue::new((file, thread, root));
    let show = move || {
        let (path, line) = file.with_value(|(file, ..)| (file.path.clone(), file.line));
        crate::panel::open(app, Surface::File { path, line });
    };
    let edit = move || {
        let Some(editor) = untrack(|| editor::chosen(app)) else {
            return show();
        };
        file.with_value(|(file, thread, _)| {
            let folder = FolderRef::Thread(thread.clone());
            editor::open(app, folder, &editor, Some(&file.path), file.line);
        });
    };
    let open = move |event: web_sys::MouseEvent| {
        if event.ctrl_key() || event.meta_key() {
            edit();
        } else {
            show();
        }
    };
    let menu = move |event: web_sys::MouseEvent| {
        event.stop_propagation();
        let diff = move || {
            let path = file.with_value(|(file, ..)| Some(file.path.clone()));
            let scope = Some(DiffScope::Uncommitted);
            crate::panel::open(app, Surface::Diff { scope, path });
        };
        let relative = file.with_value(|(file, ..)| file.path.clone());
        let full = file.with_value(|(file, _, root)| join(root, &file.path));
        let mut entries: Vec<MenuEntry> = vec![
            MenuEntry::item(t!("Open file", "Ouvrir le fichier"), show)
                .icon(Icon::File)
                .into(),
            MenuEntry::item(t!("Open diff", "Ouvrir le diff"), diff)
                .icon(Icon::FileDiff)
                .into(),
        ];
        let chosen = untrack(|| editor::chosen(app));
        // The file manager has its own words, below.
        if let Some(editor) = chosen.filter(|editor| editor.id != editor::FILE_MANAGER) {
            let label = t!(
                format!("Open in {}", editor.name),
                format!("Ouvrir dans {}", editor.name)
            );
            entries.push(MenuEntry::item(label, edit).icon(Icon::ExternalLink).into());
        }
        entries
            .extend(file.with_value(|(file, thread, _)| editor::reveal(app, thread, &file.path)));
        entries.extend([
            MenuEntry::Separator,
            MenuEntry::item(
                t!("Copy relative path", "Copier le chemin relatif"),
                move || copy(app, relative.clone(), t!("Path", "Chemin")),
            )
            .icon(Icon::Copy)
            .into(),
            MenuEntry::item(
                t!("Copy full path", "Copier le chemin complet"),
                move || copy(app, full.clone(), t!("Path", "Chemin")),
            )
            .into(),
        ]);
        app.ui.context_menu(&event, entries);
    };
    view! {
        <button
            type="button" class="file-link" dir="ltr" data-tip=tip data-tip-code=""
            on:click=open on:contextmenu=menu
        >
            {icon}<span>{label}</span>
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_known_by_its_name() {
        let name = |path: &str, line| {
            name(&FileRef {
                path: path.into(),
                line,
            })
        };
        assert_eq!(name("src/é/chip.rs", None), "chip.rs");
        assert_eq!(name("src/chip.rs", Some(12)), "chip.rs:12");
        assert_eq!(name("src/thread/mod.rs", Some(3)), "thread/mod.rs:3");
        assert_eq!(name("mod.rs", None), "mod.rs");
    }
}
