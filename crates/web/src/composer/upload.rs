//! Sending files to the server while the message is written.
//!
//! The page-wide `net::http::upload` has no way to report bytes sent, so uploads here use
//! `XMLHttpRequest`, whose upload events give a real progress bar.

use super::draft::Draft;
use super::files::{self, FileEntry, FileState, Rejection};
use leptos::prelude::*;
use rustycrew_proto::{Attachment, ErrorCode, MAX_ATTACHMENT_BYTES, RpcError};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Blob, File, XmlHttpRequest};

/// What the browser has to keep to send a file again.
pub struct Job {
    file: File,
    xhr: Option<XmlHttpRequest>,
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
pub fn add(draft: &Draft, picked: Vec<File>, rules: &Rules) -> Vec<Rejection> {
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
                start(draft, file, name, rules.shrink);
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

fn start(draft: &Draft, file: File, name: String, shrink: bool) {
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
            xhr: None,
        },
    );
    if !(shrink && super::shrink::can_shrink(&mime)) {
        launch(draft, id);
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
        launch(&draft, id);
    });
}

/// Sends a file again after it failed.
pub fn retry(draft: &Draft, id: u64) {
    let failed = draft.files.with_untracked(|files| {
        files
            .iter()
            .any(|file| file.id == id && matches!(file.state, FileState::Failed(_)))
    });
    if failed && draft.jobs().borrow().contains_key(&id) {
        change(draft, id, |entry| {
            entry.state = FileState::Uploading { sent: 0 };
        });
        launch(draft, id);
    }
}

