//! A picture of the workspace named by `![text](path)`, shown in the reply. Pictures of a site
//! are never loaded: they stay links, so that reading a reply tells nobody. Styles:
//! `styles/prose.css`.

use super::chip::file_chip;
use super::files::Found;
use super::links::{FileRef, file_ref, safe_url};
use crate::app::use_app;
use crate::net::content::ObjectUrl;
use crate::net::link::{Content, Running};
use crate::panel::Latest;
use crate::thread::images::{Picture, Pictures};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::tf;
use rustycrew_proto::rpc::FileMedia;
use rustycrew_proto::{MAX_ATTACHMENT_BYTES, MediaKind, ThreadId, media_kind};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// The picture of the workspace at `root` that the address of an image names. An address of a
/// site, of inlined bytes or of a file elsewhere is none.
pub fn local_picture(url: &str, root: &str) -> Option<FileRef> {
    if safe_url(url).is_some() {
        return None;
    }
    let path = crate::router::decode(url.strip_prefix("file://").unwrap_or(url));
    // A name in prose ends at a space, an address of an image does not: read it with the
    // spaces filled, then take them back.
    let filled = |text: &str| text.replace(' ', "_");
    let mut file = file_ref(&filled(&path), &filled(root))?;
    if path.contains(' ') {
        let slashed = path.replace('\\', "/");
        let at = filled(&slashed).rfind(&file.path)?;
        file.path = slashed.get(at..at + file.path.len())?.to_owned();
    }
    (media_kind(&file.path) == Some(MediaKind::Image)).then_some(file)
}

/// A picture that was loaded, so that a reply that is still written does not load it again.
#[derive(Clone)]
struct Loaded {
    modified: u64,
    address: String,
    /// Keeps the bytes of `address`, where the page holds them itself.
    _object: Option<Rc<ObjectUrl>>,
}

thread_local! {
    /// Of the last thread that showed one.
    static LOADED: RefCell<(Option<ThreadId>, BTreeMap<String, Loaded>)> = RefCell::default();
}

fn known(thread: &ThreadId, path: &str) -> Option<Loaded> {
    LOADED.with_borrow(|(of, all)| {
        (of.as_ref() == Some(thread))
            .then(|| all.get(path).cloned())
            .flatten()
    })
}

