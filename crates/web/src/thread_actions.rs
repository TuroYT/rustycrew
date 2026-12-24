//! What can be done to a thread from its row, its header, the palette or the keyboard.

use crate::app::App;
use crate::router::Route;
use crate::state::sidebar::neighbour;
use crate::ui::menu::MenuItem;
use crate::ui::{Choice, Icon, MenuEntry, Question, Renaming, copy};
use leptos::prelude::*;
use rustycrew_proto::rpc::{ThreadDelete, ThreadPatch, ThreadUpdate};
use rustycrew_proto::*;

/// The entries of a thread's menu.
pub fn menu(app: App, thread: &Thread) -> Vec<MenuEntry> {
    let item = |label: &str, icon: Icon, run: fn(App, Thread)| -> MenuItem {
        let thread = thread.clone();
        MenuEntry::item(label, move || run(app, thread.clone())).icon(icon)
    };
    let mut entries: Vec<MenuEntry> = Vec::new();
    if untrack(|| app.shell.full_access()) {
        let keys = |id| untrack(|| app.commands.shortcut(id));
        let pin = if thread.pinned { "Unpin" } else { "Pin" };
        let unread = if thread.is_unread() {
            "Mark as read"
        } else {
            "Mark as unread"
        };
        let settle = if thread.settled_at.is_some() {
            "Reopen"
        } else {
            "Settle"
        };
        entries.extend([
            item("Rename", Icon::Pencil, |app, t| rename(app, &t.id))
                .shortcut(keys("thread.rename"))
                .into(),
            item(pin, Icon::Pin, |app, t| toggle_pinned(app, &t)).into(),
            item(unread, Icon::Eye, |app, t| toggle_unread(app, &t)).into(),
            item(settle, Icon::Check, |app, t| toggle_settled(app, &t))
                .hint(if thread.settled_at.is_some() {
                    "Back among the active threads"
                } else {
                    "Done for now. Any message reopens it"
                })
                .disabled(thread.settled_at.is_none() && thread.status.is_busy())
                .into(),
            MenuEntry::Separator,
        ]);
    }
    entries.push(
        item("Copy thread ID", Icon::Copy, |app, t| {
            copy(app, t.id.to_string(), "Thread ID")
        })
        .into(),
    );
    if thread.workspace.branch.is_some() {
        entries.push(
            item("Copy branch name", Icon::GitBranch, |app, t| {
                copy(app, t.workspace.branch.unwrap_or_default(), "Branch name");
            })
            .into(),
        );
    }
    if untrack(|| app.shell.full_access()) {
        entries.extend([
            MenuEntry::Separator,
            item("Archive", Icon::Archive, |app, t| archive(app, &t)).into(),
            item("Delete", Icon::Trash2, |app, t| ask_delete(app, &t))
                .danger()
                .into(),
        ]);
    }
    entries
}

/// Sends a change and offers to take it back.
fn patch_with_undo(
    app: App,
    thread: &Thread,
    done: &'static str,
    patch: ThreadPatch,
    undo: ThreadPatch,
) {
    let id = thread.id.clone();
    let call = ThreadUpdate {
        id: id.clone(),
        patch,
    };
    app.run_then(call, move |_| {
        app.ui
            .toasts
            .with_action(done, "Undo", move || app.patch(&id, undo.clone()));
    });
}

/// Edits the title in the sidebar, after making its row visible.
pub fn rename(app: App, id: &ThreadId) {
    let Some(thread) = app.shell.thread_untracked(id) else {
        return;
    };
    app.prefs.update(|prefs| {
        prefs.sidebar_open = true;
        prefs.collapsed.remove(&thread.project_id);
        if thread.settled_at.is_some() {
            prefs.settled_open.insert(thread.project_id.clone());
        }
    });
    app.filter.set(String::new());
    // Matters on a small screen only, where the sidebar is a screen of its own.
    app.ui.nav_open.set(true);
    app.ui.renaming.set(Some(Renaming::Thread(id.clone())));
}

pub fn toggle_pinned(app: App, thread: &Thread) {
    let patch = ThreadPatch {
        pinned: Some(!thread.pinned),
        ..ThreadPatch::default()
    };
    app.patch(&thread.id, patch);
}

fn toggle_unread(app: App, thread: &Thread) {
    let unread = !thread.is_unread();
    app.ui.kept_unread.set(unread.then(|| thread.id.clone()));
    let patch = ThreadPatch {
        unread: Some(unread),
        ..ThreadPatch::default()
    };
    app.patch(&thread.id, patch);
}

pub fn toggle_settled(app: App, thread: &Thread) {
    let settled = |settled| ThreadPatch {
        settled: Some(settled),
        ..ThreadPatch::default()
    };
    if thread.settled_at.is_some() {
        app.patch(&thread.id, settled(false));
    } else {
        patch_with_undo(app, thread, "Thread settled", settled(true), settled(false));
    }
}

