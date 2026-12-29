//! What can be done to a thread, or to several, from a row, a menu, the palette or a key.
//!
//! A change shows at once, by the rules the server will apply. When the server refuses it,
//! the thread goes back to where it was and a message says why.

use crate::app::App;
use crate::clock;
use crate::router::{Route, Section};
use crate::sidebar::Done;
use crate::sidebar::state::visible;
use crate::state::sidebar::{after_leaving, neighbour};
use crate::ui::menu::MenuItem;
use crate::ui::{Choice, Icon, MenuEntry, Overlay, Question, Renaming, Toast, copy};
use futures_util::future::join_all;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{
    EditorOpen, EditorsList, ProjectFromThread, SessionRestart, ThreadDelete, ThreadPatch,
    ThreadReorder, ThreadRetitle, ThreadSection, ThreadUpdate,
};
use rustycrew_proto::*;
use std::collections::BTreeSet;

// Changes

/// Shows a failure: what did not work, then why.
fn refuse(app: App, failed: &str, why: String) {
    app.ui.toasts.show(Toast::error(failed).text(why));
}

/// Gives a thread back the place it had, and keeps what else changed since.
fn put_back(app: App, before: &Thread) {
    if let Some(now) = app.shell.thread_untracked(&before.id) {
        app.shell.put_thread(Thread {
            pinned: before.pinned,
            pin_order_key: before.pin_order_key.clone(),
            active_order_key: before.active_order_key.clone(),
            active_order_at: before.active_order_at,
            settled_at: before.settled_at,
            unsettled_at: before.unsettled_at,
            auto_settle: before.auto_settle,
            snoozed_until: before.snoozed_until,
            snoozed_at: before.snoozed_at,
            woke_at: before.woke_at,
            archived_at: before.archived_at,
            last_visited_at: before.last_visited_at,
            ..now
        });
    }
}

/// The thread as the patch leaves it, or why the server would refuse.
fn foresee(thread: &Thread, patch: &ThreadPatch, now: Millis) -> Result<Thread, RpcError> {
    let background = match thread.reason {
        Some(StatusReason::Background { count, .. }) => count,
        _ => 0,
    };
    // Only the server knows about queued messages.
    thread.check_place(patch, 0, background, now)?;
    let mut after = thread.clone();
    after.apply_place(patch, now);
    Ok(after)
}

/// Applies a patch to threads. `done` gets those it worked for, as they were before.
fn change(
    app: App,
    threads: Vec<Thread>,
    patch: ThreadPatch,
    failed: &'static str,
    done: impl FnOnce(Vec<Thread>) + 'static,
) {
    let now = clock::now();
    let mut refused = None;
    let mut calls = Vec::new();
    for thread in threads {
        match foresee(&thread, &patch, now) {
            Ok(after) => {
                app.shell.put_thread(after);
                let id = thread.id.clone();
                let patch = patch.clone();
                let reply = app.net.call(ThreadUpdate { id, patch });
                calls.push(async move { (thread, reply.await) });
            }
            Err(error) => refused = Some(error.message),
        }
    }
    spawn_local(async move {
        let mut worked = Vec::new();
        for (before, reply) in join_all(calls).await {
            match reply {
                Ok(_) => worked.push(before),
                Err(error) => {
                    put_back(app, &before);
                    refused = Some(error.message);
                }
            }
        }
        if let Some(why) = refused {
            refuse(app, failed, why);
        }
        if !worked.is_empty() {
            done(worked);
        }
    });
}

fn threads(app: App, ids: &[ThreadId]) -> Vec<Thread> {
    ids.iter()
        .filter_map(|id| app.shell.thread_untracked(id))
        .collect()
}

/// The cards on screen, from which the next one to open is taken.
fn cards(app: App) -> Vec<ThreadId> {
    let mut cards = visible(app);
    app.sidebar.listed.with_untracked(|listed| {
        let aside = [&listed.sections.snoozed, &listed.sections.settled];
        cards.retain(|id| !aside.iter().any(|ids| ids.contains(id)));
    });
    cards
}

/// Opens the next card when the open thread is among those put aside.
fn leave(app: App, gone: &[Thread], cards: &[ThreadId]) {
    let Some(open) = app.router.thread_untracked() else {
        return;
    };
    let Some(thread) = gone.iter().find(|thread| thread.id == open) else {
        return;
    };
    let gone: BTreeSet<ThreadId> = gone.iter().map(|thread| thread.id.clone()).collect();
    app.router.go(match after_leaving(cards, &open, &gone) {
        Some(next) => Route::Thread(next),
        None => Route::New {
            project: Some(thread.project_id.clone()),
        },
    });
}

