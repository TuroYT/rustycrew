//! The Diff tab. Styles: `styles/diff.css`.

pub mod align;
pub mod body;
mod file;
mod file_tree;
pub mod find;
pub mod model;
mod scope;
mod test_files;
mod toolbar;

use self::body::More;
use self::file::File;
use self::file_tree::FileTree;
use self::find::{Find, hits};
use self::model::{FileModel, Row};
use self::scope::{Choice, Wanted, loading, resolve, restored, stored};
use self::test_files::is_test;
use self::toolbar::Toolbar;
use super::find::{FindBar, step};
use super::lazy::Lazy;
use super::notes::Notes;
use super::{Latest, Load, count, once_there, workspace_changes};
use crate::app::{App, use_app};
use crate::composer::meter::compact;
use crate::prefs::storage;
use crate::ui::motion::Rolling;
use crate::ui::{Button, InlineButton, Size, Skeleton};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, one, t};
use rustycrew_proto::rpc::{GitDiffGet, GitFileLines};
use rustycrew_proto::{Diff, DiffScope, ThreadId};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use wasm_bindgen::JsCast;

const SCOPE_KEY: &str = "rustycrew:diff-scope";
const HIDE_TESTS_KEY: &str = "rustycrew:diff-hide-test-files";
/// Lines the server gives at once.
const MAX_LINES: u32 = 2_000;
/// Frames to wait for a file or a line to be on the page.
const PATIENCE: u32 = 30;

type Files = Vec<Arc<FileModel>>;

/// The diff on screen.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Shown {
    scope: DiffScope,
    spaces_hidden: bool,
    base: Option<String>,
}

/// What the user did to a diff, found again when they come back to it.
#[derive(Clone, Default)]
struct Left {
    folds: BTreeMap<String, bool>,
    scroll: i32,
}

thread_local! {
    static LEFT: RefCell<HashMap<(ThreadId, DiffScope), Left>> = RefCell::default();
}

/// State shared by the parts of the tab.
#[derive(Clone, Copy)]
pub struct Changes {
    app: App,
    thread_id: StoredValue<ThreadId>,
    choice: RwSignal<Choice>,
    /// Compares the branch with this one instead of where it began.
    base: RwSignal<Option<String>>,
    files: RwSignal<Load<Files>>,
    /// The files on the page.
    listed: Memo<Files>,
    /// How many files are tests.
    tests: Memo<usize>,
    hide_tests: RwSignal<bool>,
    shown: RwSignal<Option<Shown>>,
    /// Files with hidden lines shown since, by path.
    grown: RwSignal<BTreeMap<String, Arc<FileModel>>>,
    /// Files opened or closed by hand.
    folds: RwSignal<BTreeMap<String, bool>>,
    /// The file gone to last.
    selected: RwSignal<Option<String>>,
    /// Asks again.
    again: RwSignal<u32>,
    /// An answer is on its way.
    asking: RwSignal<bool>,
    lazy: Lazy,
    notes: Notes,
    find: Find,
}

fn same_files(old: Option<&Files>, new: Option<&Files>) -> bool {
    let keys = |files: Option<&Files>| -> Option<Vec<(String, u64)>> {
        files.map(|files| files.iter().map(|f| (f.path.clone(), f.print)).collect())
    };
    keys(old) == keys(new)
}

