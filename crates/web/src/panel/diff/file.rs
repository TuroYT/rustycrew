//! One changed file: its header, and what shows when it has no lines.

use super::body::Hunks;
use super::model::FileModel;
use super::{Changes, Counts};
use crate::app::App;
use crate::panel::Surface;
use crate::panel::{Path, copy_path};
use crate::ui::{Button, Choice, Glyph, Icon, MenuButton, MenuEntry, Question};
use leptos::prelude::*;
use rustycrew_proto::rpc::GitDiscard;
use rustycrew_proto::{ChangeKind, GitStatus, ThreadId};
use std::sync::Arc;

pub fn kind_name(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "Added",
        ChangeKind::Modified => "Modified",
        ChangeKind::Deleted => "Deleted",
        ChangeKind::Renamed => "Renamed",
    }
}

/// `A`, `M`, `D` or `R`, named for those who do not know the letters.
#[component]
pub fn KindMark(kind: ChangeKind) -> impl IntoView {
    let name = kind_name(kind);
    let class = match kind {
        ChangeKind::Added => "kind kind-added",
        ChangeKind::Deleted => "kind kind-deleted",
        ChangeKind::Modified | ChangeKind::Renamed => "kind",
    };
    view! { <span class=class role="img" aria-label=name data-tip=name>{&name[..1]}</span> }
}

/// Why there are no lines to show, if that is so.
fn no_lines(file: &FileModel, spaces_hidden: bool) -> Option<&'static str> {
    if !file.lines.is_empty() {
        return None;
    }
    Some(match file.kind {
        _ if file.binary => "This file is not text.",
        _ if file.truncated => "This file is too large to show here.",
        ChangeKind::Renamed => "Renamed, with the same content.",
        ChangeKind::Added => "The new file is empty.",
        ChangeKind::Deleted => "The deleted file was empty.",
        ChangeKind::Modified if spaces_hidden => "Only spaces changed.",
        ChangeKind::Modified => "Only its permissions changed.",
    })
}

/// What throwing the change away does to the file.
fn discard_warning(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "The file is deleted. It is in no commit, so it cannot be restored.",
        ChangeKind::Deleted => "The file comes back as it was in the last commit.",
        ChangeKind::Renamed => {
            "The file gets its old name and content back. Edits made since the last commit are lost."
        }
        ChangeKind::Modified => {
            "The file goes back to the last commit. Edits made since then are lost."
        }
    }
}

/// A line of the list at the top.
#[component]
pub fn ListRow(changes: Changes, file: Arc<FileModel>) -> impl IntoView {
    let (additions, deletions) = (file.additions, file.deletions);
    let viewed = {
        let file = file.clone();
        move || changes.is_viewed(&file)
    };
    let path = file.path.clone();
    view! {
        <li>
            <button
                type="button" class="file-row" class:viewed=viewed
                on:click=move |_| changes.reveal(&path)
            >
                <KindMark kind=file.kind/>
                <Path path=file.path.clone()/>
                <Counts additions deletions/>
            </button>
        </li>
    }
}

