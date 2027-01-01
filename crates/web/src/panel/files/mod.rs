//! Files of the workspace, to find, read and edit. Styles: `styles/files.css`.

mod browser;
mod crumbs;
mod edit;
pub mod finder;
mod folders;
mod media;
mod pdf;
mod search;
mod source;
mod table;
mod text;
mod view;

use self::browser::Browser;
use self::folders::Folders;
use self::view::FileView;
use super::Surface;
use super::explorer::{DEFAULT_WIDTH, Explorer};
use crate::app::use_app;
use crate::prefs::storage;
use leptos::html;
use leptos::prelude::*;
pub use media::load_media;
use rustycrew_i18n::t;
use rustycrew_proto::ThreadId;

const EXPLORER_OPEN: &str = "rustycrew:file-explorer-open";
const EXPLORER_WIDTH: &str = "rustycrew:file-explorer-width";
/// Narrower windows start without the list beside a file, in pixels.
const NARROW: f64 = 640.0;

/// Shows or hides the list beside a file, also the next time.
fn set_explorer(explorer: RwSignal<bool>, open: bool) {
    explorer.set(open);
    storage::set(EXPLORER_OPEN, &open);
}

/// The folders of the thread's workspace, and the open file beside them. One view for both
/// kinds of tabs, so that the list stays as it is while files come and go. Data:
/// `FilesList`, `FilesSearch`, `FileRead`, `FileWrite`.
#[component]
pub fn FilesPanel(
    /// The open thread. A new instance is mounted when it changes.
    thread_id: ThreadId,
) -> impl IntoView {
    let app = use_app();
    let folders = Folders::new(app, &thread_id);
    let path = Memo::new(move |_| {
        app.panels
            .read(|panel| match panel.active().map(|tab| &tab.surface) {
                Some(Surface::File { path, .. }) => Some(path.clone()),
                _ => None,
            })
    });
    let is_wide = window()
        .inner_width()
        .ok()
        .and_then(|width| width.as_f64())
        .is_none_or(|width| width >= NARROW);
    let explorer = RwSignal::new(storage::get_json(EXPLORER_OPEN).unwrap_or(is_wide));
    let width = RwSignal::new(storage::get_json(EXPLORER_WIDTH).unwrap_or(DEFAULT_WIDTH));
    let row = NodeRef::<html::Div>::new();
    let has_file = Memo::new(move |_| path.with(Option::is_some));
    let is_listed = Memo::new(move |_| explorer.get() || !has_file.get());
    view! {
        <div class="files" class:has-file=has_file node_ref=row>
            {move || path.get().map(|path| view! { <FileView folders path explorer/> })}
            <Show when=move || is_listed.get()>
                <Explorer
                    row label={t!("Resize Files", "Redimensionner la liste des fichiers")} width
                    on_resize_to=move |to| width.set(to)
                    on_done=move |()| {
                        storage::set(EXPLORER_WIDTH, &width.get_untracked());
                    }
                >
                    <Browser folders selected=path/>
                </Explorer>
            </Show>
        </div>
    }
}