impl Changes {
    fn new(app: App, thread_id: &ThreadId) -> Self {
        let files = RwSignal::new(Load::<Files>::Waiting);
        let hide_tests = RwSignal::new(storage::get_json(HIDE_TESTS_KEY).unwrap_or(false));
        let ready = move || {
            files.with(|files| match files {
                Load::Ready(files) => files.clone(),
                _ => Files::new(),
            })
        };
        let listed = move |_: Option<&Files>| {
            let hide = hide_tests.get();
            let mut files = ready();
            files.retain(|file| !(hide && is_test(&file.path)));
            files
        };
        Self {
            app,
            thread_id: StoredValue::new(thread_id.clone()),
            choice: RwSignal::new(restored(storage::get_json::<String>(SCOPE_KEY).as_deref())),
            base: RwSignal::new(None),
            files,
            listed: Memo::new_with_compare(listed, |old, new| !same_files(old, new)),
            tests: Memo::new(move |_| ready().iter().filter(|file| is_test(&file.path)).count()),
            hide_tests,
            shown: RwSignal::new(None),
            grown: RwSignal::new(BTreeMap::new()),
            folds: RwSignal::new(BTreeMap::new()),
            selected: RwSignal::new(None),
            again: RwSignal::new(0),
            asking: RwSignal::new(false),
            lazy: Lazy::default(),
            notes: Notes::new(app, thread_id),
            find: Find::default(),
        }
    }

    fn uncommitted(&self) -> bool {
        self.shown.with(|shown| {
            shown
                .as_ref()
                .is_some_and(|shown| shown.scope == DiffScope::Uncommitted)
        })
    }

    /// Shows other changes, and starts with them next time when they fit any thread.
    fn choose(&self, choice: Choice) {
        if let Some(value) = stored(&choice) {
            storage::set(SCOPE_KEY, &value);
        }
        self.choice.set(choice);
    }

    fn refresh(&self) {
        let _ = self.again.try_update(|times| *times += 1);
    }

    fn toggle_tests(&self) {
        self.hide_tests.update(|hide| *hide = !*hide);
        storage::set(HIDE_TESTS_KEY, &self.hide_tests.get_untracked());
    }

    /// Changes what is remembered of the diff on screen.
    fn remember(&self, change: impl FnOnce(&mut Left)) {
        let scope = self
            .shown
            .with_untracked(|shown| shown.as_ref().map(|s| s.scope.clone()));
        if let Some(scope) = scope {
            let key = (self.thread_id.get_value(), scope);
            LEFT.with_borrow_mut(|left| change(left.entry(key).or_default()));
        }
    }

    /// Tracked.
    fn is_open(&self, path: &str) -> bool {
        let by_hand = self.folds.with(|folds| folds.get(path).copied());
        by_hand.unwrap_or_else(|| !self.app.prefs.with(|p| p.diff_files_collapsed))
    }

    fn set_folds(&self, change: impl FnOnce(&mut BTreeMap<String, bool>)) {
        self.folds.update(change);
        self.folds
            .with_untracked(|folds| self.remember(|left| left.folds.clone_from(folds)));
    }

    fn fold(&self, path: &str, open: bool) {
        if untrack(|| self.is_open(path)) != open {
            self.set_folds(|folds| {
                folds.insert(path.to_owned(), open);
            });
        }
    }

    fn fold_all(&self, open: bool) {
        let paths = self.listed.with_untracked(|files| {
            let path = |file: &Arc<FileModel>| (file.path.clone(), open);
            files.iter().map(path).collect::<Vec<_>>()
        });
        self.set_folds(|folds| folds.extend(paths));
    }

