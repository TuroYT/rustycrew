//! The Changes tab. Styles: `styles/diff.css`.

pub mod align;
pub mod body;
pub mod file;
pub mod model;
mod scope;
mod viewed;

use self::file::File;
use self::model::FileModel;
use self::scope::{Choice, Wanted, options, parse, resolve, value};
use self::viewed::Marks;
use super::lazy::Lazy;
use super::notes::Notes;
use super::{Latest, Load, count, workspace_changes};
use crate::app::{App, use_app};
use crate::clock::ago;
use crate::prefs::DiffLayout;
use crate::ui::{Button, Glyph, Icon, MenuButton, MenuEntry, Select};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{GitCommits, GitDiffGet};
use rustycrew_proto::{Diff, DiffScope, ThreadId};
use std::collections::BTreeMap;
use std::sync::Arc;
use wasm_bindgen::JsCast;

/// Commits offered in the picker.
const COMMITS: u32 = 100;

type Files = Vec<Arc<FileModel>>;

/// State shared by the parts of the tab.
#[derive(Clone, Copy)]
pub struct Changes {
    app: App,
    thread_id: StoredValue<ThreadId>,
    choice: RwSignal<Choice>,
    files: RwSignal<Load<Files>>,
    /// The diff on screen: its scope, and whether spaces were ignored.
    shown: RwSignal<Option<(DiffScope, bool)>>,
    viewed: RwSignal<Marks>,
    /// Files opened or closed by hand, whatever their mark.
    folds: RwSignal<BTreeMap<String, bool>>,
    /// Asks again.
    again: RwSignal<u32>,
    lazy: Lazy,
    notes: Notes,
}

impl Changes {
    fn uncommitted(&self) -> bool {
        self.shown
            .with(|shown| matches!(shown, Some((DiffScope::Uncommitted, _))))
    }

    /// Tracked.
    fn is_viewed(&self, file: &FileModel) -> bool {
        self.viewed
            .with(|viewed| viewed.get(&file.path) == Some(&file.print))
    }

    /// Tracked.
    fn is_open(&self, file: &FileModel) -> bool {
        let by_hand = self.folds.with(|folds| folds.get(&file.path).copied());
        by_hand.unwrap_or_else(|| !self.is_viewed(file))
    }

    fn fold(&self, path: &str, open: bool) {
        self.folds.update(|folds| {
            folds.insert(path.to_owned(), open);
        });
    }

    fn mark(&self, file: &FileModel, viewed: bool) {
        self.viewed.update(|marks| {
            if viewed {
                marks.insert(file.path.clone(), file.print);
            } else {
                marks.remove(&file.path);
            }
        });
        self.folds.update(|folds| {
            folds.remove(&file.path);
        });
        self.thread_id
            .with_value(|id| self.viewed.with_untracked(|marks| viewed::save(id, marks)));
    }

    fn fold_all(&self, open: bool) {
        let paths = self.files.with_untracked(|files| match files {
            Load::Ready(files) => files.iter().map(|file| (file.path.clone(), open)).collect(),
            _ => BTreeMap::new(),
        });
        self.folds.set(paths);
    }

    fn reveal(&self, path: &str) {
        self.fold(path, true);
        let path = path.to_owned();
        let root = self.lazy.root;
        request_animation_frame(move || {
            let Some(root) = root.try_get_untracked().flatten() else {
                return;
            };
            let Ok(sections) = root.query_selector_all("[data-path]") else {
                return;
            };
            let section = (0..sections.length())
                .filter_map(|at| sections.item(at)?.dyn_into::<web_sys::Element>().ok())
                .find(|section| section.get_attribute("data-path").as_deref() == Some(&path));
            if let Some(section) = section {
                section.scroll_into_view();
            }
        });
    }
}

fn models(diff: Diff) -> Files {
    let models = diff.files.into_iter().map(FileModel::new);
    models.map(Arc::new).collect()
}

