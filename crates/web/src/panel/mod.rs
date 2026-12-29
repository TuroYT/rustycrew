//! The right panel: its tabs and what they show. Open something in it with [`open`].

pub mod browser;
mod code;
pub mod diff;
mod drafts;
mod drag;
mod explorer;
mod file_icon;
pub mod files;
pub mod find;
pub mod git;
pub mod lazy;
mod nested;
mod notes;
mod state;
pub mod tabs;
pub mod terminal;
mod tree;

pub use file_icon::FileIcon;
use rustycrew_i18n::{one, t};
pub use state::{Panels, Surface, Tab, ThreadPanel};

use crate::app::App;
use crate::net::Connection;
use crate::state::review::{DiffTarget, FileTarget};
use crate::ui::{Icon, MenuEntry, copy};
use leptos::prelude::*;
use rustycrew_proto::{Checkpoint, RpcError, ThreadId, TurnStatus};
use std::time::Duration;

/// Opens a surface in the right panel of the thread on screen, or goes to its tab. A file
/// opens to be looked at: the next one takes its place unless the user keeps it. Nothing
/// happens without a thread.
pub fn open(app: App, surface: Surface) {
    let Some(thread_id) = app.router.thread_untracked() else {
        return;
    };
    aim(app, &thread_id, &surface);
    app.panels
        .update(&thread_id, |panel| panel.show(surface, true));
}

/// Like [`open`], in a tab that stays when the next file is looked at.
fn open_to_stay(app: App, thread_id: &ThreadId, surface: Surface) {
    aim(app, thread_id, &surface);
    app.panels
        .update(thread_id, |panel| panel.show(surface, false));
}

/// Closes a surface when it shows, else opens it.
pub fn toggle(app: App, surface: Surface) {
    let shows = app.panels.current.with_untracked(|panel| {
        let panel = panel.as_ref().filter(|panel| panel.open);
        panel
            .and_then(ThreadPanel::active)
            .is_some_and(|tab| tab.id() == surface.id())
    });
    if shows {
        app.panels.update_current(|panel| panel.open = false);
    } else {
        open(app, surface);
    }
}

/// Tells the views of files and changes what to scroll to.
fn aim(app: App, thread_id: &ThreadId, surface: &Surface) {
    match surface {
        Surface::Diff {
            scope: Some(scope),
            path,
        } => app.review.diff.set(Some(DiffTarget {
            thread_id: thread_id.clone(),
            scope: scope.clone(),
            path: path.clone(),
        })),
        Surface::File { path, line } => app.review.file.set(Some(FileTarget {
            thread_id: thread_id.clone(),
            path: path.clone(),
            line: *line,
        })),
        _ => {}
    }
}

/// Something asked from the server.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Load<T> {
    Waiting,
    Ready(T),
    Failed(RpcError),
}

impl<T> From<Result<T, RpcError>> for Load<T> {
    fn from(reply: Result<T, RpcError>) -> Self {
        match reply {
            Ok(value) => Self::Ready(value),
            Err(error) => Self::Failed(error),
        }
    }
}

/// Tells the answer to the last question from late answers to earlier ones.
#[derive(Clone, Copy)]
struct Latest(StoredValue<u64>);

impl Latest {
    fn new() -> Self {
        Self(StoredValue::new(0))
    }

    /// The ticket of a new question.
    fn next(self) -> u64 {
        self.0.update_value(|last| *last += 1);
        self.0.get_value()
    }

    /// False too once the component is gone.
    fn is(self, ticket: u64) -> bool {
        self.0.try_get_value() == Some(ticket)
    }
}

/// Tools that end within this time count as one change.
const WORK_SETTLES: Duration = Duration::from_millis(300);

/// Follows a count that may go up in bursts, a moment later.
fn settled(count: ArcRwSignal<u64>) -> RwSignal<u64> {
    let shown = RwSignal::new(count.get_untracked());
    let waits = StoredValue::new(false);
    Effect::new(move || {
        if count.get() == shown.get_untracked() || waits.get_value() {
            return;
        }
        waits.set_value(true);
        let count = count.clone();
        set_timeout(
            move || {
                waits.try_set_value(false);
                shown.try_set(count.get_untracked());
            },
            WORK_SETTLES,
        );
    });
    shown
}