    /// The file with the hidden lines shown so far.
    fn model(&self, file: Arc<FileModel>) -> Signal<Arc<FileModel>> {
        let grown = self.grown;
        let current = move |_: Option<&Arc<FileModel>>| {
            let known = grown.with(|grown| grown.get(&file.path).cloned());
            known
                .filter(|known| known.print == file.print)
                .unwrap_or_else(|| file.clone())
        };
        Memo::new_with_compare(current, |old, new| match (old, new) {
            (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
            _ => true,
        })
        .into()
    }

    /// Asks for hidden lines, and puts them in.
    fn show_more(self, file: &Arc<FileModel>, gap: usize, more: More) {
        let scope = self
            .shown
            .with_untracked(|shown| shown.as_ref().map(|s| s.scope.clone()));
        let (Some(scope), Some(hidden)) = (scope, file.gaps.get(gap).cloned().flatten()) else {
            return;
        };
        let (from, to) = range(&hidden, more);
        let call = GitFileLines {
            thread_id: self.thread_id.get_value(),
            scope,
            path: file.path.clone(),
            from,
            to,
        };
        let file = file.clone();
        let reply = self.app.net.call(call);
        spawn_local(async move {
            match reply.await {
                Ok(lines) => {
                    let Some((model, place)) = file.reveal(gap, &lines) else {
                        return;
                    };
                    self.notes.shift(&file.path, place.start, place.len());
                    let _ = self.grown.try_update(|grown| {
                        grown.insert(file.path.clone(), Arc::new(model));
                    });
                }
                Err(error) => self.app.ui.toasts.error(error.message),
            }
        });
    }

    fn section(&self, path: &str) -> Option<web_sys::Element> {
        let sections = self
            .lazy
            .root
            .try_get_untracked()??
            .query_selector_all("[data-path]")
            .ok()?;
        (0..sections.length())
            .filter_map(|at| sections.item(at)?.dyn_into::<web_sys::Element>().ok())
            .find(|section| section.get_attribute("data-path").as_deref() == Some(path))
    }

    /// Opens a file, goes to it and marks it.
    fn reveal(self, path: &str) {
        self.fold(path, true);
        self.selected.set(Some(path.to_owned()));
        let path = path.to_owned();
        once_there(PATIENCE, move || {
            let section = self.section(&path);
            if let Some(section) = &section {
                section.scroll_into_view();
            }
            section.is_some()
        });
    }

    /// Goes to a line, which may not be on the page yet.
    fn reveal_line(self, path: String, line: usize) {
        self.fold(&path, true);
        let layout = self.app.prefs.with_untracked(|p| p.diff_layout);
        let file = self
            .listed
            .with_untracked(|files| files.iter().find(|file| file.path == path).cloned());
        let Some(file) = file.map(|file| untrack(|| self.model(file).get())) else {
            return;
        };
        let holds = |row: &Row| match row {
            Row::Gap(_) => false,
            Row::Line(at) => *at == line,
            Row::Pair(old, new) => *old == Some(line) || *new == Some(line),
        };
        let row = file.rows(layout).iter().position(holds).unwrap_or(0);
        once_there(PATIENCE, move || {
            let Some(section) = self.section(&path) else {
                return false;
            };
            if let Some(found) = body::line_element(&section, line) {
                super::to_center(&found);
                return true;
            }
            if let Some(block) = body::block_element(&section, row) {
                block.scroll_into_view();
            }
            false
        });
    }

    /// Goes to the next match of the search, or to the previous one.
    fn step(self, hits: &[find::Hit], forward: bool) {
        let at = step(self.find.at.get_untracked(), hits.len(), forward);
        self.find.at.set(at);
        let hit = at.and_then(|at| hits.get(at)).cloned();
        self.find.now.set(hit.clone());
        if let Some(hit) = hit {
            self.reveal_line(hit.path, hit.line);
        }
    }
}

/// Numbers of the first and of the last line to ask for.
fn range(gap: &model::Gap, more: More) -> (u32, u32) {
    let last = gap.end.map_or(u32::MAX, |end| end.saturating_sub(1));
    match more {
        More::Down(count) => (gap.from, last.min(gap.from.saturating_add(count - 1))),
        More::Up(count) => (gap.from.max(last.saturating_sub(count - 1)), last),
        // Before the first hunk, only the lines next to it can be shown.
        More::All if gap.from == 1 => (gap.from.max(last.saturating_sub(MAX_LINES - 1)), last),
        More::All => (gap.from, last.min(gap.from.saturating_add(MAX_LINES - 1))),
    }
}

/// What a turn, the working tree or the branch changed, with review comments. Data:
/// `GitDiffGet`, `GitFileLines`.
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
                <p class="panel-note">
                    {t!("Turn diffs are unavailable because this project is not a git repository.", "Les diffs par tour sont indisponibles, car ce projet n’est pas un dépôt Git.")}
                </p>
            }
            .into_any()
        }
    }
}