/// What a turn, the working tree or the branch changed, with review comments. Data: `GitDiffGet`.
#[component]
pub fn DiffPanel(
    /// The open thread. A new instance is mounted when it changes.
    thread_id: ThreadId,
) -> impl IntoView {
    let app = use_app();
    let is_git = {
        let id = thread_id.clone();
        Memo::new(move |_| {
            let thread = app.shell.thread(&id);
            let project = thread.and_then(|thread| app.shell.project(&thread.project_id));
            project.is_none_or(|project| project.is_git)
        })
    };
    move || {
        let thread_id = thread_id.clone();
        if is_git.get() {
            view! { <GitChanges thread_id/> }.into_any()
        } else {
            view! {
                <div class="empty">
                    <p>"This project is not a git repository, so its changes are not recorded."</p>
                    <p>"Run "<code>"git init"</code>" in its folder to follow them here."</p>
                </div>
            }
            .into_any()
        }
    }
}

#[component]
fn GitChanges(thread_id: ThreadId) -> impl IntoView {
    let app = use_app();
    let changes = Changes {
        app,
        thread_id: StoredValue::new(thread_id.clone()),
        choice: RwSignal::new(Choice::LastTurn),
        files: RwSignal::new(Load::Waiting),
        shown: RwSignal::new(None),
        viewed: RwSignal::new(viewed::load(&thread_id)),
        folds: RwSignal::new(BTreeMap::new()),
        again: RwSignal::new(0),
        lazy: Lazy::new(),
        notes: Notes::new(app, &thread_id),
    };
    let turns = RwSignal::from(app.open.open(&thread_id).turns);
    let wanted = Memo::new(move |_| turns.with(|turns| changes.choice.with(|c| resolve(c, turns))));
    let goal = RwSignal::new(None::<String>);
    follow_target(changes, goal);
    fetch(changes, wanted);
    Effect::new(move || {
        let ready = changes.files.with(|files| matches!(files, Load::Ready(_)));
        if let Some(path) = goal.get().filter(|_| ready) {
            goal.set(None);
            changes.reveal(&path);
        }
    });
    let look_at_uncommitted = move || {
        changes.choice.set(Choice::Fixed(DiffScope::Uncommitted));
    };
    view! {
        <Toolbar changes/>
        <div class="changes" node_ref=changes.lazy.root>
            {move || match wanted.get() {
                Wanted::Diff(_) => view! { <FileList changes/> }.into_any(),
                Wanted::Running => view! {
                    <div class="empty">
                        <p>"The turn is still running. What it changed shows here when it ends."</p>
                        <Button on:click=move |_| look_at_uncommitted()>"Show uncommitted changes"</Button>
                    </div>
                }.into_any(),
                Wanted::Measuring => view! {
                    <div class="empty" aria-busy="true"><p>"Comparing the files before and after this turn…"</p></div>
                }.into_any(),
                Wanted::Unmeasured => view! {
                    <div class="empty">
                        <p>"The files were not recorded around this turn, so its own changes are unknown."</p>
                        <Button on:click=move |_| look_at_uncommitted()>"Show uncommitted changes"</Button>
                    </div>
                }.into_any(),
                Wanted::Gone => view! {
                    <div class="empty">
                        <p>"This turn is no longer part of the conversation."</p>
                        <Button on:click=move |_| changes.choice.set(Choice::LastTurn)>"Show the last turn"</Button>
                    </div>
                }.into_any(),
            }}
        </div>
    }
}

/// Goes where [`crate::panel::open`] asked.
fn follow_target(changes: Changes, goal: RwSignal<Option<String>>) {
    let review = changes.app.review;
    Effect::new(move || {
        let Some(target) = review.diff.get() else {
            return;
        };
        if changes.thread_id.with_value(|id| *id != target.thread_id) {
            return;
        }
        review.diff.set(None);
        changes.choice.set(Choice::Fixed(target.scope));
        goal.set(target.path);
    });
}

