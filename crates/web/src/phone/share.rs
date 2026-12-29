//! What another app of the phone shared, on its way to a message. The user chooses the thread
//! in the palette, then the composer takes it like files picked there.

use super::{Phone, ToShell, get};
use crate::app::App;
use crate::composer::draft::{Draft, Given};
use crate::new_thread::{no_scratch, scratch};
use crate::router::Route;
use crate::ui::{Overlay, Toast};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::{ProjectId, ThreadId};
use serde::Deserialize;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// The shell holds the files at `/shared/{id}/{position}`, until the page has them.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Share {
    pub id: String,
    /// Empty when there are only files.
    pub text: String,
    pub files: Vec<SharedFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SharedFile {
    pub name: String,
    pub mime: String,
}

/// Which message it goes in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Thread(ThreadId),
    /// The one of a new thread. `None` starts without a project.
    New(Option<ProjectId>),
}

impl Share {
    /// Two short lines: what it is, and what happens to it.
    fn in_words(&self) -> (String, String) {
        let line = self
            .text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty());
        let what = match (self.files.as_slice(), line) {
            ([], line) => line.unwrap_or_default().to_owned(),
            ([only], None) => only.name.clone(),
            ([only], Some(_)) => {
                let name = &only.name;
                t!(format!("{name} and a text"), format!("{name} et un texte"))
            }
            (files, None) => {
                let count = files.len();
                t!(format!("{count} files"), format!("{count} fichiers"))
            }
            (files, Some(_)) => {
                let count = files.len();
                t!(
                    format!("{count} files and a text"),
                    format!("{count} fichiers et un texte")
                )
            }
        };
        let then = t!(
            "Nothing is sent before you press Send.",
            "Rien n’est envoyé avant que vous appuyiez sur Envoyer."
        );
        (what, then.to_owned())
    }
}

impl Phone {
    pub(super) fn offer(&self, share: Share) {
        if self.heard.with_value(|id| *id != share.id) {
            self.heard.set_value(share.id.clone());
            self.offered.set(Some(share));
        }
    }

    /// What waits for a message, for the palette. Tracked.
    pub fn offer_in_words(&self) -> Option<(String, String)> {
        self.offered
            .with(|share| share.as_ref().map(Share::in_words))
    }

    /// Gives up what was shared, if it still waits.
    pub fn decline(&self) {
        if let Some(share) = self.offered.try_update(Option::take).flatten() {
            self.tell(&ToShell::Taken { id: &share.id });
        }
    }
}

/// Asks where to put what was shared, once the threads are known.
pub fn follow(app: App) {
    let Some(phone) = get() else {
        return;
    };
    Effect::new(move || {
        if phone.offered.with(Option::is_none) {
            return;
        }
        if untrack(|| app.shell.full_access()) {
            app.ui.show(Overlay::Share);
        } else {
            let machine = untrack(|| phone.machine());
            app.ui.toasts.show(
                Toast::error(t!("Nothing was added", "Rien n’a été ajouté")).text(t!(
                    format!("This phone may only watch {machine}. Pair it again with full access to send messages."),
                    format!("Ce téléphone peut seulement suivre {machine}. Associez-le à nouveau avec l’accès complet pour envoyer des messages.")
                )),
            );
            phone.decline();
        }
    });
}

/// Goes to the message and puts there what waits.
pub fn deliver(app: App, target: Target) {
    let Some(phone) = get() else {
        return;
    };
    let Some(share) = phone.offered.try_update(Option::take).flatten() else {
        return;
    };
    spawn_local(async move {
        let draft = match target {
            Target::Thread(id) => {
                let draft = Draft::of_thread(id.as_str());
                app.router.go(Route::Thread(id));
                draft
            }
            Target::New(project) => {
                let project = match project {
                    Some(id) => Ok(id),
                    None => scratch(app).await,
                };
                match project {
                    Ok(id) => {
                        let draft = Draft::of_new_thread(&id);
                        app.router.go(Route::New { project: Some(id) });
                        draft
                    }
                    Err(error) => {
                        no_scratch(app, error);
                        // Asked again: it is still there.
                        phone.offered.set(Some(share));
                        return;
                    }
                }
            }
        };
        let files = read_all(app, &share).await;
        draft.give(Given {
            text: share.text,
            files,
        });
        phone.tell(&ToShell::Taken { id: &share.id });
    });
}

async fn read_all(app: App, share: &Share) -> Vec<web_sys::File> {
    let mut files = Vec::with_capacity(share.files.len());
    let mut lost = Vec::new();
    for (at, file) in share.files.iter().enumerate() {
        match read(&share.id, at, file).await {
            Ok(file) => files.push(file),
            Err(_) => lost.push(file.name.as_str()),
        }
    }
    if !lost.is_empty() {
        app.ui.toasts.show(
            Toast::error(t!(
                "Some files could not be read",
                "Certains fichiers sont illisibles"
            ))
            .text({
                let lost = lost.join(", ");
                t!(
                    format!("Share them again: {lost}."),
                    format!("Partagez-les à nouveau : {lost}.")
                )
            }),
        );
    }
    files
}

async fn read(id: &str, at: usize, file: &SharedFile) -> Result<web_sys::File, JsValue> {
    let answer = window().fetch_with_str(&format!("/shared/{id}/{at}"));
    let answer: web_sys::Response = JsFuture::from(answer).await?.dyn_into()?;
    if !answer.ok() {
        return Err(answer.status().into());
    }
    let bytes = JsFuture::from(answer.blob()?).await?;
    let options = web_sys::FilePropertyBag::new();
    options.set_type(&file.mime);
    web_sys::File::new_with_blob_sequence_and_options(
        &js_sys::Array::of1(&bytes),
        &file.name,
        &options,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str, files: &[&str]) -> String {
        let file = |name: &&str| SharedFile {
            name: (*name).to_owned(),
            mime: String::new(),
        };
        let share = Share {
            id: "a".into(),
            text: text.into(),
            files: files.iter().map(file).collect(),
        };
        share.in_words().0
    }

    #[test]
    fn a_share_is_told_in_one_line() {
        assert_eq!(words("", &[]), "");
        assert_eq!(words("\n  é \nmore", &[]), "é");
        assert_eq!(words(" ", &["a.png"]), "a.png");
        assert_eq!(words("look", &["a.png"]), "a.png and a text");
        assert_eq!(words("", &["a", "b"]), "2 files");
        assert_eq!(words("x", &["a", "b"]), "2 files and a text");
    }
}
