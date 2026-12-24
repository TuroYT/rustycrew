//! Opens the workspace and its files in the editors of the computer the server runs on.

use crate::app::App;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{EditorOpen, EditorsList};
use rustycrew_proto::{Editor, ThreadId};

/// The editors that can be opened, asked for once: empty until known, and when this page
/// is on another computer.
pub fn editors(app: App) -> ArcRwSignal<Vec<Editor>> {
    thread_local! {
        static KNOWN: std::cell::OnceCell<ArcRwSignal<Vec<Editor>>> =
            const { std::cell::OnceCell::new() };
    }
    KNOWN.with(|known| {
        known
            .get_or_init(|| {
                let found = ArcRwSignal::new(Vec::new());
                if untrack(|| app.shell.full_access()) {
                    let reply = app.net.call(EditorsList {});
                    let found = found.clone();
                    spawn_local(async move {
                        // Without an answer there is no editor to offer.
                        if let Ok(list) = reply.await {
                            found.set(list);
                        }
                    });
                }
                found
            })
            .clone()
    })
}

/// The one the user prefers, or else the first.
pub fn preferred(editors: &[Editor], wanted: Option<&str>) -> Option<Editor> {
    editors
        .iter()
        .find(|editor| Some(editor.id.as_str()) == wanted)
        .or_else(|| editors.first())
        .cloned()
}

/// The editor to open files in now, if any. Tracked.
pub fn chosen(app: App) -> Option<Editor> {
    let wanted = app.prefs.with(|prefs| prefs.default_editor.clone());
    editors(app).with(|editors| preferred(editors, wanted.as_deref()))
}

/// Opens a file, or the whole workspace without one.
pub fn open(
    app: App,
    thread_id: &ThreadId,
    editor: &Editor,
    path: Option<&str>,
    line: Option<u32>,
) {
    app.run(EditorOpen {
        thread_id: thread_id.clone(),
        editor: editor.id.clone(),
        path: path.map(str::to_owned),
        line,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preferred_editor_comes_first_when_it_is_there() {
        let editor = |id: &str| Editor {
            id: id.into(),
            name: id.into(),
        };
        let all = [editor("a"), editor("b")];
        let id = |wanted| preferred(&all, wanted).map(|editor| editor.id);
        assert_eq!(id(None).as_deref(), Some("a"));
        assert_eq!(id(Some("b")).as_deref(), Some("b"));
        assert_eq!(id(Some("gone")).as_deref(), Some("a"));
        assert!(preferred(&[], Some("a")).is_none());
    }
}