/// Keeps `files` up to date. The old diff stays on screen while the same one is fetched
/// again.
fn fetch(changes: Changes, wanted: Memo<Wanted>) {
    let app = changes.app;
    let latest = Latest::new();
    let ignore_whitespace = app.prefs.memo(|p| p.diff_ignore_whitespace);
    let revision = changes
        .thread_id
        .with_value(|id| workspace_changes(app, id));
    Effect::new(move || {
        let ignore_whitespace = ignore_whitespace.get();
        let offline = revision.get() == 0;
        changes.again.track();
        let ticket = latest.next();
        let Wanted::Diff(scope) = wanted.get() else {
            changes.shown.set(None);
            changes.files.set(Load::Waiting);
            return;
        };
        if offline {
            return;
        }
        let asked = Some((scope.clone(), ignore_whitespace));
        let same = changes.shown.with_untracked(|shown| *shown == asked);
        if !same || matches!(untrack(|| changes.files.get()), Load::Failed(_)) {
            changes.files.set(Load::Waiting);
        }
        let reply = app.net.call(GitDiffGet {
            thread_id: changes.thread_id.get_value(),
            scope,
            ignore_whitespace,
            base: None,
        });
        spawn_local(async move {
            let reply = reply.await;
            if !latest.is(ticket) {
                return;
            }
            changes.files.set(Load::from(reply.map(models)));
            changes.shown.set(asked);
        });
    });
}

#[component]
fn Toolbar(changes: Changes) -> impl IntoView {
    let app = changes.app;
    let turns = changes
        .thread_id
        .with_value(|id| RwSignal::from(app.open.open(id).turns));
    let commits = RwSignal::new(Vec::new());
    let revision = changes
        .thread_id
        .with_value(|id| workspace_changes(app, id));
    let latest = Latest::new();
    Effect::new(move || {
        if revision.get() == 0 {
            return;
        }
        let ticket = latest.next();
        let reply = app.net.call(GitCommits {
            thread_id: changes.thread_id.get_value(),
            limit: COMMITS,
        });
        spawn_local(async move {
            // Without a list the picker just offers no commits.
            if let Ok(found) = reply.await
                && latest.is(ticket)
            {
                commits.set(found);
            }
        });
    });
    let base = Memo::new(move |_| {
        let thread = changes.thread_id.with_value(|id| app.shell.thread(id))?;
        let project = app.shell.project(&thread.project_id);
        let default = project.and_then(|project| project.default_branch);
        thread.workspace.base_branch.or(default)
    });
    let options = Signal::derive(move || {
        let now = app.clock.now.get();
        let base = base.get();
        turns.with(|turns| {
            commits.with(|commits| options(base.as_deref(), turns, commits, |at| ago(now, at)))
        })
    });
    let split = app.prefs.memo(|p| p.diff_layout == DiffLayout::Split);
    let entries = move || {
        let (split, spaces, wrap) = app.prefs.with_untracked(|p| {
            let split = p.diff_layout == DiffLayout::Split;
            (split, p.diff_ignore_whitespace, p.wrap_code)
        });
        vec![
            MenuEntry::item("Hide changes in spaces", move || {
                app.prefs
                    .update(|p| p.diff_ignore_whitespace = !p.diff_ignore_whitespace);
            })
            .checked(spaces)
            .into(),
            MenuEntry::item("Wrap long lines", move || {
                app.prefs.update(|p| p.wrap_code = !p.wrap_code);
            })
            .checked(wrap || split)
            // Two columns have no room to scroll sideways.
            .disabled(split)
            .into(),
            MenuEntry::Separator,
            MenuEntry::item("Close all files", move || changes.fold_all(false)).into(),
            MenuEntry::item("Open all files", move || changes.fold_all(true)).into(),
            MenuEntry::Separator,
            MenuEntry::item("Refresh", move || {
                changes.again.update(|times| *times += 1);
            })
            .icon(Icon::RefreshCw)
            .into(),
        ]
    };
    view! {
        <div class="panel-bar">
            <Select
                label="Which changes" options quiet=true
                value=Signal::derive(move || changes.choice.with(value))
                on_change=move |picked: String| {
                    if let Some(choice) = parse(&picked) {
                        changes.choice.set(choice);
                    }
                }
            />
            <span class="panel-bar-end">
                <button
                    type="button" class="button button-quiet" aria-pressed=move || split.get().to_string()
                    on:click=move |_| app.prefs.update(|p| {
                        p.diff_layout = match p.diff_layout {
                            DiffLayout::Unified => DiffLayout::Split,
                            DiffLayout::Split => DiffLayout::Unified,
                        };
                    })
                >"Side by side"</button>
                <MenuButton label="View options" entries><Glyph icon=Icon::Ellipsis/></MenuButton>
            </span>
        </div>
    }
}

