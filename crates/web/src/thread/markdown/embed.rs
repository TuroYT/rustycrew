//! Pictures, videos and sounds of the workspace that a message names, shown in it.
//!
//! Only files of the thread's workspace are loaded, through the same address as the Files
//! tab. A picture elsewhere on the web stays a link: the page loads none by itself.

use super::ast::{Inline, plain};
use super::links::{FileRef, safe_url, shown_path};
use super::{Place, chip::file_chip, files};
use crate::app::{App, use_app};
use crate::net::link::Content;
use crate::panel::files::load_media;
use crate::ui::{Dialog, Glyph, Icon, Spinner};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{t, tf};
use rustycrew_proto::rpc::FileMedia;
use rustycrew_proto::{MAX_ATTACHMENT_BYTES, MediaKind, ThreadId, media_kind};

/// A file a message asks to show.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Named {
    /// As written: an image's text, a link's text or the path.
    label: String,
    path: String,
    /// Written as an image, so a reason is given when it cannot be shown.
    asked: bool,
}

/// An image of Markdown. `None` leaves it to be a link.
pub(super) fn image(url: &str, children: &[Inline], place: Place) -> Option<AnyView> {
    if place.growing || safe_url(url).is_some() {
        return None;
    }
    let path = local(url);
    if !place.media && !place.with_root(|root| is_picture(&path, root))? {
        return None;
    }
    let label = match plain(children) {
        text if text.is_empty() => path.clone(),
        text => text,
    };
    match place.with_root(|root| shown_path(&path, root))? {
        Some(path) => Some(embed(
            Named {
                label,
                path,
                asked: true,
            },
            place,
        )),
        None => Some(note(tf!(
            "{label}: not shown, only files of the project folder can be.",
            "{label} : non affiché, seuls les fichiers du dossier du projet peuvent l’être."
        ))),
    }
}

/// A paragraph that holds nothing but paths of media, one per line, shows them.
pub(super) fn alone(children: &[Inline], place: Place) -> Option<AnyView> {
    if !place.media || place.growing {
        return None;
    }
    let found = place.with_root(|root| paths(children, root))??;
    let shown = found.into_iter().map(|named| embed(named, place));
    Some(shown.collect_view().into_any())
}

/// Whether a path names a picture of the workspace.
fn is_picture(path: &str, root: &str) -> bool {
    shown_path(path, root).is_some_and(|path| media_kind(&path) == Some(MediaKind::Image))
}

/// The address of a link or image as the path it names.
fn local(url: &str) -> String {
    crate::router::decode(url.strip_prefix("file://").unwrap_or(url))
}

/// The media named by text that is nothing else, or `None`.
fn paths(children: &[Inline], root: &str) -> Option<Vec<Named>> {
    let mut lines: Vec<Vec<&Inline>> = vec![Vec::new()];
    let mut texts = Vec::new();
    for inline in children {
        match inline {
            Inline::Break => lines.push(Vec::new()),
            Inline::Text(text) => {
                for (at, part) in text.split('\n').enumerate() {
                    if at > 0 {
                        lines.push(Vec::new());
                    }
                    if !part.trim().is_empty() {
                        texts.push((lines.len() - 1, part.trim()));
                    }
                }
            }
            other => {
                if let Some(line) = lines.last_mut() {
                    line.push(other);
                }
            }
        }
    }
    let mut found = Vec::new();
    for (at, others) in lines.iter().enumerate() {
        let mut text = texts.iter().filter(|(line, _)| *line == at);
        let named = match (text.next(), others.as_slice()) {
            (None, []) => continue,
            // A sentence that ends in a file name has spaces: it stays a sentence.
            (Some((_, text)), []) if !text.contains(char::is_whitespace) => {
                media(text, text, false, root)?
            }
            (None, [Inline::Code(code)]) => media(code, code, false, root)?,
            (None, [Inline::Link { url, children }]) if safe_url(url).is_none() => {
                media(&plain(children), &local(url), false, root)?
            }
            (None, [Inline::Image { url, children }]) if safe_url(url).is_none() => {
                media(&plain(children), &local(url), true, root)?
            }
            _ => return None,
        };
        if text.next().is_some() {
            return None;
        }
        found.push(named);
    }
    (!found.is_empty()).then_some(found)
}