#[component]
pub fn File(changes: Changes, file: Arc<FileModel>) -> impl IntoView {
    let app = changes.app;
    let open = {
        let file = file.clone();
        Memo::new(move |_| changes.is_open(&file))
    };
    let viewed = {
        let file = file.clone();
        Memo::new(move |_| changes.is_viewed(&file))
    };
    let toggle = {
        let path = file.path.clone();
        move |_| changes.fold(&path, !open.get_untracked())
    };
    let mark = {
        let file = file.clone();
        move |event| changes.mark(&file, event_target_checked(&event))
    };
    let entries = {
        let file = file.clone();
        move || menu(changes, &file)
    };
    let can_open = file.kind != ChangeKind::Deleted;
    let body = {
        let file = file.clone();
        move || {
            let file = file.clone();
            open.get().then(|| body(changes, file))
        }
    };
    let (additions, deletions) = (file.additions, file.deletions);
    view! {
        <section class="diff-file" data-path=file.path.clone() aria-label=file.path.clone()>
            <header class="diff-file-head">
                <button
                    type="button" class="diff-file-toggle"
                    aria-expanded=move || open.get().to_string()
                    on:click=toggle
                >
                    <Glyph icon=Signal::derive(move || {
                        if open.get() { Icon::ChevronDown } else { Icon::ChevronRight }
                    })/>
                    <KindMark kind=file.kind/>
                    <span class="diff-file-name">
                        <Path path=file.path.clone()/>
                        {file.old_path.clone().map(|old| view! {
                            <small class="diff-file-old">"was "<span class="mono">{old}</span></small>
                        })}
                    </span>
                    <Counts additions deletions/>
                </button>
                <label class="diff-file-viewed">
                    <input type="checkbox" prop:checked=viewed on:change=mark/>
                    "Viewed"
                </label>
                {(can_open && untrack(|| app.shell.full_access())).then(|| {
                    let file = file.clone();
                    let open = move |_| open_file(changes, &file);
                    view! { <crate::ui::IconButton icon=Icon::File label="Open file" on:click=open/> }
                })}
                <MenuButton label="File actions" entries><Glyph icon=Icon::Ellipsis/></MenuButton>
            </header>
            {body}
        </section>
    }
}

fn open_file(changes: Changes, file: &FileModel) {
    let (path, line) = (file.path.clone(), file.first_line());
    crate::panel::open(changes.app, Surface::File { path, line });
}

fn menu(changes: Changes, file: &Arc<FileModel>) -> Vec<MenuEntry> {
    let mut entries = vec![copy_path(changes.app, &file.path)];
    let may_discard = untrack(|| changes.uncommitted() && changes.app.shell.full_access());
    if may_discard {
        let file = file.clone();
        entries.push(MenuEntry::Separator);
        entries.push(
            MenuEntry::item("Discard changes", move || {
                let again = move |_| {
                    let _ = changes.again.try_update(|times| *times += 1);
                };
                let id = changes.thread_id.get_value();
                ask_discard(changes.app, id, file.path.clone(), file.kind, again);
            })
            .icon(Icon::Undo2)
            .danger()
            .into(),
        );
    }
    entries
}

/// Asks, then throws away what was not committed of one file.
pub fn ask_discard(
    app: App,
    thread_id: ThreadId,
    path: String,
    kind: ChangeKind,
    then: impl Fn(GitStatus) + Copy + Send + Sync + 'static,
) {
    let question = Question::new(
        format!("Discard the changes of {path}?"),
        discard_warning(kind),
    );
    let discard = move || {
        let call = GitDiscard {
            thread_id: thread_id.clone(),
            paths: vec![path.clone()],
        };
        app.run_then(call, then);
    };
    app.ui
        .ask(question, vec![Choice::danger("Discard changes", discard)]);
}

fn body(changes: Changes, file: Arc<FileModel>) -> AnyView {
    let app = changes.app;
    let spaces = changes
        .shown
        .with_untracked(|shown| shown.as_ref().is_some_and(|(_, spaces)| *spaces));
    if let Some(reason) = no_lines(&file, spaces) {
        let can_open = file.kind != ChangeKind::Deleted
            && (file.binary || file.truncated)
            && untrack(|| app.shell.full_access());
        return view! {
            <div class="no-lines">
                <p>{reason}</p>
                {can_open.then(|| view! {
                    <Button on:click=move |_| open_file(changes, &file)>"Open file"</Button>
                })}
            </div>
        }
        .into_any();
    }
    let truncated = file.truncated;
    view! {
        <Hunks file lazy=changes.lazy notes=Some(changes.notes)/>
        {truncated.then(|| view! {
            <p class="no-lines">"The rest of this file's changes is too large to show here."</p>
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