/// Pins threads again where they were in the list `order`.
fn pin_back(app: App, before: &[Thread], order: &[ThreadId]) {
    for thread in before.iter().filter(|thread| thread.pinned) {
        if thread.pin_order_key.is_none() {
            let patch = ThreadPatch {
                pinned: Some(true),
                ..ThreadPatch::default()
            };
            change(
                app,
                threads(app, std::slice::from_ref(&thread.id)),
                patch,
                t!("Failed to pin thread", "Impossible d’épingler le fil"),
                |_| {},
            );
            continue;
        }
        let below = order.iter().skip_while(|id| **id != thread.id).skip(1);
        let is_pinned = |id: &&ThreadId| app.shell.thread_untracked(id).is_some_and(|t| t.pinned);
        let next = below.into_iter().find(is_pinned).cloned();
        reorder(app, thread.id.clone(), ThreadSection::Pinned, next);
    }
}

/// Settles threads, or brings one back.
pub fn settle(app: App, ids: &[ThreadId]) {
    let cards = cards(app);
    let pins = app
        .sidebar
        .listed
        .with_untracked(|l| l.sections.pinned.clone());
    let mut open = threads(app, ids);
    open.retain(|thread| thread.settled_at.is_none());
    let settled = |on| ThreadPatch {
        settled: Some(on),
        ..ThreadPatch::default()
    };
    change(
        app,
        open,
        settled(true),
        t!("Failed to settle thread", "Impossible de classer le fil"),
        move |done| {
            leave(app, &done, &cards);
            app.sidebar.undo.offer(Done::Settled, done.len(), move || {
                let ids: Vec<ThreadId> = done.iter().map(|thread| thread.id.clone()).collect();
                unsettle(app, &ids);
                pin_back(app, &done, &pins);
            });
        },
    );
}

pub fn unsettle(app: App, ids: &[ThreadId]) {
    let patch = ThreadPatch {
        settled: Some(false),
        ..ThreadPatch::default()
    };
    change(
        app,
        threads(app, ids),
        patch,
        t!("Failed to un-settle thread", "Impossible de rouvrir le fil"),
        |_| {},
    );
}

/// Puts threads aside until a time.
pub fn snooze(app: App, ids: &[ThreadId], until: Millis) {
    let cards = cards(app);
    let patch = ThreadPatch {
        snoozed_until: Some(Some(until)),
        ..ThreadPatch::default()
    };
    app.sidebar.clear_selection();
    change(
        app,
        threads(app, ids),
        patch,
        t!(
            "Could not snooze thread",
            "Impossible de mettre le fil en pause"
        ),
        move |done| {
            leave(app, &done, &cards);
            app.sidebar.undo.offer(Done::Snoozed, done.len(), move || {
                let ids: Vec<ThreadId> = done.iter().map(|thread| thread.id.clone()).collect();
                wake(app, &ids);
            });
        },
    );
}

pub fn wake(app: App, ids: &[ThreadId]) {
    let patch = ThreadPatch {
        snoozed_until: Some(None),
        ..ThreadPatch::default()
    };
    change(
        app,
        threads(app, ids),
        patch,
        t!("Failed to wake thread", "Impossible de réveiller le fil"),
        |_| {},
    );
}

fn pin(app: App, id: &ThreadId) {
    let patch = ThreadPatch {
        pinned: Some(true),
        ..ThreadPatch::default()
    };
    change(
        app,
        threads(app, std::slice::from_ref(id)),
        patch,
        t!("Failed to pin thread", "Impossible d’épingler le fil"),
        |_| {},
    );
}

/// Unpins threads, after a question when the user wants one.
pub fn unpin(app: App, ids: &[ThreadId]) {
    let mut pinned = threads(app, ids);
    pinned.retain(|thread| thread.pinned);
    if pinned.is_empty() {
        return;
    }
    let title = question(t!("Unpin", "Désépingler"), &pinned);
    let run = move || {
        let order = app
            .sidebar
            .listed
            .with_untracked(|l| l.sections.pinned.clone());
        let patch = ThreadPatch {
            pinned: Some(false),
            ..ThreadPatch::default()
        };
        change(
            app,
            pinned.clone(),
            patch,
            t!("Failed to unpin thread", "Impossible de désépingler le fil"),
            move |done| {
                app.sidebar.undo.offer(Done::Unpinned, done.len(), move || {
                    pin_back(app, &done, &order);
                });
            },
        );
    };
    if app.prefs.with_untracked(|p| p.confirm_unpin) {
        let body = t!(
            "It goes back among the active threads.",
            "Il revient parmi les fils actifs."
        );
        app.ui.ask(
            Question::new(title, body),
            vec![Choice::primary(t!("Unpin", "Désépingler"), run)],
        );
    } else {
        run();
    }
}

pub fn toggle_pinned(app: App, thread: &Thread) {
    if thread.pinned {
        unpin(app, std::slice::from_ref(&thread.id));
    } else {
        pin(app, &thread.id);
    }
}

