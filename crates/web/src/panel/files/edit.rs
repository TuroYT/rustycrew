//! The text of an open file. Edits save on their own shortly after the last key, never
//! over a change somebody else made on disk: then both texts are kept until the user
//! chooses.

use super::folders::Folders;
use super::text::{Ends, for_field};
use crate::app::App;
use crate::panel::drafts::{self, Draft, Field};
use crate::panel::{Latest, Load, Surface, workspace_changes};
use leptos::leptos_dom::helpers::TimeoutHandle;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{Text, t};
use rustycrew_proto::rpc::{FileRead, FileWrite};
use rustycrew_proto::{ErrorCode, FileContent, ThreadId};
use std::time::Duration;

/// How long after the last key an edit is saved.
const PAUSE: Duration = Duration::from_millis(500);

/// The file as it is on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Disk {
    pub text: String,
    /// `None` when there is no such file any more.
    pub version: Option<String>,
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

/// `Copy`: hand it to everything that shows a part of the file.
#[derive(Clone, Copy)]
pub struct File {
    pub app: App,
    pub thread_id: StoredValue<ThreadId>,
    pub path: StoredValue<String>,
    pub content: RwSignal<Load<FileContent>>,
    /// What the field shows: the text on disk, or what was typed.
    pub draft: RwSignal<Draft>,
    /// Something was typed that is not on disk.
    pub typed: RwSignal<bool>,
    pub saving: RwSignal<bool>,
    /// Why the last edit could not be saved.
    pub problem: RwSignal<Option<String>>,
    /// The version on disk that is not the one the edit started from.
    pub conflict: Memo<Option<Disk>>,
    again: RwSignal<u32>,
    timer: StoredValue<Option<TimeoutHandle>>,
}

impl File {
    pub fn new(folders: Folders, path: String) -> Self {
        let field = Field::File(path.clone());
        let kept = folders.thread_id.with_value(|id| drafts::get(id, &field));
        let content = RwSignal::new(Load::Waiting);
        let typed = RwSignal::new(kept.is_some());
        let draft = RwSignal::new(kept.unwrap_or_default());
        let file = Self {
            app: folders.app,
            thread_id: folders.thread_id,
            path: StoredValue::new(path),
            content,
            draft,
            typed,
            saving: RwSignal::new(false),
            problem: RwSignal::new(None),
            conflict: Memo::new(move |_| {
                if !typed.get() {
                    return None;
                }
                let disk = content.with(disk)?;
                draft.with(|draft| conflicts(draft, &disk)).then_some(disk)
            }),
            again: RwSignal::new(0),
            timer: StoredValue::new(None),
        };
        let latest = Latest::new();
        let revision = file
            .thread_id
            .with_value(|id| workspace_changes(file.app, id));
        Effect::new(move || {
            file.again.track();
            if revision.get() != 0 {
                file.read(latest);
            }
        });
        // A tab that closes saves at once what was still waiting.
        on_cleanup(move || {
            if file.timer.try_get_value().flatten().is_some() {
                file.save();
            }
        });
        file
    }

    /// Whether what is on screen can be changed. Tracked.
    pub fn is_editable(self) -> bool {
        let whole = |content: &Load<FileContent>| {
            matches!(
                content,
                Load::Ready(FileContent::Text {
                    truncated: false,
                    ..
                })
            )
        };
        (self.content.with(whole) || self.typed.get()) && self.app.shell.full_access()
    }

    /// Reads the file again.
    pub fn refresh(self) {
        self.again.update(|times| *times += 1);
    }

    fn read(self, latest: Latest) {
        let ticket = latest.next();
        let reply = self.app.net.call(FileRead {
            thread_id: self.thread_id.get_value(),
            path: self.path.get_value(),
        });
        spawn_local(async move {
            let reply = Load::from(reply.await);
            if latest.is(ticket) && !self.saving.get_untracked() {
                self.take(reply);
            }
        });
    }

    /// Follows the disk, for as long as nothing was typed.
    fn take(self, content: Load<FileContent>) {
        let is_lost = matches!(&content, Load::Failed(error) if error.code != ErrorCode::NotFound);
        let has_text = self
            .content
            .with_untracked(|now| matches!(now, Load::Ready(_)));
        // A file that cannot be read for a moment is no reason to hide what is open.
        if is_lost && has_text && (self.typed.get_untracked() || !self.app.net.is_live()) {
            return;
        }
        if self.content.with_untracked(|now| *now != content) {
            self.content.set(content);
        }
        let Some(disk) = self.content.with_untracked(disk) else {
            return;
        };
        let text = for_field(&disk.text);
        let same = self.draft.with_untracked(|draft| draft.text == text);
        if self.typed.get_untracked() && !same {
            if untrack(|| self.conflict.get()).is_none() {
                self.save_soon();
            }
            return;
        }
        if !same
            || self
                .draft
                .with_untracked(|draft| draft.version != disk.version)
        {
            let version = disk.version;
            self.draft.set(Draft { text, version });
        }
        self.forget();
    }

    fn field(self) -> Field {
        Field::File(self.path.get_value())
    }

