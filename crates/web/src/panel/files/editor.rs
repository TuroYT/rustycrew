//! Editing a file. What was typed is kept until it is saved or thrown away on purpose,
//! also when somebody else changes the file meanwhile.

use super::Files;
use super::text::{Ends, for_field, indent};
use crate::panel::Load;
use crate::panel::diff::align::compare;
use crate::panel::diff::body::Hunks;
use crate::panel::diff::model::FileModel;
use crate::panel::drafts::{self, Draft, Field};
use crate::panel::lazy::Lazy;
use crate::ui::{Button, Choice, Kind, Question};
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{FileRead, FileWrite};
use rustycrew_proto::{ErrorCode, FileContent};
use std::sync::Arc;
use wasm_bindgen::JsCast;

/// The file as it is on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Disk {
    text: String,
    /// `None` when there is no such file any more.
    version: Option<String>,
}

fn disk(content: &Load<FileContent>) -> Option<Disk> {
    match content {
        Load::Ready(FileContent::Text { text, version, .. }) => Some(Disk {
            text: text.clone(),
            version: Some(version.clone()),
        }),
        Load::Failed(error) if error.code == ErrorCode::NotFound => Some(Disk::default()),
        _ => None,
    }
}

/// Whether the file on disk is no longer the one the edit started from.
fn conflicts(draft: &Draft, disk: &Disk) -> bool {
    draft.version != disk.version && draft.text != for_field(&disk.text)
}

#[derive(Clone, Copy)]
struct Edit {
    files: Files,
    path: StoredValue<String>,
    content: RwSignal<Load<FileContent>>,
    /// Closes the editor when set to false.
    editing: RwSignal<bool>,
    draft: RwSignal<Draft>,
    saving: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
}

impl Edit {
    fn field(&self) -> Field {
        Field::File(self.path.get_value())
    }

    /// Tracked.
    fn disk(&self) -> Option<Disk> {
        self.content.with(disk)
    }

    /// Tracked.
    fn is_changed(&self) -> bool {
        let on_disk = self.disk().map(|disk| for_field(&disk.text));
        self.draft
            .with(|draft| Some(&draft.text) != on_disk.as_ref())
    }

    /// Tracked.
    fn conflict(&self) -> Option<Disk> {
        let disk = self.disk()?;
        self.draft
            .with(|draft| conflicts(draft, &disk))
            .then_some(disk)
    }

    /// Remembers what is typed, or forgets it when it is what the disk has.
    fn keep(&self) {
        let changed = untrack(|| self.is_changed());
        let field = self.field();
        self.files.thread_id.with_value(|id| {
            let was = drafts::get(id, &field).is_some();
            if changed {
                drafts::set(id, field, self.draft.get_untracked());
            } else {
                drafts::forget(id, &field);
            }
            if was != changed {
                self.files.edits.update(|edits| *edits += 1);
            }
        });
    }

    fn type_in(&self, text: String) {
        self.draft.update(|draft| draft.text = text);
        self.keep();
    }

    /// Writes over `version`. When the disk has another one, nothing is written and the
    /// two texts are shown.
    fn save(&self, version: Option<String>) {
        if self.saving.get_untracked() {
            return;
        }
        let edit = *self;
        let typed = self.draft.with_untracked(|draft| draft.text.clone());
        let ends = untrack(|| self.disk()).map_or(Ends::Lf, |disk| Ends::of(&disk.text));
        let text = ends.restore(&typed);
        self.saving.set(true);
        self.problem.set(None);
        let reply = self.files.app.net.call(FileWrite {
            thread_id: self.files.thread_id.get_value(),
            path: self.path.get_value(),
            text: text.clone(),
            version,
        });
        let (id, field) = (self.files.thread_id.get_value(), self.field());
        spawn_local(async move {
            let reply = reply.await;
            if edit.saving.try_set(false).is_some() {
                // The editor is gone. After a failure its draft waits for the next one.
                let unchanged = drafts::get(&id, &field).is_some_and(|draft| draft.text == typed);
                if reply.is_ok() && unchanged {
                    drafts::forget(&id, &field);
                }
                return;
            }
            match reply {
                Ok(version) => {
                    edit.draft
                        .update(|draft| draft.version = Some(version.clone()));
                    edit.content.set(Load::Ready(FileContent::Text {
                        text,
                        version,
                        truncated: false,
                    }));
                    edit.keep();
                    edit.files.app.ui.toasts.info("File saved");
                }
                Err(error) => {
                    if matches!(error.code, ErrorCode::Conflict | ErrorCode::NotFound) {
                        edit.read_disk();
                    } else {
                        edit.problem.set(Some(error.message));
                    }
                }
            }
        });
    }