fn toggle_settled(app: App, thread: &Thread) {
    let ids = std::slice::from_ref(&thread.id);
    if thread.settled_at.is_some() {
        unsettle(app, ids);
    } else {
        settle(app, ids);
    }
}

pub fn mark_unread(app: App, ids: &[ThreadId]) {
    let open = app.router.thread_untracked();
    if let Some(open) = open.filter(|open| ids.contains(open)) {
        app.ui.kept_unread.set(Some(open));
    }
    let patch = ThreadPatch {
        unread: Some(true),
        ..ThreadPatch::default()
    };
    let mut ended = threads(app, ids);
    // Nothing ended in the others yet, so there is nothing to mark.
    if ended.len() > 1 {
        ended.retain(|thread| thread.last_turn_ended_at.is_some());
    }
    change(
        app,
        ended,
        patch,
        t!(
            "Failed to mark thread unread",
            "Impossible de marquer le fil comme non lu"
        ),
        |_| {},
    );
}

pub fn archive(app: App, ids: &[ThreadId]) {
    let found = threads(app, ids);
    if found.is_empty() {
        return;
    }
    let title = question(t!("Archive", "Archiver"), &found);
    let archived = |on| ThreadPatch {
        archived: Some(on),
        ..ThreadPatch::default()
    };
    let run = move || {
        let cards = cards(app);
        change(
            app,
            found.clone(),
            archived(true),
            t!("Failed to archive thread", "Impossible d’archiver le fil"),
            move |done| {
                leave(app, &done, &cards);
                app.sidebar.undo.offer(Done::Archived, done.len(), move || {
                    let ids: Vec<ThreadId> = done.iter().map(|thread| thread.id.clone()).collect();
                    let failed = t!("Failed to restore thread", "Impossible de restaurer le fil");
                    change(app, threads(app, &ids), archived(false), failed, |_| {});
                });
            },
        );
    };
    if app.prefs.with_untracked(|p| p.confirm_archive) {
        let body = t!(
            "It leaves the list. Archived threads are in the settings.",
            "Il quitte la liste. Les fils archivés sont dans les réglages."
        );
        app.ui.ask(
            Question::new(title, body),
            vec![Choice::primary(t!("Archive", "Archiver"), run)],
        );
    } else {
        run();
    }
}

/// Whether the worktree of a thread was made for it. The user made those that past sessions
/// ran in.
fn owns_worktree(thread: &Thread) -> bool {
    thread.workspace.kind == WorkspaceKind::Worktree && !thread.workspace.borrowed
}

fn delete(app: App, gone: Vec<Thread>, delete_worktree: bool) {
    let cards = cards(app);
    let calls = gone.into_iter().map(|thread| {
        let call = ThreadDelete {
            id: thread.id.clone(),
            delete_worktree: delete_worktree && owns_worktree(&thread),
        };
        let reply = app.net.call(call);
        async move { (thread, reply.await) }
    });
    let calls: Vec<_> = calls.collect();
    spawn_local(async move {
        let mut gone = Vec::new();
        for (thread, reply) in join_all(calls).await {
            match reply {
                Ok(()) => gone.push(thread),
                Err(error) => refuse(
                    app,
                    t!("Failed to delete thread", "Impossible de supprimer le fil"),
                    error.message,
                ),
            }
        }
        leave(app, &gone, &cards);
    });
}

/// `Delete thread “Fix login”?`, `Delete 3 threads?`
fn question(verb: &str, threads: &[Thread]) -> String {
    match threads {
        [thread] => {
            let title = shorten(&thread.title, 60);
            t!(
                format!("{verb} thread “{title}”?"),
                format!("{verb} le fil « {title} » ?")
            )
        }
        threads => t!(
            format!("{verb} {} threads?", threads.len()),
            format!("{verb} {} fils ?", threads.len())
        ),
    }
}