fn media(label: &str, path: &str, asked: bool, root: &str) -> Option<Named> {
    let path = shown_path(path, root)?;
    media_kind(&path)?;
    let label = if label.is_empty() { &path } else { label };
    Some(Named {
        label: label.to_owned(),
        path,
        asked,
    })
}

fn note(text: String) -> AnyView {
    view! { <span class="embed-note"><Glyph icon=Icon::Image/><span>{text}</span></span> }
        .into_any()
}

fn embed(named: Named, place: Place) -> AnyView {
    let Some((thread, root)) = place.thread.get_value() else {
        return named.label.into_any();
    };
    let app = use_app();
    let found = files::find(app, &thread, &named.path);
    let shown = move || match found.get() {
        files::Found::Missing if named.asked => {
            let label = &named.label;
            note(tf!(
                "{label}: file not found.",
                "{label} : fichier introuvable."
            ))
        }
        files::Found::Missing => named.label.clone().into_any(),
        files::Found::At(path) => view! {
            <Embedded
                app thread=thread.clone() root=root.clone() path label=named.label.clone()
            />
        }
        .into_any(),
    };
    shown.into_any()
}

#[component]
fn Embedded(
    app: App,
    thread: ThreadId,
    root: String,
    path: String,
    label: String,
) -> impl IntoView {
    let kind = media_kind(&path);
    let source = RwSignal::new(None::<String>);
    let problem = RwSignal::new(None::<String>);
    let unsupported = RwSignal::new(false);
    let large = RwSignal::new(false);
    let unshown = move || {
        t!(
            "This file cannot be shown here.",
            "Impossible d’afficher ce fichier ici."
        )
        .to_owned()
    };
    if kind.is_none() {
        problem.set(Some(unshown()));
    } else {
        let reply = app.net.call(FileMedia {
            thread_id: thread.clone(),
            path: path.clone(),
        });
        let (thread, path) = (thread.clone(), path.clone());
        let owner = Owner::current();
        spawn_local(async move {
            let reply = reply.await;
            // The message may have left the screen meanwhile.
            let Some(owner) = owner.filter(|_| !problem.is_disposed()) else {
                return;
            };
            owner.with(|| match reply {
                Err(error) => problem.set(Some(error.message)),
                Ok(info) if info.mime.is_none() => problem.set(Some(unshown())),
                // A picture is held whole, unlike a video or a sound.
                Ok(info)
                    if kind == Some(MediaKind::Image)
                        && info.size > MAX_ATTACHMENT_BYTES as u64 =>
                {
                    problem.set(Some(tf!(
                        "Too large to show here: pictures up to {} MB are.",
                        "Trop volumineux pour être affiché ici : les images le sont jusqu’à {} Mo.",
                        MAX_ATTACHMENT_BYTES / 1024 / 1024
                    )));
                }
                Ok(info) => {
                    let content = Content::Media {
                        thread,
                        path,
                        modified: info.modified,
                    };
                    load_media(
                        app,
                        content,
                        info.size,
                        source,
                        problem,
                        unsupported,
                        |_| {},
                    );
                }
            });
        });
    }
    let chip = StoredValue::new((path, thread, root));
    let label = StoredValue::new(label);
    let fallback = move |message: String| {
        let (path, thread, root) = chip.get_value();
        view! {
            <span class="embed-failed">
                {file_chip(None, FileRef { path, line: None }, thread, root)}
                <span class="embed-note">{message}</span>
            </span>
        }
    };
    let element = move |source: String| {
        let failed = move || unsupported.set(true);
        let name = label.get_value();
        match kind {
            Some(MediaKind::Video) => view! {
                <video
                    class="embed-video" controls=true playsinline=true preload="metadata"
                    aria-label=name src=source on:error=move |_| failed()
                ></video>
            }
            .into_any(),
            Some(MediaKind::Audio) => view! {
                <audio
                    class="embed-audio" controls=true preload="metadata"
                    aria-label=name src=source on:error=move |_| failed()
                ></audio>
            }
            .into_any(),
            _ => {
                let enlarge = tf!("Enlarge {name}", "Agrandir {name}");
                let shown = StoredValue::new(source.clone());
                view! {
                    <button
                        type="button" class="embed-image" aria-label=enlarge
                        on:click=move |_| large.set(true)
                    >
                        <img src=source alt=name on:error=move |_| failed()/>
                    </button>
                    <Show when=move || large.get()>
                        <Dialog
                            title=label.get_value() size="large"
                            on_close=move |()| large.set(false)
                        >
                            <img class="embed-large" src=shown.get_value() alt=label.get_value()/>
                        </Dialog>
                    </Show>
                }
                .into_any()
            }
        }
    };
    view! {
        <span class="embed">
            {move || match (problem.get(), source.get()) {
                (Some(message), _) => fallback(message).into_any(),
                _ if unsupported.get() => fallback(unshown()).into_any(),
                (None, Some(source)) => element(source),
                (None, None) => view! {
                    <span class="embed-loading">
                        <Spinner label={t!("Loading file", "Chargement du fichier")}/>
                    </span>
                }.into_any(),
            }}
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::super::ast::{Block, References, parse};
    use super::*;

    fn found(source: &str) -> Option<Vec<(String, bool)>> {
        let blocks = parse(source, &References::new());
        let [Block::Paragraph(children)] = blocks.as_slice() else {
            panic!("one paragraph: {source}");
        };
        let found = paths(children, "/work")?;
        Some(found.into_iter().map(|n| (n.path, n.asked)).collect())
    }

    #[test]
    fn a_paragraph_of_paths_shows_them() {
        let one = |path: &str, asked| Some(vec![(path.to_owned(), asked)]);
        assert_eq!(found("out/é.png"), one("out/é.png", false));
        assert_eq!(found("/work/shot.PNG"), one("shot.PNG", false));
        assert_eq!(found("`out/a b.mp4`"), one("out/a b.mp4", false));
        assert_eq!(found("[the sound](a.ogg)"), one("a.ogg", false));
        assert_eq!(found("![x](<a b.webp>)"), one("a b.webp", true));
        assert_eq!(found("![](file:///work/a%20b.gif)"), one("a b.gif", true));
        let named = "Capture d’écran.png";
        assert_eq!(found(&format!("![](<{named}>)")), one(named, true));
        assert_eq!(found("a.png\n`b.jpg`").map(|all| all.len()), Some(2));
    }

    #[test]
    fn only_pictures_of_the_workspace_are_inserted_everywhere() {
        let shown =
            |url: &str| safe_url(url).is_none() && is_picture(&local(url), "/home/ada/my ledger");
        for url in [
            "shot.png",
            "./out/%C3%A9%20a.JPG",
            "/home/ada/my%20ledger/a%20b/c.png",
            "file:///home/ada/my%20ledger/a.gif",
            "Screen Shot 2.png",
        ] {
            assert!(shown(url), "{url}");
        }
        for url in [
            "",
            "https://a.b/tracker.png",
            "HTTP://a.b/x.png",
            "//a.b/x.png",
            "data:image/png;base64,AAAA",
            "javascript:x.png",
            "/etc/a.png",
            "../a.png",
            "%2E%2E/a.png",
            "/home/ada/my ledger2/a.png",
            "a.svg",
            "a.html",
            "a.mp4",
        ] {
            assert!(!shown(url), "{url}");
        }
    }

    #[test]
    fn anything_else_stays_text() {
        for source in [
            "Look at shot.png",
            "See `shot.png`",
            "`a.png` `b.png`",
            "a.png\nand more words",
            "`src/main.rs`",
            "`shot.png:12`",
            "`../a.png`",
            "`out//a.png`",
            "![x](data:image/png;base64,AAAA.png)",
            "`/etc/a.png`",
            "![x](https://example.com/a.png)",
            "[x](https://example.com/a.png)",
            "**a.png**",
        ] {
            assert_eq!(found(source), None, "{source}");
        }
    }
}