pub fn archive(app: App, thread: &Thread) {
    let archived = |archived| ThreadPatch {
        archived: Some(archived),
        ..ThreadPatch::default()
    };
    leave(app, &thread.id);
    patch_with_undo(
        app,
        thread,
        "Thread archived",
        archived(true),
        archived(false),
    );
}

/// Steps away from a thread that is about to disappear from the sidebar.
fn leave(app: App, id: &ThreadId) {
    if app.router.thread_untracked().as_ref() == Some(id) {
        let project = untrack(|| app.current_project());
        app.router.go(Route::New { project });
    }
}

pub fn ask_delete(app: App, thread: &Thread) {
    let id = thread.id.clone();
    let delete = move |delete_worktree| {
        let id = id.clone();
        move || {
            let call = ThreadDelete {
                id: id.clone(),
                delete_worktree,
            };
            app.run(call);
        }
    };
    let title = format!("Delete “{}”?", shorten(&thread.title, 60));
    let running = if thread.status.is_busy() {
        "The agent is working and will be stopped. "
    } else {
        ""
    };
    if thread.workspace.kind == WorkspaceKind::Worktree {
        let body = format!(
            "{running}The conversation is deleted for good. Its worktree at {} can go too, along with any change that is not committed there. The branch stays.",
            thread.workspace.path
        );
        let choices = vec![
            Choice::secondary("Delete thread, keep worktree", delete(false)),
            Choice::danger("Delete thread and worktree", delete(true)),
        ];
        app.ui.ask(Question::new(title, body), choices);
    } else {
        let body = format!(
            "{running}The conversation is deleted for good. Files in the project stay as they are."
        );
        let choices = vec![Choice::danger("Delete thread", delete(false))];
        app.ui.ask(Question::new(title, body), choices);
    }
}

/// At most `max` characters, the last one an ellipsis when something was cut.
pub fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(max.saturating_sub(1)).collect();
    short.push('…');
    short
}

/// The thread a command is about: the focused row of the sidebar, else the open one.
fn target(app: App) -> Option<Thread> {
    let focused = document()
        .active_element()
        .and_then(|element| element.get_attribute("data-thread"))
        .map(ThreadId::from);
    let id = focused.or_else(|| app.router.thread_untracked())?;
    app.shell.thread_untracked(&id)
}

fn visible(app: App) -> Vec<ThreadId> {
    let filtering = app
        .filter
        .with_untracked(|filter| !filter.trim().is_empty());
    app.prefs.with_untracked(|prefs| {
        app.groups
            .get_untracked()
            .visible(&prefs.collapsed, &prefs.settled_open, filtering)
    })
}

/// Registers the commands of the catalog that concern threads.
pub fn commands(app: App) {
    let on_target = |id: &'static str, run: fn(App, &Thread)| {
        app.commands.on(id, move || {
            if let Some(thread) = target(app) {
                if untrack(|| app.shell.full_access()) {
                    run(app, &thread);
                } else {
                    app.ui.toasts.error("This device is read-only.");
                }
            }
        });
    };
    on_target("thread.rename", |app, thread| rename(app, &thread.id));
    on_target("thread.pin", toggle_pinned);
    on_target("thread.settle", toggle_settled);
    on_target("thread.archive", archive);
    on_target("thread.delete", ask_delete);

    let go = move |id: Option<ThreadId>| {
        if let Some(id) = id {
            app.router.go(Route::Thread(id));
        }
    };
    let step = move |by| {
        go(neighbour(
            &visible(app),
            app.router.thread_untracked().as_ref(),
            by,
        ));
    };
    app.commands.on("thread.next", move || step(1));
    app.commands.on("thread.previous", move || step(-1));
    app.commands.on("thread.waiting", move || {
        let next = app
            .groups
            .with_untracked(|groups| groups.needs_you.first().cloned());
        if next.is_none() {
            app.ui.toasts.info("No thread is waiting for you");
        }
        go(next);
    });
    const JUMPS: [&str; 9] = [
        "thread.jump.1",
        "thread.jump.2",
        "thread.jump.3",
        "thread.jump.4",
        "thread.jump.5",
        "thread.jump.6",
        "thread.jump.7",
        "thread.jump.8",
        "thread.jump.9",
    ];
    for (at, id) in JUMPS.into_iter().enumerate() {
        app.commands
            .on(id, move || go(visible(app).get(at).cloned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_cut_between_characters() {
        assert_eq!(shorten("abc", 3), "abc");
        assert_eq!(shorten("abcd", 3), "ab…");
        assert_eq!(shorten("é🦀éé", 3), "é🦀…");
        assert_eq!(shorten("", 0), "");
        assert_eq!(shorten("ab", 0), "…");
    }
}