    fn read_disk(&self) {
        let edit = *self;
        let reply = self.files.app.net.call(FileRead {
            thread_id: self.files.thread_id.get_value(),
            path: self.path.get_value(),
        });
        spawn_local(async move {
            let now = Load::from(reply.await);
            if disk(&now).is_some() {
                let _ = edit.content.try_set(now);
            } else {
                let text = "The file changed on disk and its new content cannot be read. Your text is still here.";
                let _ = edit.problem.try_set(Some(text.into()));
            }
        });
    }

    /// Goes back to reading, dropping what was typed.
    fn leave(&self) {
        let field = self.field();
        self.files
            .thread_id
            .with_value(|id| drafts::forget(id, &field));
        self.files.edits.update(|edits| *edits += 1);
        self.editing.set(false);
    }

    fn done(&self) {
        let edit = *self;
        if !untrack(|| self.is_changed()) {
            return self.leave();
        }
        self.files.app.ui.ask(
            Question::new(
                "Close without saving?",
                format!("Your edits of {} are lost.", self.path.get_value()),
            ),
            vec![Choice::danger("Discard my edits", move || edit.leave())],
        );
    }
}

#[component]
pub fn Editor(
    files: Files,
    path: String,
    /// What the disk has, read again whenever the workspace changes.
    content: RwSignal<Load<FileContent>>,
    editing: RwSignal<bool>,
) -> impl IntoView {
    let kept = files
        .thread_id
        .with_value(|id| drafts::get(id, &Field::File(path.clone())));
    let now = content.with_untracked(disk).unwrap_or_default();
    let edit = Edit {
        files,
        path: StoredValue::new(path.clone()),
        content,
        editing,
        draft: RwSignal::new(kept.unwrap_or_else(|| Draft {
            text: for_field(&now.text),
            version: now.version,
        })),
        saving: RwSignal::new(false),
        problem: RwSignal::new(None),
    };
    // Follow the disk for as long as nothing was typed.
    Effect::new(move |before: Option<Option<Disk>>| {
        let now = edit.disk();
        if let (Some(Some(before)), Some(now)) = (&before, &now)
            && before != now
            && edit
                .draft
                .with_untracked(|draft| draft.text == for_field(&before.text))
        {
            edit.draft.set(Draft {
                text: for_field(&now.text),
                version: now.version.clone(),
            });
        }
        now
    });
    let field = NodeRef::<html::Textarea>::new();
    Effect::new(move || {
        if let Some(field) = field.get() {
            let _ = field.focus();
            let _ = field.set_selection_range(0, 0);
            field.set_scroll_top(0);
        }
    });
    let save = move || {
        if untrack(|| edit.is_changed() && edit.conflict().is_none()) {
            edit.save(edit.draft.with_untracked(|draft| draft.version.clone()));
        }
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        let primary = event.ctrl_key() || event.meta_key();
        if primary && event.key().eq_ignore_ascii_case("s") {
            event.prevent_default();
            save();
        } else if event.key() == "Tab" && !event.shift_key() && !primary && !event.alt_key() {
            event.prevent_default();
            let unit = edit.draft.with_untracked(|draft| indent(&draft.text));
            insert(unit);
        }
    };
    let conflict = Memo::new(move |_| edit.conflict());
    view! {
        <div class="editor">
            {move || conflict.get().map(|disk| view! { <Conflict edit disk/> })}
            {move || edit.problem.get().map(|text| view! { <p class="editor-problem panel-failure" role="alert">{text}</p> })}
            <textarea
                class="editor-field mono" node_ref=field aria-label=format!("Text of {path}")
                spellcheck="false" autocapitalize="none" autocomplete="off" wrap="off"
                prop:value=move || edit.draft.with(|draft| draft.text.clone())
                on:input=move |event| edit.type_in(event_target_value(&event))
                on:keydown=on_key
            ></textarea>
            <div class="editor-foot">
                <span class="note">"Tab indents. Shift+Tab leaves the text."</span>
                <Button on:click=move |_| edit.done()>"Close"</Button>
                <Button
                    kind=Kind::Primary busy=edit.saving on:click=move |_| save()
                    disabled=Signal::derive(move || !edit.is_changed() || conflict.get().is_some())
                >"Save"</Button>
            </div>
        </div>
    }
}