/// Deletes threads for good, after a question unless the user turned it off.
pub fn ask_delete(app: App, ids: &[ThreadId]) {
    let gone = threads(app, ids);
    if gone.is_empty() {
        return;
    }
    if !app.prefs.with_untracked(|p| p.confirm_delete) {
        return delete(app, gone, false);
    }
    let one = gone.len() == 1;
    let mut body = String::new();
    if gone.iter().any(|thread| thread.is_at_work()) {
        body.push_str(t!(
            "Work in progress will be stopped. ",
            "Le travail en cours sera arrêté. "
        ));
    }
    body.push_str(if one {
        t!(
            "This permanently clears conversation history for this thread.",
            "L’historique de la conversation de ce fil sera définitivement effacé."
        )
    } else {
        t!(
            "This permanently clears the conversation history of these threads.",
            "L’historique des conversations de ces fils sera définitivement effacé."
        )
    });
    let worktree = gone.iter().find(|thread| owns_worktree(thread));
    let title = question(t!("Delete", "Supprimer"), &gone);
    let run = |with_worktree| {
        let gone = gone.clone();
        move || delete(app, gone.clone(), with_worktree)
    };
    let choices = match worktree {
        None => vec![Choice::danger(t!("Delete", "Supprimer"), run(false))],
        Some(thread) => {
            body.push_str(&if one {
                t!(
                    format!(
                        "\n\nIts worktree at {} can go too, along with any change that is not committed there. The branch stays.",
                        thread.workspace.path
                    ),
                    format!(
                        "\n\nSon worktree dans {} peut aussi être supprimé, avec toutes les modifications non commitées qu’il contient. La branche est conservée.",
                        thread.workspace.path
                    )
                )
            } else {
                t!(
                    "\n\nTheir worktrees can go too, along with any change that is not committed there. The branches stay.",
                    "\n\nLeurs worktrees peuvent aussi être supprimés, avec toutes les modifications non commitées qu’ils contiennent. Les branches sont conservées."
                )
                .to_owned()
            });
            let conversation_only = if one {
                t!("Delete thread", "Supprimer le fil")
            } else {
                t!("Delete threads", "Supprimer les fils")
            };
            vec![
                Choice::secondary(conversation_only, run(false)),
                Choice::danger(
                    t!("Delete with worktree", "Supprimer avec le worktree"),
                    run(true),
                ),
            ]
        }
    };
    app.ui.ask(Question::new(title, body), choices);
}

/// Has the titles written again from the conversations.
pub fn regenerate_titles(app: App, ids: &[ThreadId]) {
    for id in ids {
        let retitling = app.sidebar.retitling;
        if retitling.with_untracked(|busy| busy.contains(id)) {
            continue;
        }
        retitling.update(|busy| {
            busy.insert(id.clone());
        });
        let id = id.clone();
        app.net
            .call_then(ThreadRetitle { id: id.clone() }, move |reply| {
                retitling.update(|busy| {
                    busy.remove(&id);
                });
                if let Err(error) = reply {
                    refuse(
                        app,
                        t!(
                            "Failed to regenerate title",
                            "Impossible de régénérer le titre"
                        ),
                        error.message,
                    );
                }
            });
    }
}

/// Puts a thread right above `before`, or last in the section.
pub fn reorder(app: App, id: ThreadId, section: ThreadSection, before: Option<ThreadId>) {
    let now = clock::now();
    let all: Vec<Thread> = app.shell.threads.with_untracked(|threads| {
        threads
            .values()
            .map(|thread| thread.get_untracked())
            .collect()
    });
    let Some(place) = arrange(&all, &id, section, before.as_ref(), now) else {
        return;
    };
    let mut touched = Vec::new();
    for thread in &all {
        let key = if thread.id == id {
            Some(place.key.clone())
        } else {
            let others = &place.others;
            others
                .iter()
                .find(|(other, _)| *other == thread.id)
                .map(|(_, key)| key.clone())
        };
        if let Some(key) = key {
            touched.push(thread.clone());
            let mut moved = thread.clone();
            moved.put(section, key, now);
            app.shell.put_thread(moved);
        }
    }
    let call = ThreadReorder {
        id,
        section,
        before,
    };
    app.net.call_then(call, move |reply| {
        if let Err(error) = reply {
            touched.iter().for_each(|before| put_back(app, before));
            refuse(
                app,
                t!("Failed to move thread", "Impossible de déplacer le fil"),
                error.message,
            );
        }
    });
}

/// Edits the title in the sidebar, after making its row visible.
pub fn rename(app: App, id: &ThreadId) {
    use crate::prefs::Shelf;
    use crate::state::sidebar::Place;
    let Some(thread) = app.shell.thread_untracked(id) else {
        return;
    };
    let is_in = |place| {
        app.sidebar
            .listed
            .with_untracked(|listed| listed.sections.of(place).contains(id))
    };
    let shelf = [
        (Place::Working, Shelf::Working),
        (Place::Snoozed, Shelf::Snoozed),
        (Place::Settled, Shelf::Settled),
    ]
    .into_iter()
    .find(|(place, _)| is_in(*place));
    app.prefs.update(|prefs| {
        prefs.sidebar_open = true;
        prefs.collapsed.remove(&thread.project_id);
        if let Some((_, shelf)) = shelf {
            prefs.shelves_open.insert(shelf);
        }
        if !prefs.project_filter.is_empty() && !prefs.project_filter.contains(&thread.project_id) {
            prefs.project_filter.clear();
        }
    });
    if !visible(app).contains(id) {
        app.sidebar.settled_shown.set(usize::MAX);
        app.sidebar.unfolded.update(|open| {
            open.insert(thread.project_id.clone());
        });
    }
    app.sidebar.query.set(String::new());
    // Matters on a small screen only, where the sidebar is a screen of its own.
    app.ui.nav_open.set(true);
    app.ui.renaming.set(Some(Renaming::Thread(id.clone())));
}