#[component]
fn GitChanges(thread_id: ThreadId) -> impl IntoView {
    let app = use_app();
    let changes = Changes::new(app, &thread_id);
    let turns = RwSignal::from(app.open.open(&thread_id).turns);
    let wanted = Memo::new(move |_| turns.with(|turns| changes.choice.with(|c| resolve(c, turns))));
    let goal = RwSignal::new(None::<String>);
    follow_target(changes, goal);
    fetch(changes, wanted, goal);
    let on_key = move |event: web_sys::KeyboardEvent| {
        let plain = !event.shift_key() && !event.alt_key();
        if plain && (event.ctrl_key() || event.meta_key()) && event.key().eq_ignore_ascii_case("f")
        {
            event.prevent_default();
            event.stop_propagation();
            changes.find.ask();
        }
    };
    let other = move |choice: Choice, text: &'static str| {
        view! {
            <Button size=Size::Xs on:click=move |_| changes.choice.set(choice.clone())>{text}</Button>
        }
    };
    let uncommitted = move || {
        other(
            Choice::Fixed(DiffScope::Uncommitted),
            t!("Show uncommitted changes", "Voir le non commité"),
        )
    };
    view! {
        <div class="diff" tabindex="-1" data-keys="find" on:keydown=on_key>
            <Toolbar changes/>
            {move || match wanted.get() {
                Wanted::Diff(_) => view! { <Loaded changes/> }.into_any(),
                Wanted::Measuring => view! { <Waiting changes/> }.into_any(),
                Wanted::NoTurn => view! {
                    <div class="panel-note"><p>{t!("No completed turns yet.", "Aucun tour terminé pour le moment.")}</p></div>
                }.into_any(),
                Wanted::Running => view! {
                    <div class="panel-note">
                        <p>{t!("This turn is still running. Its changes show here when it ends.", "Ce tour est encore en cours. Ses changements apparaîtront ici à la fin.")}</p>
                        {uncommitted()}
                    </div>
                }.into_any(),
                Wanted::Unmeasured => view! {
                    <div class="panel-note">
                        <p>{t!("The files were not recorded around this turn, so its own changes are unknown.", "Les fichiers n’ont pas été enregistrés autour de ce tour, ses changements sont donc inconnus.")}</p>
                        {uncommitted()}
                    </div>
                }.into_any(),
                Wanted::Gone => view! {
                    <div class="panel-note">
                        <p>{t!("This turn is no longer part of the conversation.", "Ce tour ne fait plus partie de la conversation.")}</p>
                        {other(Choice::LastTurn, t!("Show the latest turn", "Voir le dernier tour"))}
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
fn fetch(changes: Changes, wanted: Memo<Wanted>, goal: RwSignal<Option<String>>) {
    let app = changes.app;
    let latest = Latest::new();
    let ignore_whitespace = app.prefs.memo(|p| p.diff_ignore_whitespace);
    let revision = changes
        .thread_id
        .with_value(|id| workspace_changes(app, id));
    Effect::new(move || {
        let spaces_hidden = ignore_whitespace.get();
        let offline = revision.get() == 0;
        let base = changes.base.get();
        changes.again.track();
        let ticket = latest.next();
        let Wanted::Diff(scope) = wanted.get() else {
            changes.asking.set(false);
            changes.shown.set(None);
            changes.files.set(Load::Waiting);
            return;
        };
        if offline {
            return;
        }
        let base = base.filter(|_| scope == DiffScope::Branch);
        let asked = Shown {
            scope: scope.clone(),
            spaces_hidden,
            base: base.clone(),
        };
        let same = changes
            .shown
            .with_untracked(|shown| shown.as_ref() == Some(&asked));
        if !same || matches!(untrack(|| changes.files.get()), Load::Failed(_)) {
            changes.files.set(Load::Waiting);
        }
        changes.asking.set(true);
        let reply = app.net.call(GitDiffGet {
            thread_id: changes.thread_id.get_value(),
            scope,
            ignore_whitespace: spaces_hidden,
            base,
        });
        spawn_local(async move {
            let reply = reply.await;
            if latest.is(ticket) {
                show(changes, asked, Load::from(reply.map(models)), same);
            }
        });
    });
    Effect::new(move || {
        let ready = changes.files.with(|files| matches!(files, Load::Ready(_)));
        if let Some(path) = goal.get().filter(|_| ready) {
            goal.set(None);
            changes.reveal(&path);
        }
    });
}

fn models(diff: Diff) -> Files {
    let models = diff.files.into_iter().map(FileModel::new);
    models.map(Arc::new).collect()
}

/// Puts an answer on the page, as the user left it.
fn show(changes: Changes, shown: Shown, files: Load<Files>, same: bool) {
    let left = LEFT.with_borrow(|left| {
        let key = (changes.thread_id.get_value(), shown.scope.clone());
        left.get(&key).cloned().unwrap_or_default()
    });
    changes.asking.set(false);
    changes.shown.set(Some(shown));
    if !same {
        changes.folds.set(left.folds);
        changes.grown.set(BTreeMap::new());
        changes.selected.set(None);
        changes.notes.cancel();
    }
    changes.files.set(files);
    if !same && left.scroll > 0 {
        once_there(1, move || {
            if let Some(Some(root)) = changes.lazy.root.try_get_untracked() {
                root.set_scroll_top(left.scroll);
            }
            true
        });
    }
}

/// The place of the changes while they load.
#[component]
fn Waiting(changes: Changes) -> impl IntoView {
    let widths = ["72%", "54%", "88%", "63%", "40%"];
    let file = move || {
        let lines = widths.map(|width| view! { <Skeleton width height="0.625rem"/> });
        view! { <div class="diff-skeleton"><Skeleton height="2rem"/>{lines.collect_view()}</div> }
    };
    view! {
        <div class="diff-waiting" role="status">
            <span class="unseen">{move || changes.choice.with(loading)}</span>
            {(0..3).map(|_| file()).collect_view()}
        </div>
    }
}

#[component]
fn Loaded(changes: Changes) -> impl IntoView {
    // A new answer to the same question must update the files, not mount them all again.
    let ready = Memo::new(move |_| changes.files.with(|files| matches!(files, Load::Ready(_))));
    let problem = Memo::new(move |_| {
        changes.files.with(|files| match files {
            Load::Failed(error) => Some(error.message.clone()),
            _ => None,
        })
    });
    move || {
        match (ready.get(), problem.get()) {
        (true, _) => view! { <Ready changes/> }.into_any(),
        (false, Some(message)) => view! {
            <div class="panel-note" role="alert">
                <p class="panel-failure">{message}</p>
                <Button size=Size::Xs on:click=move |_| changes.refresh()>{common::TRY_AGAIN.get()}</Button>
            </div>
        }
        .into_any(),
        (false, None) => view! { <Waiting changes/> }.into_any(),
    }
    }
}

/// Every file, and their tree on the right.
#[component]
fn Ready(changes: Changes) -> impl IntoView {
    let row = NodeRef::<html::Div>::new();
    let listed = changes.listed;
    let none = Memo::new(move |_| listed.with(Vec::is_empty));
    let tree = changes.app.prefs.memo(|p| p.diff_tree_open);
    let truncated = Memo::new(move |_| listed.with(|files| files.iter().any(|f| f.truncated)));
    let nothing = move || {
        match changes.tests.get() {
        0 => view! { <p class="panel-note">{t!("No net changes in this selection.", "Aucun changement net dans cette sélection.")}</p> }.into_any(),
        hidden => view! {
            <p class="panel-note">
                {
                    let files = count(hidden, t!("test file", "fichier de test"), t!("test files", "fichiers de test"));
                    t!(
                        format!("{files} hidden"),
                        if one(hidden) {
                            format!("{files} masqué")
                        } else {
                            format!("{files} masqués")
                        }
                    )
                }
                <InlineButton on:click=move |_| changes.toggle_tests()>{t!("Show test files", "Voir les tests")}</InlineButton>
            </p>
        }
        .into_any(),
    }
    };
    view! {
        <Show when=move || truncated.get()>
            <p class="panel-strip-note">
                {t!("This preview exceeds the size limit. Changes shown are incomplete. Totals include all changes.", "Cet aperçu dépasse la taille limite. Les changements affichés sont incomplets. Les totaux les comptent tous.")}
            </p>
        </Show>
        <Show when=move || !none.get() fallback=nothing>
            <div class="diff-row" node_ref=row>
                <div class="diff-main">
                    <Show when=move || changes.find.open.get()><FindInFiles changes/></Show>
                    <div
                        class="diff-files" node_ref=changes.lazy.root tabindex="-1"
                        on:scroll=move |_| {
                            if let Some(root) = changes.lazy.root.get_untracked() {
                                changes.remember(|left| left.scroll = root.scroll_top());
                            }
                        }
                    >
                        <For each=move || listed.get() key=|file| (file.path.clone(), file.print) let:file>
                            <File changes file/>
                        </For>
                    </div>
                </div>
                <Show when=move || tree.get()><FileTree changes row/></Show>
            </div>
        </Show>
    }
}

/// Finds text in all files. Those with the match gone to open by themselves.
#[component]
fn FindInFiles(changes: Changes) -> impl IntoView {
    let find = changes.find;
    let found = Memo::new(move |_| {
        let files: Files = changes.listed.with(|files| {
            changes.grown.with(|grown| {
                let current = |file: &Arc<FileModel>| {
                    let known = grown
                        .get(&file.path)
                        .filter(|known| known.print == file.print);
                    known.unwrap_or(file).clone()
                };
                files.iter().map(current).collect()
            })
        });
        find.needle.with(|needle| hits(&files, needle))
    });
    // Typing goes to the first match.
    Effect::new(move |before: Option<()>| {
        find.needle.track();
        find.at.set(None);
        find.now.set(None);
        if before.is_some() {
            found.with_untracked(|found| changes.step(found, true));
        }
    });
    view! {
        <FindBar
            label={t!("Find in changes", "Rechercher dans les changements")} query=find.query asked=find.asked at=find.at
            count=Signal::derive(move || found.with(Vec::len))
            on_step=move |forward| found.with_untracked(|found| changes.step(found, forward))
            on_close=move |()| find.close()
        />
    }
}

/// `+12 -3`, each short once it is large.
#[component]
pub fn Counts(
    #[prop(into)] additions: Signal<u32>,
    #[prop(into)] deletions: Signal<u32>,
) -> impl IntoView {
    let label = move || {
        let (additions, deletions) = (additions.get(), deletions.get());
        t!(format!("{additions} additions, {deletions} deletions"), {
            let added = if one(additions) { "ajout" } else { "ajouts" };
            let removed = if one(deletions) {
                "suppression"
            } else {
                "suppressions"
            };
            format!("{additions} {added}, {deletions} {removed}")
        })
    };
    let short = |count: u32| compact(count.into());
    view! {
        <span class="diff-counts" role="img" aria-label=label>
            <span class="diff-counts-added">"+"<Rolling value=additions text=short/></span>
            <span class="diff-counts-removed">"-"<Rolling value=deletions text=short/></span>
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Gap;

    #[test]
    fn hidden_lines_are_asked_by_their_numbers() {
        let gap = |from, end| Gap { from, end };
        let middle = gap(10, Some(400));
        assert_eq!(range(&middle, More::Down(100)), (10, 109));
        assert_eq!(range(&middle, More::Up(100)), (300, 399));
        assert_eq!(range(&middle, More::All), (10, 399));
        // Less than a step is left.
        let small = gap(10, Some(12));
        assert_eq!(range(&small, More::Down(100)), (10, 11));
        assert_eq!(range(&small, More::Up(100)), (10, 11));
        // More than the server gives at once.
        assert_eq!(range(&gap(5, Some(9_000)), More::All), (5, 2_004));
        assert_eq!(range(&gap(1, Some(9_000)), More::All), (7_000, 8_999));
        assert_eq!(range(&gap(7, None), More::Down(100)), (7, 106));
    }
}
