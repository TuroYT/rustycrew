//! A picture, video or sound of the workspace.
//!
//! A machine reached directly serves it from an address that the player reads in parts, with
//! the cookie of this page. The other ways carry only whole files, so those are loaded first
//! and only up to the size of an attachment.

use super::crumbs::Breadcrumbs;
use super::folders::Folders;
use super::text::size;
use super::view::TextView;
use crate::app::App;
use crate::net::content::{self, ObjectUrl};
use crate::net::link::{Content, Running};
use crate::panel::{Latest, Load, copy_path, workspace_changes};
use crate::thread::editor;
use crate::ui::{Button, Dialog, Icon, IconButton, Size, Spinner};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{Text, t, text, tf};
use rustycrew_proto::rpc::{EditorOpen, FileMedia};
use rustycrew_proto::{FolderRef, MAX_ATTACHMENT_BYTES, MediaInfo, MediaKind, ThreadId};
use wasm_bindgen::JsCast;
use web_sys::{Blob, HtmlVideoElement};

/// The server's name for the system's own program for a file.
const SYSTEM: &str = "system";
const UNSUPPORTED: Text = text!(
    "This file cannot be shown here: the format may not be supported on this device.",
    "Impossible d’afficher ce fichier ici : son format n’est peut-être pas pris en charge sur cet appareil."
);

#[component]
pub fn MediaView(
    folders: Folders,
    path: String,
    kind: MediaKind,
    explorer: RwSignal<bool>,
) -> impl IntoView {
    let app = folders.app;
    let thread = folders.thread_id;
    let path = StoredValue::new(path);
    let info = RwSignal::new(Load::<MediaInfo>::Waiting);
    let latest = Latest::new();
    let revision = thread.with_value(|id| workspace_changes(app, id));
    Effect::new(move || {
        if revision.get() == 0 {
            return;
        }
        let ticket = latest.next();
        let reply = app.net.call(FileMedia {
            thread_id: thread.get_value(),
            path: path.get_value(),
        });
        spawn_local(async move {
            let reply = Load::from(reply.await);
            if latest.is(ticket) {
                info.set(reply);
            }
        });
    });
    // Only a change of the file rebuilds the player, which would else start over.
    let found = Memo::new(move |_| info.get());
    // A file that is not what its name says, or a server too old to tell, is shown as before.
    let plain = Memo::new(move |_| match found.get() {
        Load::Waiting => false,
        Load::Failed(_) => true,
        Load::Ready(info) => info.mime.is_none(),
    });
    // The bytes on this page, to save them where there is no address to save from.
    let held = RwSignal::new_local(None::<Blob>);
    view! {
        {move || if plain.get() {
            view! { <TextView folders path=path.get_value() explorer/> }.into_any()
        } else {
            view! {
                <div class="file-view">
                    <div class="panel-head">
                        <Breadcrumbs folders path=path.get_value()/>
                        <Actions app thread path found held/>
                        <IconButton
                            icon=Icon::FolderTree pressed=explorer
                            label=Signal::derive(move || {
                                if explorer.get() { t!("Hide file explorer", "Masquer l’explorateur") } else { t!("Show file explorer", "Afficher l’explorateur") }
                                    .to_owned()
                            })
                            on:click=move |_| super::set_explorer(explorer, !explorer.get_untracked())
                        />
                    </div>
                    <div class="file-notes"></div>
                    <div class="file-main">
                        {move || match found.get() {
                            Load::Ready(info) => view! {
                                <Player app thread path kind info held/>
                            }.into_any(),
                            _ => view! {
                                <div class="panel-note"><Spinner label={t!("Loading file", "Chargement du fichier")}/></div>
                            }.into_any(),
                        }}
                    </div>
                </div>
            }.into_any()
        }}
    }
}

pub(super) fn name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

fn content_of(thread: &ThreadId, path: &str, info: &MediaInfo) -> Content {
    Content::Media {
        thread: thread.clone(),
        path: path.to_owned(),
        modified: info.modified,
    }
}