/// Drops a file from the message, stopping its upload if it is still going.
pub fn remove(draft: &Draft, id: u64) {
    if let Some(job) = draft.jobs().borrow_mut().remove(&id)
        && let Some(xhr) = job.xhr
    {
        let _ = xhr.abort();
    }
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

fn launch(draft: &Draft, id: u64) {
    let Some((file, name)) = draft.jobs().borrow().get(&id).map(|job| {
        let name = job.file.name();
        (job.file.clone(), name)
    }) else {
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
    let on_done = {
        let draft = draft.clone();
        move |outcome: Result<Attachment, RpcError>| {
            // The file may have been removed meanwhile.
            if !draft.jobs().borrow().contains_key(&id) {
                return;
            }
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
    };
    if crate::router::ONE_PAGE {
        return change(draft, id, |entry| {
            entry.state = FileState::Failed(crate::net::http::alone().message);
        });
    }
    match post(&name, &file, on_progress, on_done) {
        Some(xhr) => {
            if let Some(job) = draft.jobs().borrow_mut().get_mut(&id) {
                job.xhr = Some(xhr);
            }
        }
        None => change(draft, id, |entry| {
            entry.state = FileState::Failed(unreachable().message);
        }),
    }
}

/// Sends the bytes. `done` is called once, whatever happens.
fn post(
    name: &str,
    blob: &Blob,
    progress: impl Fn(u64) + 'static,
    done: impl FnOnce(Result<Attachment, RpcError>) + 'static,
) -> Option<XmlHttpRequest> {
    let xhr = XmlHttpRequest::new().ok()?;
    let url = format!("/api/attachments?name={}", crate::router::encode(name));
    xhr.open_with_async("POST", &url, true).ok()?;
    let done = Rc::new(RefCell::new(Some(done)));
    let finish = move |outcome: Result<Attachment, RpcError>| {
        if let Some(done) = done.borrow_mut().take() {
            done(outcome);
        }
    };
    let on_progress =
        Closure::<dyn FnMut(web_sys::ProgressEvent)>::new(move |event: web_sys::ProgressEvent| {
            progress(event.loaded() as u64);
        });
    xhr.upload()
        .ok()?
        .set_onprogress(Some(on_progress.as_ref().unchecked_ref()));
    let on_load = {
        let (xhr, finish) = (xhr.clone(), finish.clone());
        Closure::<dyn FnMut()>::new(move || {
            let status = xhr.status().unwrap_or(0);
            let text = xhr.response_text().ok().flatten().unwrap_or_default();
            finish(outcome(status, &text));
        })
    };
    xhr.set_onload(Some(on_load.as_ref().unchecked_ref()));
    let on_error = {
        let finish = finish.clone();
        Closure::<dyn FnMut()>::new(move || finish(Err(unreachable())))
    };
    xhr.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    let on_abort = Closure::<dyn FnMut()>::new(move || {
        finish(Err(RpcError::new(
            ErrorCode::Invalid,
            "The upload was canceled.",
        )));
    });
    xhr.set_onabort(Some(on_abort.as_ref().unchecked_ref()));
    // The page keeps them for the life of the request. They are a few bytes each.
    on_progress.forget();
    on_load.forget();
    on_error.forget();
    on_abort.forget();
    xhr.send_with_opt_blob(Some(blob)).ok()?;
    Some(xhr)
}

fn unreachable() -> RpcError {
    RpcError::new(
        ErrorCode::External,
        "The upload did not go through. Check that RustyCrew is running, and that this is a file, not a folder.",
    )
}

/// Reads the answer of the server to an upload.
fn outcome(status: u16, body: &str) -> Result<Attachment, RpcError> {
    if (200..300).contains(&status) {
        return serde_json::from_str(body).map_err(|_| {
            RpcError::new(
                ErrorCode::Internal,
                "The server sent an answer this page does not understand. Reload the page.",
            )
        });
    }
    Err(serde_json::from_str::<RpcError>(body).unwrap_or_else(|_| status_error(status)))
}

fn status_error(status: u16) -> RpcError {
    let (code, message) = match status {
        0 => return unreachable(),
        401 | 403 => (
            ErrorCode::Forbidden,
            "This device may not attach files.".to_owned(),
        ),
        408 => (
            ErrorCode::Invalid,
            "The upload was interrupted. Try again.".to_owned(),
        ),
        413 => (
            ErrorCode::Invalid,
            format!(
                "Files can be up to {}.",
                files::format_size(MAX_ATTACHMENT_BYTES as u64)
            ),
        ),
        429 => (
            ErrorCode::Conflict,
            "Too many attempts. Wait a minute, then try again.".to_owned(),
        ),
        other => (
            ErrorCode::Internal,
            format!("The server answered with error {other}."),
        ),
    };
    RpcError::new(code, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ATTACHMENT: &str = r#"{"id":"att-1","name":"a.txt","mime":"text/plain","size":3}"#;

    #[test]
    fn a_good_answer_is_the_attachment() {
        let attachment = outcome(200, ATTACHMENT).unwrap();
        assert_eq!((attachment.id.as_str(), attachment.size), ("att-1", 3));
        assert!(outcome(201, ATTACHMENT).is_ok());
    }

    #[test]
    fn the_servers_own_words_are_kept() {
        let body = r#"{"code":"invalid","message":"This file is empty."}"#;
        let error = outcome(400, body).unwrap_err();
        assert_eq!(error.message, "This file is empty.");
    }

    #[test]
    fn other_failures_get_a_plain_reading_of_the_status() {
        assert_eq!(
            outcome(413, "<html>too big</html>").unwrap_err().message,
            "Files can be up to 20 MB."
        );
        assert!(outcome(500, "").unwrap_err().message.contains("error 500"));
        assert_eq!(outcome(403, "").unwrap_err().code, ErrorCode::Forbidden);
        // No status at all: the request never got an answer.
        assert_eq!(outcome(0, "").unwrap_err().code, ErrorCode::External);
    }

    #[test]
    fn a_success_that_is_not_json_is_an_error_not_a_panic() {
        assert_eq!(outcome(200, "").unwrap_err().code, ErrorCode::Internal);
        assert_eq!(outcome(200, "{}").unwrap_err().code, ErrorCode::Internal);
        assert_eq!(outcome(299, "x").unwrap_err().code, ErrorCode::Internal);
        assert_eq!(
            outcome(300, ATTACHMENT).unwrap_err().code,
            ErrorCode::Internal
        );
    }
}
