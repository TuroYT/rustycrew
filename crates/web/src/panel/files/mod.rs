//! The Files tab. Styles: `styles/files.css`.

mod editor;
mod search;
mod text;
mod tree;
mod viewer;

use self::search::{Results, Search, SearchField};
use self::tree::{Listings, Tree, parents, sort};
use self::viewer::Viewer;
use super::{Load, workspace_changes};
use crate::app::{App, use_app};
use crate::ui::{Icon, IconButton};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::FilesList;
use rustycrew_proto::{ProjectId, ThreadId};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

/// The file on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Open {
    path: String,
    line: Option<u32>,
    /// Tells two requests for the same line apart.
    request: u64,
}

/// What a thread had open when the tab was last closed.
#[derive(Clone, Default)]
struct Left {
    path: Option<String>,
    expanded: BTreeSet<String>,
}

thread_local! {
    static LEFT: RefCell<HashMap<ThreadId, Left>> = RefCell::default();
}

#[derive(Clone, Copy)]
struct Files {
    app: App,
    thread_id: StoredValue<ThreadId>,
    open: RwSignal<Option<Open>>,
    listings: RwSignal<Listings>,
    expanded: RwSignal<BTreeSet<String>>,
    /// Where there is room for one of them, the tree shows instead of the file.
    browsing: RwSignal<bool>,
    /// Changes when a file starts or stops having unsaved edits.
    edits: RwSignal<u32>,
    /// See [`workspace_changes`].
    revision: Memo<u64>,
    requests: StoredValue<u64>,
}

impl Files {
    fn project(&self) -> Option<ProjectId> {
        let thread = self
            .thread_id
            .with_value(|id| self.app.shell.thread_untracked(id));
        thread.map(|thread| thread.project_id)
    }

    fn show(&self, path: String, line: Option<u32>) {
        let request = self.requests.get_value() + 1;
        self.requests.set_value(request);
        self.expanded.update(|open| open.extend(parents(&path)));
        self.open.set(Some(Open {
            path,
            line,
            request,
        }));
        self.browsing.set(false);
        self.read_missing();
    }

    fn toggle(&self, folder: &str) {
        self.expanded.update(|open| {
            if !open.remove(folder) {
                open.insert(folder.to_owned());
            }
        });
        self.read_missing();
    }

    /// Lists the open folders that were not, or that could not be.
    fn read_missing(&self) {
        let missing: Vec<String> = self.listings.with_untracked(|listings| {
            self.wanted()
                .into_iter()
                .filter(|folder| matches!(listings.get(folder), None | Some(Load::Failed(_))))
                .collect()
        });
        for folder in missing {
            self.listings.update(|listings| {
                listings.insert(folder.clone(), Load::Waiting);
            });
            self.list(folder);
        }
    }

    fn wanted(&self) -> Vec<String> {
        self.expanded.with_untracked(|open| {
            std::iter::once(String::new())
                .chain(open.iter().cloned())
                .collect()
        })
    }

    /// Lists the open folders again. Closed ones are read anew when opened.
    fn refresh(&self) {
        let wanted = self.wanted();
        self.listings
            .update(|listings| listings.retain(|folder, _| wanted.contains(folder)));
        for folder in wanted {
            self.list(folder);
        }
    }

    fn list(&self, folder: String) {
        let files = *self;
        let reply = self.app.net.call(FilesList {
            thread_id: self.thread_id.get_value(),
            path: folder.clone(),
        });
        spawn_local(async move {
            let reply = reply.await.map(|mut entries| {
                sort(&mut entries);
                entries
            });
            let _ = files.listings.try_update(|listings| {
                // A connection lost meanwhile is no reason to empty the tree.
                let keeps = matches!(listings.get(&folder), Some(Load::Ready(_)));
                if reply.is_ok() || !keeps || files.app.net.is_live() {
                    listings.insert(folder, Load::from(reply));
                }
            });
        });
    }
}

/// The files of the thread's workspace, to read and edit. Data: `FilesList`, `FileRead`, `FileWrite`.
#[component]
pub fn FilesPanel(
    /// The open thread. A new instance is mounted when it changes.
    thread_id: ThreadId,
) -> impl IntoView {
    let app = use_app();
    let left = LEFT.with_borrow(|left| left.get(&thread_id).cloned().unwrap_or_default());
    let files = Files {
        app,
        revision: workspace_changes(app, &thread_id),
        thread_id: StoredValue::new(thread_id.clone()),
        open: RwSignal::new(left.path.map(|path| Open {
            path,
            line: None,
            request: 0,
        })),
        listings: RwSignal::new(Listings::new()),
        expanded: RwSignal::new(left.expanded),
        browsing: RwSignal::new(false),
        edits: RwSignal::new(0),
        requests: StoredValue::new(0),
    };
    let remembered = thread_id.clone();
    Effect::new(move || {
        let left = Left {
            path: files
                .open
                .with(|open| open.as_ref().map(|o| o.path.clone())),
            expanded: files.expanded.get(),
        };
        LEFT.with_borrow_mut(|all| all.insert(remembered.clone(), left));
    });
    Effect::new(move || {
        let Some(target) = app.review.file.get().filter(|t| t.thread_id == thread_id) else {
            return;
        };
        app.review.file.set(None);
        files.show(target.path, target.line);
    });
    Effect::new(move || {
        if files.revision.get() != 0 {
            files.refresh();
        }
    });

    let search = Search::new(files);
    let searching = Memo::new(move |_| search.typed.with(|typed| !text::query(typed).0.is_empty()));
    let path = Memo::new(move |_| files.open.with(|o| o.as_ref().map(|o| o.path.clone())));
    view! {
        <div
            class="files"
            class:has-file=move || path.get().is_some()
            class:browsing=move || files.browsing.get() || searching.get()
        >
            <div class="files-side">
                <div class="panel-bar">
                    <SearchField search/>
                    <Show when=move || path.get().is_some()>
                        <span class="files-back">
                            <IconButton
                                icon=Icon::File label="Back to the open file"
                                on:click=move |_| {
                                    search.typed.set(String::new());
                                    files.browsing.set(false);
                                }
                            />
                        </span>
                    </Show>
                    <IconButton icon=Icon::RefreshCw label="Refresh" on:click=move |_| files.refresh()/>
                </div>
                <div class="files-list">
                    {move || if searching.get() {
                        view! { <Results search/> }.into_any()
                    } else {
                        view! { <Tree files/> }.into_any()
                    }}
                </div>
            </div>
            <div class="files-main">
                {move || match path.get() {
                    Some(path) => view! { <Viewer files path/> }.into_any(),
                    None => view! {
                        <div class="empty"><p>"Pick a file to read or edit it."</p></div>
                    }.into_any(),
                }}
            </div>
        </div>
    }
}