pub fn copy_link(app: App, id: &ThreadId) {
    let link = app.link_to(Route::Thread(id.clone()));
    copy(app, link, t!("Link", "Lien"));
}

/// Restarts the agent of a thread. Asks only when something would be interrupted.
pub fn restart_agent(app: App, id: ThreadId) {
    let is_busy = app
        .shell
        .thread_untracked(&id)
        .is_some_and(|thread| thread.is_at_work());
    let restart = move || {
        app.run_then(
            SessionRestart {
                thread_id: id.clone(),
            },
            move |()| {
                app.ui.toasts.show(
                    Toast::success(t!(
                        "Agent session will restart",
                        "La session de l’agent va redémarrer"
                    ))
                    .text(t!(
                        "Your next message restarts the agent. This conversation is kept.",
                        "Votre prochain message relance l’agent. Cette conversation est conservée."
                    )),
                );
            },
        );
    };
    if !is_busy {
        return restart();
    }
    app.ui.ask(
        Question::new(
            t!("Restart the agent now?", "Redémarrer l’agent maintenant ?"),
            t!("It is working. The turn stops here, and the conversation goes on with your next message.", "Il travaille. Le tour s’arrête ici et la conversation reprendra avec votre prochain message."),
        ),
        vec![Choice::danger(t!("Stop and restart", "Arrêter et redémarrer"), restart)],
    );
}

fn open_editor(app: App, thread: &Thread) {
    let id = thread.id.clone();
    let wanted = app.prefs.with_untracked(|p| p.default_editor.clone());
    app.run_then(EditorsList {}, move |editors| {
        let chosen = editors
            .iter()
            .find(|editor| Some(&editor.id) == wanted.as_ref())
            .or_else(|| editors.first());
        let Some(editor) = chosen else {
            let why = t!("No editor was found on the computer of the server, or this page is open from another one.", "Aucun éditeur trouvé sur l’ordinateur du serveur, ou cette page est ouverte depuis un autre.");
            return refuse(app, t!("Could not open the folder", "Impossible d’ouvrir le dossier"), why.into());
        };
        app.run(EditorOpen {
            folder: FolderRef::Thread(id),
            editor: editor.id.clone(),
            path: None,
            line: None,
        });
    });
}

// Menus

type Run = fn(App, &[ThreadId]);

fn on_threads(app: App, ids: &[ThreadId], label: impl Into<String>, run: Run) -> MenuItem {
    let ids = ids.to_vec();
    MenuEntry::item(label, move || run(app, &ids))
}

fn copy_other(app: App, thread: &Thread) -> MenuItem {
    let (id, workspace) = (thread.id.to_string(), thread.workspace.clone());
    MenuEntry::submenu(t!("Copy other", "Copier autre chose"), move || {
        let entry = |label: &'static str, text: String| {
            MenuEntry::item(label, move || copy(app, text.clone(), label)).into()
        };
        let mut entries = vec![entry(t!("Thread ID", "ID du fil"), id.clone())];
        entries.extend(
            workspace
                .branch
                .clone()
                .map(|branch| entry(t!("Branch", "Branche"), branch)),
        );
        entries.push(entry(t!("Path", "Chemin"), workspace.path.clone()));
        entries
    })
}

pub fn open_project_settings(app: App) {
    app.router.go(Route::Settings(Section::Projects));
}

/// The menu of a row: text only.
pub fn row_menu(app: App, thread: &Thread) -> Vec<MenuEntry> {
    let ids = std::slice::from_ref(&thread.id);
    let on = |label: &str, run: Run| on_threads(app, ids, label, run);
    let link = on(t!("Copy link", "Copier le lien"), |app, ids| {
        copy_link(app, &ids[0])
    });
    let copies = [link.into(), copy_other(app, thread).into()];
    if !untrack(|| app.shell.full_access()) {
        return copies.to_vec();
    }
    let mut entries: Vec<MenuEntry> = vec![
        if thread.pinned {
            on(t!("Unpin", "Désépingler"), unpin)
        } else {
            on(t!("Pin", "Épingler"), |app, ids| pin(app, &ids[0]))
        }
        .into(),
        snooze_item(
            app,
            thread,
            t!("Snooze", "Mettre en pause"),
            t!("Wake", "Réveiller"),
        )
        .into(),
        if thread.settled_at.is_some() {
            on(t!("Un-settle", "Rouvrir"), unsettle)
        } else {
            on(t!("Settle", "Classer"), settle)
        }
        .into(),
        on(t!("Mark unread", "Marquer comme non lu"), mark_unread)
            .disabled(thread.last_turn_ended_at.is_none() || thread.is_unread())
            .into(),
        MenuEntry::Separator,
        on(t!("Rename…", "Renommer…"), |app, ids| {
            rename(app, &ids[0])
        })
        .into(),
        retitle_item(app, thread).into(),
        MenuEntry::Separator,
    ];
    entries.extend(move_items(app, thread).map(MenuEntry::from));
    entries.push(MenuEntry::Separator);
    entries.extend(copies);
    entries.extend([
        MenuEntry::Separator,
        on(t!("Archive", "Archiver"), archive)
            .disabled(thread.is_at_work())
            .into(),
        delete_item(app, ids).into(),
    ]);
    entries
}

