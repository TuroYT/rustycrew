//! One changed file: its header, and what shows when it has no lines.

use super::body::{Hunks, Look};
use super::model::FileModel;
use super::{Changes, Counts};
use crate::panel::{Path, Surface, copy_path};
use crate::thread::editor;
use crate::ui::{Choice, Glyph, Icon, IconButton, InlineButton, Kind, MenuEntry, Question, Size};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::GitDiscard;
use rustycrew_proto::{ChangeKind, GitStatus};
use std::sync::Arc;
use wasm_bindgen::JsCast;

fn kind_name(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => t!("Added", "Ajouté"),
        ChangeKind::Modified => t!("Modified", "Modifié"),
        ChangeKind::Deleted => t!("Deleted", "Supprimé"),
        ChangeKind::Renamed => t!("Renamed", "Renommé"),
    }
}

/// What happened to a file.
#[component]
pub fn KindIcon(kind: ChangeKind) -> impl IntoView {
    let (icon, class) = match kind {
        ChangeKind::Added => (Icon::SquarePlus, "kind kind-added"),
        ChangeKind::Deleted => (Icon::SquareMinus, "kind kind-deleted"),
        ChangeKind::Modified => (Icon::SquareDot, "kind"),
        ChangeKind::Renamed => (Icon::SquareArrowRight, "kind"),
    };
    view! { <span class=class role="img" aria-label=kind_name(kind)><Glyph icon/></span> }
}

/// Why there are no lines to show, if that is so.
fn no_lines(file: &FileModel, spaces_hidden: bool) -> Option<&'static str> {
    if !file.lines.is_empty() {
        return None;
    }
    Some(match file.kind {
        _ if file.binary => t!("This file is not text.", "Ce fichier n’est pas du texte."),
        _ if file.truncated => t!(
            "This file is too large to show here.",
            "Ce fichier est trop grand pour être affiché ici."
        ),
        ChangeKind::Renamed => t!(
            "Renamed, with the same content.",
            "Renommé, avec le même contenu."
        ),
        ChangeKind::Added => t!("The new file is empty.", "Le nouveau fichier est vide."),
        ChangeKind::Deleted => t!(
            "The deleted file was empty.",
            "Le fichier supprimé était vide."
        ),
        ChangeKind::Modified if spaces_hidden => {
            t!("Only spaces changed.", "Seuls les espaces ont changé.")
        }
        ChangeKind::Modified => t!(
            "Only its permissions changed.",
            "Seuls ses droits ont changé."
        ),
    })
}

/// What throwing the change away does to the file.
fn discard_warning(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => t!(
            "The file is deleted. It is in no commit, so it cannot be restored.",
            "Le fichier sera supprimé. Il n’est dans aucun commit, on ne pourra pas le récupérer."
        ),
        ChangeKind::Deleted => t!(
            "The file comes back as it was in the last commit.",
            "Le fichier revient tel qu’il était au dernier commit."
        ),
        ChangeKind::Renamed => {
            t!(
                "The file gets its old name and content back. Edits made since the last commit are lost.",
                "Le fichier retrouve son ancien nom et son ancien contenu. Les modifications faites depuis le dernier commit sont perdues."
            )
        }
        ChangeKind::Modified => {
            t!(
                "The file goes back to the last commit. Edits made since then are lost.",
                "Le fichier revient au dernier commit. Les modifications faites depuis sont perdues."
            )
        }
    }
}

/// Whether the file can be opened: it still exists, and this device may read it.
fn can_open(changes: Changes, file: &FileModel) -> bool {
    file.kind != ChangeKind::Deleted && untrack(|| changes.app.shell.full_access())
}

#[component]
pub fn File(changes: Changes, file: Arc<FileModel>) -> impl IntoView {
    let app = changes.app;
    let path = StoredValue::new(file.path.clone());
    let open = Memo::new(move |_| path.with_value(|path| changes.is_open(path)));
    let selected =
        move || path.with_value(|path| changes.selected.with(|on| on.as_ref() == Some(path)));
    let toggle = move || changes.fold(&path.get_value(), !open.get_untracked());
    let on_head = move |event: web_sys::MouseEvent| {
        let target = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        let on_button = target.is_some_and(|t| t.closest("button").ok().flatten().is_some());
        if !on_button {
            toggle();
        }
    };
    let on_menu = {
        let file = file.clone();
        move |event: web_sys::MouseEvent| app.ui.context_menu(&event, menu(changes, &file))
    };
    let title = {
        let file = file.clone();
        move |_| {
            if can_open(changes, &file) {
                open_file(changes, &file);
            } else {
                toggle();
            }
        }
    };
    let (kind, additions, deletions) = (file.kind, file.additions, file.deletions);
    let old_path = file.old_path.clone();
    let truncated = file.truncated;
    let fold_label = move || {
        let verb = if open.get() {
            t!("Collapse", "Replier")
        } else {
            t!("Expand", "Déplier")
        };
        path.with_value(|path| format!("{verb} {path}"))
    };
    let body = move || {
        let file = file.clone();
        open.get().then(|| view! { <Body changes file/> })
    };
    view! {
        <section class="diff-file" class:selected=selected data-path=path.get_value()>
            <header class="diff-file-head" on:click=on_head on:contextmenu=on_menu>
                <button
                    type="button" class="diff-file-fold" aria-label=fold_label
                    aria-expanded=move || open.get().to_string() on:click=move |_| toggle()
                >
                    <Glyph icon=Signal::derive(move || {
                        if open.get() { Icon::ChevronDown } else { Icon::ChevronRight }
                    })/>
                </button>
                <KindIcon kind/>
                <button type="button" class="diff-file-title" on:click=title>
                    {old_path.map(|old| view! {
                        <Path path=old/>
                        <Glyph icon=Icon::ArrowRight/>
                    })}
                    <Path path=path.get_value()/>
                </button>
                <span class="diff-file-copy">
                    <IconButton
                        icon=Icon::Copy label={t!("Copy path", "Copier le chemin")} kind=Kind::GhostMuted size=Size::Micro
                        on:click=move |_| crate::ui::copy(app, path.get_value(), t!("Path", "Chemin"))
                    />
                </span>
                {truncated.then(|| view! {
                    <span
                        class="diff-file-partial" role="img" tabindex="0"
                        aria-label={t!("Partial diff preview", "Aperçu partiel du diff")}
                        data-tip={t!("This file is too large to show in full. Counts include all changes.", "Ce fichier est trop grand pour être affiché en entier. Les compteurs incluent tous les changements.")}
                    ><Glyph icon=Icon::Info/></span>
                })}
                <Counts additions deletions/>
            </header>
            {body}
        </section>
    }
}