fn keep(thread: &ThreadId, path: String, loaded: Loaded) {
    LOADED.with_borrow_mut(|(of, all)| {
        if of.as_ref() != Some(thread) {
            *of = Some(thread.clone());
            all.clear();
        }
        all.insert(path, loaded);
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Loading,
    Shown,
    /// Not there, not a picture, or too large: its name is shown instead.
    Refused,
}

#[component]
pub fn ReplyPicture(
    thread: ThreadId,
    root: String,
    /// Where the server found the file.
    found: ArcRwSignal<Found>,
    written: FileRef,
    alt: String,
) -> impl IntoView {
    let app = use_app();
    let name = if alt.is_empty() {
        written.path.clone()
    } else {
        alt
    };
    let first = known(&thread, &written.path);
    let state = RwSignal::new(if first.is_some() {
        State::Shown
    } else {
        State::Loading
    });
    let address = RwSignal::new(first.as_ref().map(|loaded| loaded.address.clone()));
    // Holds the bytes on screen, and the request for them.
    let held = StoredValue::new_local(first);
    let loading = StoredValue::new_local(None::<Running>);
    let path = RwSignal::new(written.path.clone());
    let latest = Latest::new();
    let id = StoredValue::new(thread.clone());
    Effect::new(move || {
        let Found::At(at) = found.get() else {
            state.set(State::Refused);
            return;
        };
        path.set(at.clone());
        let ticket = latest.next();
        let reply = app.net.call(FileMedia {
            thread_id: id.get_value(),
            path: at.clone(),
        });
        spawn_local(async move {
            let reply = reply.await;
            if !latest.is(ticket) {
                return;
            }
            let info = reply.ok().filter(|info| {
                info.mime
                    .as_deref()
                    .is_some_and(|mime| mime.starts_with("image/"))
            });
            let Some(info) = info else {
                state.try_set(State::Refused);
                return;
            };
            let Some(thread) = id.try_get_value() else {
                return;
            };
            let same = |loaded: &Loaded| loaded.modified == info.modified;
            if let Some(loaded) = known(&thread, &at).filter(same) {
                address.try_set(Some(loaded.address.clone()));
                held.try_set_value(Some(loaded));
                state.try_set(State::Shown);
                return;
            }
            let content = Content::Media {
                thread: thread.clone(),
                path: at.clone(),
                modified: info.modified,
            };
            let show = move |loaded: Loaded| {
                keep(&thread, at, loaded.clone());
                address.try_set(Some(loaded.address.clone()));
                held.try_set_value(Some(loaded));
                state.try_set(State::Shown);
            };
            let link = app.net.link();
            if let Some(address) = link.address(&content) {
                show(Loaded {
                    modified: info.modified,
                    address,
                    _object: None,
                });
            } else if info.size > MAX_ATTACHMENT_BYTES as u64 {
                state.try_set(State::Refused);
            } else {
                loading.try_set_value(Some(Running::start(async move {
                    let object = match link.fetch(&content).await {
                        Ok(blob) => ObjectUrl::media(&blob),
                        Err(_) => None,
                    };
                    match object {
                        Some(object) => show(Loaded {
                            modified: info.modified,
                            address: object.address().to_owned(),
                            _object: Some(Rc::new(object)),
                        }),
                        None => {
                            state.try_set(State::Refused);
                        }
                    }
                })));
            }
        });
    });
    let shown = Memo::new(move |_| state.get());
    let line = written.line;
    move || match shown.get() {
        State::Shown => {
            let picture = Picture {
                url: address.into(),
                name: name.clone(),
            };
            view! { <Pictures pictures=vec![picture]/> }.into_any()
        }
        State::Refused => {
            let file = FileRef {
                path: path.get(),
                line,
            };
            file_chip(Some(name.clone()), file, thread.clone(), root.clone()).into_any()
        }
        State::Loading => {
            let label = tf!(
                "Loading {name}",
                "Chargement de {name}",
                name = name.clone()
            );
            view! { <span class="prose-picture-wait" role="status">{label}</span> }.into_any()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "/home/ada/ledger";

    #[test]
    fn a_folder_with_spaces_keeps_them() {
        let root = "/home/ada/my ledger";
        let url = "/home/ada/my%20ledger/a%20b/c.png";
        let found = local_picture(url, root).map(|file| file.path);
        assert_eq!(found.as_deref(), Some("a b/c.png"));
    }

    #[test]
    fn only_pictures_of_the_workspace_are_shown() {
        for (url, path) in [
            ("shot.png", "shot.png"),
            ("./out/%C3%A9%20a.JPG", "out/é a.JPG"),
            ("/home/ada/ledger/docs/a.webp", "docs/a.webp"),
            ("file:///home/ada/ledger/a.gif", "a.gif"),
            ("Screen Shot 2.png", "Screen Shot 2.png"),
        ] {
            let found = local_picture(url, ROOT).map(|file| file.path);
            assert_eq!(found.as_deref(), Some(path), "{url}");
        }
        for url in [
            "",
            "https://a.b/tracker.png",
            "HTTP://a.b/x.png",
            "//a.b/x.png",
            r"\\host\share\x.png",
            "data:image/png;base64,AAAA",
            "javascript:x.png",
            "/etc/a.png",
            "../a.png",
            "%2E%2E/a.png",
            "/home/ada/ledger2/a.png",
            "a.svg",
            "a.html",
            "a.rs",
        ] {
            assert_eq!(local_picture(url, ROOT), None, "{url}");
        }
    }
}