/// Whether the server's machine is this one, with a way to hand files to the system.
pub(super) fn is_at_the_machine(app: App) -> bool {
    editor::editors(app)
        .with(|editors| editors.iter().any(|found| found.id == editor::FILE_MANAGER))
}

pub(super) fn open_with_system(app: App, thread: StoredValue<ThreadId>, path: StoredValue<String>) {
    app.run(EditorOpen {
        folder: FolderRef::Thread(thread.get_value()),
        editor: SYSTEM.to_owned(),
        path: Some(path.get_value()),
        line: None,
    });
}

#[component]
fn Actions(
    app: App,
    thread: StoredValue<ThreadId>,
    path: StoredValue<String>,
    found: Memo<Load<MediaInfo>>,
    held: RwSignal<Option<Blob>, LocalStorage>,
) -> impl IntoView {
    let address = move || match found.get() {
        Load::Ready(info) => app.net.link().address(
            &thread.with_value(|thread| path.with_value(|path| content_of(thread, path, &info))),
        ),
        _ => None,
    };
    let can_save = move || address().is_some() || held.with(Option::is_some);
    let save = move |_| {
        let name = path.with_value(|path| name(path));
        let done = match address() {
            Some(address) => content::follow(&format!("{address}&download=1"), &name),
            None => held
                .get_untracked()
                .is_some_and(|blob| content::save_blob(&blob, &name)),
        };
        if !done {
            app.ui.toasts.error(
                t!(
                    "The browser refused to save the file.",
                    "Le navigateur a refusé d’enregistrer le fichier."
                )
                .to_owned(),
            );
        }
    };
    view! {
        <Show when=move || is_at_the_machine(app)>
            <IconButton
                icon=Icon::ExternalLink label={t!("Open in system app", "Ouvrir avec l’application système")}
                on:click=move |_| open_with_system(app, thread, path)
            />
        </Show>
        <Show when=can_save>
            <IconButton icon=Icon::Download label={t!("Save file", "Enregistrer le fichier")} on:click=save/>
        </Show>
    }
}

/// Gives a media element its `source`, or says why there is none. `held` gets the bytes
/// when the page has to hold them. To be called where the element lives: the request stops
/// and the address is freed with it.
pub fn load_media(
    app: App,
    content: Content,
    length: u64,
    source: RwSignal<Option<String>>,
    problem: RwSignal<Option<String>>,
    unsupported: RwSignal<bool>,
    held: impl FnOnce(Blob) + 'static,
) {
    let link = app.net.link();
    if let Some(address) = link.address(&content) {
        source.set(Some(address));
    } else if length > MAX_ATTACHMENT_BYTES as u64 {
        problem.set(Some(tf!("This file ({}) is too large to show through this connection, which carries up to {} MB.", "Ce fichier ({}) est trop grand pour être affiché par cette connexion, limitée à {} Mo.", size(length), MAX_ATTACHMENT_BYTES / 1024 / 1024)));
    } else {
        let object = StoredValue::new_local(None::<ObjectUrl>);
        let loading = Running::start(async move {
            match link.fetch(&content).await {
                Ok(blob) => match ObjectUrl::media(&blob) {
                    Some(url) => {
                        source.set(Some(url.address().to_owned()));
                        object.set_value(Some(url));
                        held(blob);
                    }
                    None => unsupported.set(true),
                },
                Err(error) => problem.set(Some(error.message)),
            }
        });
        StoredValue::new_local(loading);
    }
}