/// Another project, and for a thread that has none, one made of its folder.
fn move_items(app: App, thread: &Thread) -> impl Iterator<Item = MenuItem> {
    let ids = std::slice::from_ref(&thread.id);
    let busy = thread.is_at_work();
    let elsewhere = on_threads(
        app,
        ids,
        t!("Move to project…", "Déplacer vers un projet…"),
        |app, ids| {
            app.ui.show(Overlay::MoveThread(ids[0].clone()));
        },
    );
    let has_none = app.shell.is_scratch_untracked(&thread.project_id);
    let own = has_none.then(|| {
        on_threads(
            app,
            ids,
            t!("Turn into project", "Transformer en projet"),
            turn_into_project,
        )
    });
    std::iter::once(elsewhere)
        .chain(own)
        .map(move |item| item.disabled(busy))
}

/// Makes a project of the folder of a thread that has none.
fn turn_into_project(app: App, ids: &[ThreadId]) {
    let call = ProjectFromThread {
        thread_id: ids[0].clone(),
    };
    app.net.call_then(call, move |reply| match reply {
        Ok(project) => app.ui.toasts.info(t!(
            format!("\"{}\" is a project now", project.name),
            format!("« {} » est maintenant un projet", project.name)
        )),
        Err(error) => refuse(
            app,
            t!(
                "Failed to turn the thread into a project",
                "Impossible de transformer le fil en projet"
            ),
            error.message,
        ),
    });
}

fn snooze_item(app: App, thread: &Thread, snooze: &str, wake_up: &str) -> MenuItem {
    let ids = vec![thread.id.clone()];
    if thread.is_snoozed() {
        return MenuEntry::item(wake_up, move || wake(app, &ids));
    }
    MenuEntry::submenu(snooze, move || {
        crate::sidebar::snooze::entries(app, ids.clone())
    })
    .disabled(thread.status == ThreadStatus::NeedsApproval)
}

fn retitle_item(app: App, thread: &Thread) -> MenuItem {
    let busy = app
        .sidebar
        .retitling
        .with_untracked(|busy| busy.contains(&thread.id));
    let label = if busy {
        t!("Regenerating…", "Régénération…")
    } else {
        t!("Regenerate title", "Régénérer le titre")
    };
    on_threads(
        app,
        std::slice::from_ref(&thread.id),
        label,
        regenerate_titles,
    )
    .disabled(busy)
}

fn delete_item(app: App, ids: &[ThreadId]) -> MenuItem {
    let asks = app.prefs.with_untracked(|p| p.confirm_delete);
    let label = if asks {
        t!("Delete…", "Supprimer…")
    } else {
        t!("Delete", "Supprimer")
    };
    on_threads(app, ids, label, ask_delete).danger()
}

/// The menu of several selected rows.
pub fn selection_menu(app: App, ids: &[ThreadId]) -> Vec<MenuEntry> {
    let found = threads(app, ids);
    let count = |keep: fn(&Thread) -> bool| found.iter().filter(|thread| keep(thread)).count();
    let on = |label: &str, count: usize, run: Run| {
        on_threads(app, ids, format!("{label} ({count})"), run).disabled(count == 0)
    };
    let all = found.len();
    let mut entries = Vec::new();
    let pinned = count(|thread| thread.pinned);
    if pinned > 0 {
        entries.push(on(t!("Unpin", "Désépingler"), pinned, unpin).into());
    }
    let targets = ids.to_vec();
    let snooze = move || crate::sidebar::snooze::entries(app, targets.clone());
    entries.extend([
        MenuEntry::submenu(
            t!(
                format!("Snooze ({all})"),
                format!("Mettre en pause ({all})")
            ),
            snooze,
        )
        .into(),
        on(
            t!("Settle", "Classer"),
            count(|t| t.settled_at.is_none()),
            settle,
        )
        .into(),
        on(
            t!("Mark unread", "Marquer comme non lu"),
            count(|t| t.last_turn_ended_at.is_some()),
            mark_unread,
        )
        .into(),
        MenuEntry::Separator,
        on(
            t!("Regenerate titles", "Régénérer les titres"),
            all,
            regenerate_titles,
        )
        .into(),
        MenuEntry::Separator,
        on(t!("Delete", "Supprimer"), all, ask_delete)
            .danger()
            .into(),
    ]);
    entries
}