fn open_file(changes: Changes, file: &FileModel) {
    let (path, line) = (file.path.clone(), file.first_line());
    crate::panel::open(changes.app, Surface::File { path, line });
}

/// The context menu of a changed file.
pub fn menu(changes: Changes, file: &Arc<FileModel>) -> Vec<MenuEntry> {
    let app = changes.app;
    let mut entries = Vec::new();
    if can_open(changes, file) {
        let file = file.clone();
        entries.push(
            MenuEntry::item(t!("Open file", "Ouvrir le fichier"), move || {
                open_file(changes, &file)
            })
            .icon(Icon::File)
            .into(),
        );
    }
    entries.push(copy_path(app, &file.path));
    if can_open(changes, file) {
        entries.extend(
            changes
                .thread_id
                .with_value(|id| editor::reveal(app, id, &file.path)),
        );
    }
    let path = file.path.clone();
    entries.push(
        MenuEntry::item(t!("Add to chat", "Ajouter à la discussion"), move || {
            let mention = crate::composer::text::mention(&path);
            crate::composer::insert(app, &format!("{mention} "));
        })
        .icon(Icon::MessageSquarePlus)
        .into(),
    );
    if untrack(|| changes.uncommitted() && app.shell.full_access()) {
        let file = file.clone();
        entries.push(MenuEntry::Separator);
        entries.push(
            MenuEntry::item(
                t!("Discard changes", "Annuler les changements"),
                move || ask_discard(changes, &file),
            )
            .icon(Icon::Undo2)
            .danger()
            .into(),
        );
    }
    entries
}

/// Asks, then throws away what was not committed of one file.
fn ask_discard(changes: Changes, file: &FileModel) {
    let app = changes.app;
    let path = file.path.clone();
    let question = Question::new(
        t!(
            format!("Discard the changes of {path}?"),
            format!("Annuler les changements de {path} ?")
        ),
        discard_warning(file.kind),
    );
    let discard = move || {
        let call = GitDiscard {
            thread_id: changes.thread_id.get_value(),
            paths: vec![path.clone()],
        };
        app.run_then(call, move |_: GitStatus| changes.refresh());
    };
    app.ui.ask(
        question,
        vec![Choice::danger(
            t!("Discard changes", "Annuler les changements"),
            discard,
        )],
    );
}

#[component]
fn Body(changes: Changes, file: Arc<FileModel>) -> impl IntoView {
    let spaces = changes
        .shown
        .with_untracked(|shown| shown.as_ref().is_some_and(|shown| shown.spaces_hidden));
    if let Some(reason) = no_lines(&file, spaces) {
        let can_open = (file.binary || file.truncated) && can_open(changes, &file);
        return view! {
            <p class="no-lines">
                {reason}
                {can_open.then(|| view! {
                    " "
                    <InlineButton on:click=move |_| open_file(changes, &file)>{t!("Open file", "Ouvrir le fichier")}</InlineButton>
                })}
            </p>
        }
        .into_any();
    }
    let truncated = file.truncated;
    let shown = changes.model(file);
    let look = Look {
        lazy: changes.lazy,
        notes: Some(changes.notes),
        find: Some(changes.find),
        on_more: untrack(|| changes.app.shell.full_access()).then(|| {
            Callback::new(move |(gap, more)| {
                changes.show_more(&shown.get_untracked(), gap, more);
            })
        }),
    };
    view! {
        <Hunks file=shown look/>
        {truncated.then(|| view! {
            <p class="no-lines">{t!("The rest of this file's changes is too large to show here.", "Le reste des changements de ce fichier est trop grand pour être affiché ici.")}</p>
        })}
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::FileDiff;

    fn file(edit: impl FnOnce(&mut FileDiff)) -> FileModel {
        let mut file = FileDiff {
            path: "a".into(),
            old_path: None,
            kind: ChangeKind::Modified,
            binary: false,
            additions: 0,
            deletions: 0,
            hunks: Vec::new(),
            truncated: false,
        };
        edit(&mut file);
        FileModel::new(file)
    }

    #[test]
    fn files_without_lines_say_why() {
        let reason = |file: FileModel, spaces| no_lines(&file, spaces).unwrap();
        assert!(reason(file(|f| f.binary = true), false).contains("not text"));
        assert!(reason(file(|f| f.truncated = true), true).contains("too large"));
        assert!(reason(file(|f| f.kind = ChangeKind::Renamed), false).contains("same content"));
        assert!(reason(file(|_| {}), true).contains("spaces"));
        assert!(reason(file(|_| {}), false).contains("permissions"));
    }
}
