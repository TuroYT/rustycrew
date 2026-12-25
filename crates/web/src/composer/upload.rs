//! Sending files to the server while the message is written.

use super::draft::Draft;
use super::files::{self, FileEntry, FileState, Rejection};
use crate::net::Net;
use crate::net::link::Running;
use leptos::prelude::*;
use wasm_bindgen::JsValue;
use web_sys::File;

/// What the browser has to keep to send a file again. Dropping it stops the upload.
pub struct Job {
    file: File,
    sending: Option<Running>,
}

/// What the agent of the message accepts.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    pub images: bool,
    pub agent: String,
    /// Make large images smaller first.
    pub shrink: bool,
}

/// Starts uploading files. Returns why some were refused, in words to show.
pub fn add(net: Net, draft: &Draft, picked: Vec<File>, rules: &Rules) -> Vec<Rejection> {
    let mut taken = draft.files.with_untracked(Vec::len);
    let mut refused = Vec::new();
    for file in picked {
        let name = file.name();
        match files::check(
            &name,
            file.size(),
            &file.type_(),
            taken,
            rules.images,
            &rules.agent,
        ) {
            Ok(()) => {
                taken += 1;
                start(net, draft, file, name, rules.shrink);
            }
            Err(why) => refused.push(why),
        }
    }
    refused
}

/// Text as a file named `name`, for a paste too long to type into the field.
pub fn text_file(name: &str, text: &str) -> Option<File> {
    let parts = js_sys::Array::of1(&JsValue::from_str(text));
    let options = web_sys::FilePropertyBag::new();
    options.set_type("text/plain");
    File::new_with_str_sequence_and_options(&parts, name, &options).ok()
}

fn start(net: Net, draft: &Draft, file: File, name: String, shrink: bool) {
    let id = crate::ui::unique();
    let mime = file.type_();
    let preview = files::is_image(&mime)
        .then(|| web_sys::Url::create_object_url_with_blob(&file).ok())
        .flatten();
    let entry = FileEntry {
        id,
        name,
        size: file.size() as u64,
        mime: mime.clone(),
        preview,
        state: FileState::Uploading { sent: 0 },
    };
    draft.files.update(|files| files.push(entry));
    draft.jobs().borrow_mut().insert(
        id,
        Job {
            file: file.clone(),
            sending: None,
        },
    );
    if !(shrink && super::shrink::can_shrink(&mime)) {
        launch(net, draft, id);
        return;
    }
    let draft = draft.clone();
    leptos::task::spawn_local(async move {
        let file = super::shrink::shrink(file).await;
        let size = file.size() as u64;
        // It may have been removed meanwhile.
        match draft.jobs().borrow_mut().get_mut(&id) {
            Some(job) => job.file = file,
            None => return,
        }
        change(&draft, id, |entry| entry.size = size);
        launch(net, &draft, id);
    });
}

/// Sends a file again after it failed.
pub fn retry(net: Net, draft: &Draft, id: u64) {
    let failed = draft.files.with_untracked(|files| {
        files
            .iter()
            .any(|file| file.id == id && matches!(file.state, FileState::Failed(_)))
    });
    if failed && draft.jobs().borrow().contains_key(&id) {
        change(draft, id, |entry| {
            entry.state = FileState::Uploading { sent: 0 };
        });
        launch(net, draft, id);
    }
}

/// Drops a file from the message, stopping its upload if it is still going.
pub fn remove(draft: &Draft, id: u64) {
    draft.jobs().borrow_mut().remove(&id);
    let gone = draft
        .files
        .try_update(|files| {
            files
                .iter()
                .position(|file| file.id == id)
                .map(|at| files.remove(at))
        })
        .flatten();
    if let Some(entry) = gone {
        release(&entry);
    }
    draft.save_now();
}

/// Lets the browser forget the local copy used for a thumbnail.
pub fn release(entry: &FileEntry) {
    if let Some(url) = &entry.preview {
        let _ = web_sys::Url::revoke_object_url(url);
    }
}

fn change(draft: &Draft, id: u64, edit: impl FnOnce(&mut FileEntry)) {
    draft.files.update(|files| {
        if let Some(entry) = files.iter_mut().find(|entry| entry.id == id) {
            edit(entry);
        }
    });
}

fn launch(net: Net, draft: &Draft, id: u64) {
    let Some(file) = draft.jobs().borrow().get(&id).map(|job| job.file.clone()) else {
        return;
    };
    let on_progress = {
        let draft = draft.clone();
        move |sent| {
            change(&draft, id, |entry| {
                if matches!(entry.state, FileState::Uploading { .. }) {
                    entry.state = FileState::Uploading { sent };
                }
            });
        }
    };
    let upload = net
        .link()
        .upload(&file.name(), &file, Box::new(on_progress));
    let sending = Running::start({
        let draft = draft.clone();
        async move {
            let outcome = upload.await;
            change(&draft, id, |entry| match outcome {
                Ok(attachment) => {
                    entry.name.clone_from(&attachment.name);
                    entry.mime.clone_from(&attachment.mime);
                    entry.size = attachment.size;
                    entry.state = FileState::Done(attachment);
                }
                Err(error) => entry.state = FileState::Failed(error.message),
            });
            draft.save_soon();
        }
    });
    if let Some(job) = draft.jobs().borrow_mut().get_mut(&id) {
        job.sending = Some(sending);
    }
}