    /// Nothing is left to save.
    fn forget(self) {
        let field = self.field();
        self.thread_id.with_value(|id| drafts::forget(id, &field));
        self.typed.set(false);
        self.problem.set(None);
    }

    /// Takes what is in the field now.
    pub fn type_in(self, text: String) {
        if !self.typed.get_untracked() {
            let id = self.path.with_value(|path| {
                let path = path.clone();
                Surface::File { path, line: None }.id()
            });
            // A file that is worked on is no longer only looked at.
            self.thread_id
                .with_value(|thread| self.app.panels.update(thread, |panel| panel.keep(&id)));
        }
        self.draft.update(|draft| draft.text = text);
        let same = self.content.with_untracked(disk).is_some_and(|disk| {
            self.draft
                .with_untracked(|draft| draft.text == for_field(&disk.text))
        });
        if same && !self.saving.get_untracked() {
            self.stop_timer();
            return self.forget();
        }
        let field = self.field();
        self.thread_id
            .with_value(|id| drafts::set(id, field, self.draft.get_untracked()));
        self.typed.set(true);
        self.save_soon();
    }

    fn stop_timer(self) {
        if let Some(timer) = self.timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    }

    fn save_soon(self) {
        self.stop_timer();
        let save = move || {
            if self.timer.try_set_value(None).is_none() {
                self.save();
            }
        };
        self.timer
            .set_value(set_timeout_with_handle(save, PAUSE).ok());
    }

    /// Saves now, unless the disk has something else.
    pub fn save(self) {
        self.stop_timer();
        if untrack(|| self.conflict.try_get().flatten()).is_none() {
            self.write(self.draft.with_untracked(|draft| draft.version.clone()));
        }
    }

    /// Writes what was typed over this version of the file.
    pub fn write(self, version: Option<String>) {
        let may = untrack(|| self.typed.get() && self.is_editable() && !self.saving.get());
        if !may {
            return;
        }
        self.saving.set(true);
        self.problem.set(None);
        let ends = self
            .content
            .with_untracked(disk)
            .map_or(Ends::Lf, |disk| Ends::of(&disk.text));
        spawn_local(write(
            self,
            self.app,
            self.thread_id.get_value(),
            self.path.get_value(),
            ends,
            version,
        ));
    }

    /// Puts the file of the disk in place of what was typed.
    pub fn drop_edits(self) {
        self.stop_timer();
        let mine = self.draft.get_untracked();
        let Some(disk) = self.content.with_untracked(disk) else {
            return;
        };
        self.draft.set(Draft {
            text: for_field(&disk.text),
            version: disk.version,
        });
        self.forget();
        let (id, field) = (self.thread_id.get_value(), self.field());
        let restore = move || {
            // Also when the tab was closed since: it finds the text when it opens.
            drafts::set(&id, field.clone(), mine.clone());
            if self.draft.try_set(mine.clone()).is_none() {
                self.typed.set(true);
            }
        };
        self.app.ui.toasts.with_action(
            t!(
                "Your changes were dropped",
                "Vos modifications ont été abandonnées"
            ),
            t!("Undo", "Annuler"),
            restore,
        );
    }
}

/// Writes the draft of a file until nothing newer was typed, or hands over to the tab that
/// shows it.
async fn write(
    file: File,
    app: App,
    id: ThreadId,
    path: String,
    ends: Ends,
    mut version: Option<String>,
) {
    let field = Field::File(path.clone());
    while let Some(draft) = drafts::get(&id, &field) {
        let text = ends.restore(&draft.text);
        let reply = app.net.call(FileWrite {
            thread_id: id.clone(),
            path: path.clone(),
            text: text.clone(),
            version,
        });
        let reply = reply.await;
        let is_shown = file.saving.try_get_untracked().is_some();
        let new = match reply {
            Ok(new) => new,
            Err(error) if is_shown => {
                file.saving.set(false);
                if matches!(error.code, ErrorCode::Conflict | ErrorCode::NotFound) {
                    file.refresh();
                } else {
                    file.problem.set(Some(error.message));
                }
                return;
            }
            Err(error) => {
                let text = t!(
                    format!(
                        "{path} was not saved. {} Open it to try again.",
                        error.message
                    ),
                    format!(
                        "{path} n’a pas été enregistré. {} Ouvrez-le pour réessayer.",
                        error.message
                    )
                );
                return app.ui.toasts.error(text);
            }
        };
        let latest = drafts::get(&id, &field);
        let is_done = latest
            .as_ref()
            .is_none_or(|latest| latest.text == draft.text);
        if let Some(latest) = latest.filter(|_| !is_done) {
            let version = Some(new.clone());
            drafts::set(&id, field.clone(), Draft { version, ..latest });
        } else {
            drafts::forget(&id, &field);
        }
        if is_shown {
            file.content.set(Load::Ready(FileContent::Text {
                text,
                version: new.clone(),
                truncated: false,
            }));
            file.draft.update(|draft| draft.version = Some(new));
            file.saving.set(false);
            if is_done {
                file.typed.set(false);
            } else {
                file.save_soon();
            }
            return;
        }
        if is_done {
            return;
        }
        version = Some(new);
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