/// The part of the menu of an open thread that is about its place in the list.
pub fn menu(app: App, thread: &Thread) -> Vec<MenuEntry> {
    let ids = std::slice::from_ref(&thread.id);
    let on = |label: &str, icon: Icon, run: Run| on_threads(app, ids, label, run).icon(icon);
    let keys = |id| untrack(|| app.commands.shortcut(id));
    let copies = [
        on(t!("Copy link", "Copier le lien"), Icon::Link, |app, ids| {
            copy_link(app, &ids[0])
        })
        .shortcut(keys("thread.copy_link"))
        .into(),
        copy_other(app, thread).icon(Icon::Copy).into(),
    ];
    if !untrack(|| app.shell.full_access()) {
        return copies.to_vec();
    }
    let pin_item = if thread.pinned {
        on(
            t!("Unpin thread", "Désépingler le fil"),
            Icon::PinOff,
            unpin,
        )
    } else {
        on(
            t!("Pin thread", "Épingler le fil"),
            Icon::Pin,
            |app, ids| pin(app, &ids[0]),
        )
    };
    let settle_item = if thread.settled_at.is_some() {
        on(
            t!("Un-settle thread", "Rouvrir le fil"),
            Icon::Undo2,
            unsettle,
        )
    } else {
        on(
            t!("Settle thread", "Classer le fil"),
            Icon::CircleCheck,
            settle,
        )
    };
    let (id, auto) = (thread.id.clone(), thread.auto_settle);
    let auto_settle = MenuEntry::submenu(
        t!("Auto-settle behavior", "Classement automatique"),
        move || {
            [
                (t!("Follow settings", "Suivre les réglages"), true),
                (t!("Never", "Jamais"), false),
            ]
            .map(|(label, value)| {
                let id = id.clone();
                let set = move || {
                    let patch = ThreadPatch {
                        auto_settle: Some(value),
                        ..ThreadPatch::default()
                    };
                    let failed = t!(
                        "Failed to change auto-settle",
                        "Impossible de modifier le classement automatique"
                    );
                    change(
                        app,
                        threads(app, std::slice::from_ref(&id)),
                        patch,
                        failed,
                        |_| {},
                    );
                };
                MenuEntry::item(label, set).checked(auto == value).into()
            })
            .to_vec()
        },
    );
    let mut entries = vec![
        pin_item.shortcut(keys("thread.pin")).into(),
        settle_item.shortcut(keys("thread.settle")).into(),
        snooze_item(
            app,
            thread,
            t!("Snooze", "Mettre en pause"),
            t!("Wake thread", "Réveiller le fil"),
        )
        .icon(Icon::Clock)
        .into(),
        on(
            t!("Rename thread", "Renommer le fil"),
            Icon::Pencil,
            |app, ids| rename(app, &ids[0]),
        )
        .shortcut(keys("thread.rename"))
        .into(),
        retitle_item(app, thread).icon(Icon::RefreshCw).into(),
        on(
            t!("Mark unread", "Marquer comme non lu"),
            Icon::MailOpen,
            mark_unread,
        )
        .disabled(thread.last_turn_ended_at.is_none())
        .into(),
        auto_settle.icon(Icon::Timer).into(),
        MenuEntry::Separator,
    ];
    let icons = [Icon::Folder, Icon::FolderPlus];
    let moves = move_items(app, thread).zip(icons);
    entries.extend(moves.map(|(item, icon)| item.icon(icon).into()));
    entries.push(MenuEntry::Separator);
    entries.extend(copies);
    entries.extend([
        MenuEntry::item(t!("Project settings", "Réglages du projet"), move || {
            open_project_settings(app)
        })
        .icon(Icon::Folder)
        .into(),
        MenuEntry::Separator,
        on(
            t!("Archive thread", "Archiver le fil"),
            Icon::Archive,
            archive,
        )
        .disabled(thread.is_at_work())
        .into(),
        delete_item(app, ids).icon(Icon::Trash2).into(),
    ]);
    entries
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

// Commands

/// The threads a command is about: the selection, else the focused row of the sidebar, else
/// the open thread.
fn targets(app: App) -> Vec<ThreadId> {
    let selected = app.sidebar.selected.get_untracked();
    if !selected.is_empty() {
        return selected.into_iter().collect();
    }
    let focused = document()
        .active_element()
        .and_then(|element| element.get_attribute("data-thread"))
        .map(ThreadId::from);
    let id = focused.or_else(|| app.router.thread_untracked());
    id.into_iter()
        .filter(|id| app.shell.thread_untracked(id).is_some())
        .collect()
}

/// The thread that has waited longest for the user.
fn waiting(app: App) -> Option<ThreadId> {
    app.shell.threads.with_untracked(|threads| {
        threads
            .values()
            .map(|thread| thread.read_untracked())
            .filter(|t| t.archived_at.is_none() && t.status.needs_user())
            .min_by_key(|t| (t.last_activity_at, t.id.clone()))
            .map(|t| t.id.clone())
    })
}

/// The commands that open the rows of the list by number.
pub const JUMPS: [&str; 9] = [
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

/// Registers the commands of the catalog that concern threads.
pub fn commands(app: App) {
    let on_targets = |id: &'static str, run: Run| {
        app.commands.on(id, move || {
            let targets = targets(app);
            if targets.is_empty() {
                app.ui
                    .toasts
                    .info(t!("Open a thread first", "Ouvrez d’abord un fil"));
            } else if untrack(|| app.shell.full_access()) {
                run(app, &targets);
            } else {
                app.ui.toasts.error(t!(
                    "This device is read-only.",
                    "Cet appareil est en lecture seule."
                ));
            }
        });
    };
    on_targets("thread.rename", |app, ids| rename(app, &ids[0]));
    on_targets("thread.pin", |app, ids| {
        match threads(app, ids).as_slice() {
            [thread] => toggle_pinned(app, thread),
            _ => unpin(app, ids),
        }
    });
    on_targets("thread.settle", |app, ids| {
        match threads(app, ids).as_slice() {
            [thread] => toggle_settled(app, thread),
            _ => settle(app, ids),
        }
        app.sidebar.clear_selection();
    });
    on_targets("thread.archive", archive);
    on_targets("thread.delete", ask_delete);
    on_targets("thread.open_editor", |app, ids| {
        threads(app, ids)
            .iter()
            .take(1)
            .for_each(|thread| open_editor(app, thread));
    });
    let on_first = |id: &'static str, run: fn(App, Thread)| {
        app.commands.on(id, move || {
            match threads(app, &targets(app)).into_iter().next() {
                Some(thread) => run(app, thread),
                None => app
                    .ui
                    .toasts
                    .info(t!("Open a thread first", "Ouvrez d’abord un fil")),
            }
        });
    };
    on_first("thread.copy_link", |app, thread| copy_link(app, &thread.id));
    on_first("thread.copy_pr", |app, thread| match thread.pull_request {
        Some(pr) => copy(
            app,
            format!("#{}", pr.number),
            t!("Pull request number", "Numéro de pull request"),
        ),
        None => app.ui.toasts.info(t!(
            "This thread has no pull request",
            "Ce fil n’a pas de pull request"
        )),
    });

    app.commands.on("thread.undo", move || {
        app.sidebar.undo.run();
    });
    let go = move |id: Option<ThreadId>| {
        if let Some(id) = id {
            app.router.go(Route::Thread(id));
        }
    };
    let step = move |by| {
        let open = app.router.thread_untracked();
        go(neighbour(&visible(app), open.as_ref(), by));
    };
    app.commands.on("thread.next", move || step(1));
    app.commands.on("thread.previous", move || step(-1));
    app.commands.on("thread.waiting", move || {
        let next = waiting(app);
        if next.is_none() {
            app.ui.toasts.info(t!(
                "No thread is waiting for you",
                "Aucun fil n’attend votre action"
            ));
        }
        go(next);
    });
    for (at, id) in JUMPS.into_iter().enumerate() {
        app.commands.on(id, move || {
            // While the numbers show, they keep their meaning.
            let rows = app.sidebar.jumps.get_untracked();
            go(rows.unwrap_or_else(|| visible(app)).get(at).cloned());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sidebar::tests::thread;

    #[test]
    fn titles_are_cut_between_characters() {
        assert_eq!(shorten("abc", 3), "abc");
        assert_eq!(shorten("abcd", 3), "ab…");
        assert_eq!(shorten("é🦀éé", 3), "é🦀…");
        assert_eq!(shorten("", 0), "");
        assert_eq!(shorten("ab", 0), "…");
    }

    #[test]
    fn only_a_worktree_made_for_the_thread_can_go_with_it() {
        let mut own = thread("a", "p");
        assert!(!owns_worktree(&own));
        own.workspace.kind = WorkspaceKind::Worktree;
        assert!(owns_worktree(&own));
        own.workspace.borrowed = true;
        assert!(!owns_worktree(&own));
    }

    #[test]
    fn questions_name_one_thread_and_count_several() {
        let one = thread("a", "p");
        assert_eq!(
            question("Delete", std::slice::from_ref(&one)),
            "Delete thread “Thread a”?"
        );
        assert_eq!(
            question("Archive", &[one.clone(), one]),
            "Archive 2 threads?"
        );
    }

    #[test]
    fn a_refusal_is_known_before_the_server_is_asked() {
        let settle = ThreadPatch {
            settled: Some(true),
            ..ThreadPatch::default()
        };
        let mut idle = thread("a", "p");
        idle.pinned = true;
        let after = foresee(&idle, &settle, 5).unwrap();
        assert_eq!((after.settled_at, after.pinned), (Some(5), false));
        idle.reason = Some(StatusReason::Background {
            count: 1,
            quiet: false,
        });
        let refused = foresee(&idle, &settle, 5).unwrap_err();
        assert!(refused.message.contains("background agents"));
    }
}