#[component]
fn Player(
    app: App,
    thread: StoredValue<ThreadId>,
    path: StoredValue<String>,
    kind: MediaKind,
    info: MediaInfo,
    held: RwSignal<Option<Blob>, LocalStorage>,
) -> impl IntoView {
    let content =
        thread.with_value(|thread| path.with_value(|path| content_of(thread, path, &info)));
    let source = RwSignal::new(None::<String>);
    let problem = RwSignal::new(None::<String>);
    let unsupported = RwSignal::new(false);
    held.set(None);
    load_media(
        app,
        content,
        info.size,
        source,
        problem,
        unsupported,
        move |blob| held.set(Some(blob)),
    );
    let shown = name(&path.get_value());
    let failed = move || unsupported.set(true);
    let element = move |source: String| match kind {
        MediaKind::Image => view! {
            <Picture app thread path source failed=Callback::new(move |()| failed())/>
        }
        .into_any(),
        MediaKind::Video => view! {
            <video
                class="files-video" controls=true playsinline=true preload="metadata"
                aria-label=shown.clone() src=source
                on:error=move |_| failed()
                // Sound without a picture: its decoder is missing, and nothing else says so.
                on:loadedmetadata=move |event| {
                    let video = event
                        .target()
                        .and_then(|target| target.dyn_into::<HtmlVideoElement>().ok());
                    if video.is_some_and(|video| video.video_width() == 0) {
                        failed();
                    }
                }
            ></video>
        }
        .into_any(),
        MediaKind::Audio => view! {
            <audio
                class="files-audio" controls=true preload="metadata"
                aria-label=shown.clone() src=source on:error=move |_| failed()
            ></audio>
        }
        .into_any(),
    };
    view! {
        <div class="files-media">
            {move || match (problem.get(), source.get()) {
                (Some(message), _) => view! { <p class="panel-note" role="alert">{message}</p> }
                    .into_any(),
                (None, Some(source)) => element(source),
                (None, None) if unsupported.get() => ().into_any(),
                (None, None) => view! {
                    <div class="panel-note"><Spinner label={t!("Loading file", "Chargement du fichier")}/></div>
                }.into_any(),
            }}
            <Show when=move || unsupported.get()>
                <div class="files-unsupported" role="alert">
                    <p>{UNSUPPORTED.get()}</p>
                    <Show when=move || is_at_the_machine(app)>
                        <Button size=Size::Sm on:click=move |_| open_with_system(app, thread, path)>
                            {t!("Open in system app", "Ouvrir avec l’application système")}
                        </Button>
                    </Show>
                </div>
            </Show>
        </div>
    }
}

#[component]
fn Picture(
    app: App,
    thread: StoredValue<ThreadId>,
    path: StoredValue<String>,
    source: String,
    failed: Callback<()>,
) -> impl IntoView {
    let dimensions = RwSignal::new(String::new());
    let large = RwSignal::new(false);
    let shown = path.with_value(|path| name(path));
    let source = StoredValue::new(source);
    let measure = move |event: web_sys::Event| {
        let image = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::HtmlImageElement>().ok());
        if let Some(image) = image {
            dimensions.set(format!(
                "{} × {}",
                image.natural_width(),
                image.natural_height()
            ));
        }
    };
    let on_menu = move |event: web_sys::MouseEvent| {
        let mut entries = vec![path.with_value(|path| copy_path(app, path))];
        entries
            .extend(thread.with_value(|id| path.with_value(|path| editor::reveal(app, id, path))));
        app.ui.context_menu(&event, entries);
    };
    let alt = shown.clone();
    view! {
        <figure class="files-image" on:contextmenu=on_menu>
            <button
                type="button" class="files-enlarge" aria-label={t!("Enlarge image", "Agrandir l’image")}
                on:click=move |_| large.set(true)
            >
                <img
                    src=source.get_value() alt=alt
                    on:load=measure on:error=move |_| failed.run(())
                />
            </button>
            <figcaption>{dimensions}</figcaption>
        </figure>
        <Show when=move || large.get()>
            <Dialog title=shown.clone() size="large" on_close=move |()| large.set(false)>
                <img class="files-enlarged" src=source.get_value() alt=""/>
            </Dialog>
        </Show>
    }
}