/// Changes whenever files of the workspace probably did: a tool or a turn ended, a turn was
/// measured or taken back, git was used here, the page was shown again, the connection came
/// back. Zero while disconnected.
pub(crate) fn workspace_changes(app: App, thread_id: &ThreadId) -> Memo<u64> {
    let id = thread_id.clone();
    let state = app.open.open(thread_id);
    let turns = RwSignal::from(state.turns);
    let worked = settled(state.worked);
    let shown = RwSignal::new(0u64);
    let listener = window_event_listener(leptos::ev::visibilitychange, move |_| {
        if !document().hidden() {
            shown.update(|times| *times += 1);
        }
    });
    on_cleanup(move || listener.remove());
    let ended = Memo::new(move |_| {
        turns.with(|turns| {
            let last = turns.last().map(|turn| turn.id.clone());
            let ended = turns
                .iter()
                .filter(|turn| turn.status != TurnStatus::Running)
                .count();
            let measured = turns
                .iter()
                .filter(|turn| turn.checkpoint != Checkpoint::Pending)
                .count();
            (last, ended, measured)
        })
    });
    let live = Memo::new(move |_| app.net.status.get() == Connection::Live);
    let count = StoredValue::new(0u64);
    Memo::new(move |_| {
        ended.with(|_| ());
        worked.track();
        shown.track();
        git::uses(&id);
        if !live.get() {
            return 0;
        }
        count.update_value(|count| *count += 1);
        count.get_value()
    })
}

/// `src/panel/` and `mod.rs`.
fn split_path(path: &str) -> (&str, &str) {
    path.rsplit_once('/')
        .map_or(("", path), |(folder, _)| path.split_at(folder.len() + 1))
}

/// A path whose folders give way first when room is short.
#[component]
fn Path(#[prop(into)] path: String) -> impl IntoView {
    let (folder, name) = split_path(&path);
    view! {
        <span class="path">
            <span class="path-folder"><bdi>{folder.to_owned()}</bdi></span>
            <span class="path-name">{name.to_owned()}</span>
        </span>
    }
}

/// Calls `f` at each frame until it returns true, or `frames` have passed.
fn once_there(frames: u32, f: impl Fn() -> bool + 'static) {
    request_animation_frame(move || {
        if frames > 0 && !f() {
            once_there(frames - 1, f);
        }
    });
}

/// Scrolls an element to the middle of what holds it.
fn to_center(element: &web_sys::Element) {
    let options = web_sys::ScrollIntoViewOptions::new();
    options.set_block(web_sys::ScrollLogicalPosition::Center);
    options.set_inline(web_sys::ScrollLogicalPosition::Nearest);
    element.scroll_into_view_with_scroll_into_view_options(&options);
}

/// The fence of a block of code that holds `text`: longer than any inside.
fn fence(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for letter in text.chars() {
        run = if letter == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    "`".repeat(longest.max(2) + 1)
}

/// `1 file`, `3 files`.
fn count(number: usize, singular: &str, plural: &str) -> String {
    let noun = if one(number) { singular } else { plural };
    format!("{number} {noun}")
}

fn copy_path(app: App, path: &str) -> MenuEntry {
    let path = path.to_owned();
    MenuEntry::item(t!("Copy path", "Copier le chemin"), move || {
        copy(app, path.clone(), t!("Path", "Chemin"))
    })
    .icon(Icon::Copy)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_split_before_the_name() {
        assert_eq!(split_path("src/é/a.rs"), ("src/é/", "a.rs"));
        assert_eq!(split_path("a.rs"), ("", "a.rs"));
        assert_eq!(split_path("dir/"), ("dir/", ""));
        assert_eq!(split_path(""), ("", ""));
    }

    #[test]
    fn a_fence_is_longer_than_those_inside() {
        assert_eq!(fence(""), "```");
        assert_eq!(fence("a `b` ``c``"), "```");
        assert_eq!(fence("```"), "````");
        assert_eq!(fence("x`````"), "``````");
    }

    #[test]
    fn counts_agree_with_their_noun() {
        assert_eq!(count(0, "file", "files"), "0 files");
        assert_eq!(count(1, "file", "files"), "1 file");
        assert_eq!(count(2, "file", "files"), "2 files");
    }
}