#[component]
fn FileList(changes: Changes) -> impl IntoView {
    // A new diff of the same scope must update the files, not mount them all again.
    let ready = Memo::new(move |_| changes.files.with(|files| matches!(files, Load::Ready(_))));
    move || {
        if ready.get() {
            view! { <Ready changes/> }.into_any()
        } else {
            view! { <NotReady changes/> }.into_any()
        }
    }
}

#[component]
fn NotReady(changes: Changes) -> impl IntoView {
    let problem = Memo::new(move |_| {
        changes.files.with(|files| match files {
            Load::Failed(error) => Some(error.message.clone()),
            _ => None,
        })
    });
    move || match problem.get() {
        Some(message) => view! {
            <div class="empty">
                <p class="panel-failure">{message}</p>
                <Button on:click=move |_| changes.again.update(|n| *n += 1)>"Try again"</Button>
            </div>
        }
        .into_any(),
        None => view! {
            <div class="empty" aria-busy="true"><p>"Loading changes…"</p></div>
        }
        .into_any(),
    }
}

/// The summary, the list of files, and every file.
#[component]
fn Ready(changes: Changes) -> impl IntoView {
    let files = move || {
        changes.files.with(|files| match files {
            Load::Ready(files) => files.clone(),
            _ => Files::new(),
        })
    };
    let files = Memo::new_with_compare(
        move |_| files(),
        |old, new| {
            let prints = |files: Option<&Files>| -> Option<Vec<u64>> {
                files.map(|files| files.iter().map(|file| file.print).collect())
            };
            prints(old) != prints(new)
        },
    );
    let total = Memo::new(move |_| {
        files.with(|files| {
            let add = |sum: (u32, u32), file: &Arc<FileModel>| {
                (sum.0 + file.additions, sum.1 + file.deletions)
            };
            let (additions, deletions) = files.iter().fold((0, 0), add);
            (files.len(), additions, deletions)
        })
    });
    let seen =
        move || files.with(|files| files.iter().filter(|file| changes.is_viewed(file)).count());
    let listed = RwSignal::new(total.get_untracked().0 > 1);
    let nothing = move || {
        let spaces = changes
            .shown
            .with(|shown| shown.as_ref().is_some_and(|(_, spaces)| *spaces));
        if spaces {
            "No changes, or only changes in spaces."
        } else {
            "No changes here."
        }
    };
    view! {
        <Show
            when=move || { total.get().0 > 0 }
            fallback=move || view! { <div class="empty"><p>{nothing}</p></div> }
        >
            <div class="changes-summary">
                <button
                    type="button" class="changes-summary-toggle"
                    aria-expanded=move || listed.get().to_string()
                    on:click=move |_| listed.update(|listed| *listed = !*listed)
                >
                    <Glyph icon=Signal::derive(move || {
                        if listed.get() { Icon::ChevronDown } else { Icon::ChevronRight }
                    })/>
                    {move || count(total.get().0, "file")}
                    {move || {
                        let (_, additions, deletions) = total.get();
                        view! { <Counts additions deletions/> }
                    }}
                </button>
                <span class="changes-seen">
                    {move || (seen() > 0).then(|| format!("{} of {} viewed", seen(), total.get().0))}
                </span>
            </div>
            <Show when=move || listed.get()>
                <ul class="file-list">
                    <For each=move || files.get() key=|file| (file.path.clone(), file.print) let:file>
                        <file::ListRow changes file/>
                    </For>
                </ul>
            </Show>
            <For each=move || files.get() key=|file| (file.path.clone(), file.print) let:file>
                <File changes file/>
            </For>
        </Show>
    }
}

/// `+12 -3`, without the side that is zero.
#[component]
pub fn Counts(additions: u32, deletions: u32) -> impl IntoView {
    view! {
        <span class="diff-counts">
            {(additions > 0).then(|| view! { <span class="diff-counts-added">{format!("+{additions}")}</span> })}
            {(deletions > 0).then(|| view! { <span class="diff-counts-removed">{format!("-{deletions}")}</span> })}
        </span>
    }
}