/// Types into the focused field, so that the browser can undo it.
fn insert(text: &str) {
    if let Ok(document) = document().dyn_into::<web_sys::HtmlDocument>() {
        let _ = document.exec_command_with_show_ui_and_value("insertText", false, text);
    }
}

/// Both texts, and what to do with them.
#[component]
fn Conflict(edit: Edit, disk: Disk) -> impl IntoView {
    let comparing = RwSignal::new(false);
    let gone = disk.version.is_none();
    let on_disk = StoredValue::new(disk);
    let use_disk = move |_| {
        let mine = edit.draft.get_untracked();
        let disk = on_disk.get_value();
        edit.draft.set(Draft {
            text: for_field(&disk.text),
            version: disk.version,
        });
        edit.keep();
        let id = edit.files.thread_id.get_value();
        let field = edit.field();
        let restore = move || {
            // Also when the editor was closed since: it finds the draft when it opens.
            drafts::set(&id, field.clone(), mine.clone());
            let _ = edit.draft.try_set(mine.clone());
        };
        edit.files.app.ui.toasts.with_action(
            "Your text was replaced by the one on disk",
            "Undo",
            restore,
        );
    };
    let keep_mine = move |_| edit.save(on_disk.with_value(|disk| disk.version.clone()));
    view! {
        <div class="conflict" role="alert">
            <p>
                {if gone {
                    "This file was deleted while you were editing it. Your text is still here."
                } else {
                    "This file changed on disk while you were editing it. Both texts are kept until you choose."
                }}
            </p>
            <div class="conflict-actions">
                {(!gone).then(|| view! {
                    <Button on:click=move |_| comparing.update(|on| *on = !*on)>
                        {move || if comparing.get() { "Hide differences" } else { "Compare" }}
                    </Button>
                    <Button on:click=use_disk>"Use the one on disk"</Button>
                })}
                <Button busy=edit.saving on:click=keep_mine>
                    {if gone { "Create it again" } else { "Save mine over it" }}
                </Button>
            </div>
            {move || comparing.get().then(|| view! { <Differences edit on_disk/> })}
        </div>
    }
}

/// Follows what is typed.
#[component]
fn Differences(edit: Edit, on_disk: StoredValue<Disk>) -> impl IntoView {
    let lazy = Lazy::new();
    let hunks = move || {
        let disk = on_disk.with_value(|disk| for_field(&disk.text));
        let path = edit.path.get_value();
        let diff = edit.draft.with(|draft| compare(&path, &disk, &draft.text));
        let file = Arc::new(FileModel::new(diff));
        view! { <Hunks file lazy notes=None/> }
    };
    view! {
        <div class="conflict-diff" node_ref=lazy.root>
            <p class="note">"Removed lines are on disk only, added lines are in your text only."</p>
            {hunks}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::RpcError;

    fn draft(text: &str, version: &str) -> Draft {
        Draft {
            text: text.into(),
            version: Some(version.into()),
        }
    }

    fn on_disk(text: &str, version: &str) -> Disk {
        Disk {
            text: text.into(),
            version: Some(version.into()),
        }
    }

    #[test]
    fn another_version_conflicts_unless_the_text_is_the_same() {
        assert!(!conflicts(&draft("mine", "1"), &on_disk("old", "1")));
        assert!(conflicts(&draft("mine", "1"), &on_disk("theirs", "2")));
        assert!(!conflicts(&draft("a\nb", "1"), &on_disk("a\r\nb", "2")));
        assert!(conflicts(&draft("mine", "1"), &Disk::default()));
    }

    #[test]
    fn a_deleted_file_is_an_answer_and_a_lost_connection_is_not() {
        let failed = |code| Load::Failed(RpcError::new(code, ""));
        assert_eq!(disk(&failed(ErrorCode::NotFound)), Some(Disk::default()));
        assert_eq!(disk(&failed(ErrorCode::External)), None);
        assert_eq!(disk(&Load::Waiting), None);
        assert_eq!(disk(&Load::Ready(FileContent::Binary { size: 1 })), None);
    }
}
