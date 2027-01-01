//! A PDF of the workspace, a page at a time. The server draws the pages, so nothing of the
//! file runs on this device. Styles: `styles/files.css`.

use super::crumbs::Breadcrumbs;
use super::folders::Folders;
use super::media::{is_at_the_machine, name, open_with_system};
use crate::app::App;
use crate::net::content::{self, ObjectUrl};
use crate::net::link::{Content, Running};
use crate::panel::{Latest, Load, workspace_changes};
use crate::ui::{Button, Icon, IconButton, Size, Spinner};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::PdfInfo;
use rustycrew_proto::{MAX_ATTACHMENT_BYTES, PdfPages, ThreadId};

/// Sizes of a page, in percent of the width of the panel.
const ZOOMS: [u32; 6] = [50, 75, 100, 150, 200, 300];
/// Pixels asked for a page at 100 %: sharp on a wide panel of a dense screen.
const WIDTH: u32 = 1200;

/// The size `by` steps from `zoom`, within the sizes there are.
fn zoomed(zoom: u32, by: isize) -> u32 {
    let at = ZOOMS.iter().position(|known| *known == zoom).unwrap_or(2);
    ZOOMS[at.saturating_add_signed(by).min(ZOOMS.len() - 1)]
}

/// The page `by` steps from `page`, of `pages`.
fn turned(page: u32, by: i64, pages: u32) -> u32 {
    let to = (i64::from(page) + by).clamp(1, i64::from(pages.max(1)));
    u32::try_from(to).unwrap_or(1)
}

fn content_of(thread: &ThreadId, path: &str, info: &PdfPages, page: Option<(u32, u32)>) -> Content {
    Content::Pdf {
        thread: thread.clone(),
        path: path.to_owned(),
        modified: info.modified,
        page,
    }
}

#[component]
pub fn PdfView(folders: Folders, path: String, explorer: RwSignal<bool>) -> impl IntoView {
    let app = folders.app;
    let thread = folders.thread_id;
    let path = StoredValue::new(path);
    let info = RwSignal::new(Load::<PdfPages>::Waiting);
    let page = RwSignal::new(1u32);
    let zoom = RwSignal::new(100u32);
    let latest = Latest::new();
    let revision = thread.with_value(|id| workspace_changes(app, id));
    let ask = move || {
        let ticket = latest.next();
        let reply = app.net.call(PdfInfo {
            thread_id: thread.get_value(),
            path: path.get_value(),
        });
        spawn_local(async move {
            let reply = Load::from(reply.await);
            if latest.is(ticket) {
                if let Load::Ready(found) = &reply {
                    page.update(|page| *page = turned(*page, 0, found.pages));
                }
                info.set(reply);
            }
        });
    };
    Effect::new(move || {
        if revision.get() != 0 {
            ask();
        }
    });
    // Only a change of the file loads the page again.
    let found = Memo::new(move |_| info.get());
    let ready = move || match found.get() {
        Load::Ready(info) => Some(info),
        _ => None,
    };
    let pages = move || ready().map_or(0, |info| info.pages);
    let turn = move |by| page.update(|page| *page = turned(*page, by, pages()));
    let save = move |_| {
        let Some(info) = ready() else { return };
        let file = thread
            .with_value(|thread| path.with_value(|path| content_of(thread, path, &info, None)));
        save_file(app, file, info.size, path.with_value(|path| name(path)));
    };
    view! {
        <div class="file-view">
            <div class="panel-head">
                <Breadcrumbs folders path=path.get_value()/>
                <Show when=move || is_at_the_machine(app)>
                    <IconButton
                        icon=Icon::ExternalLink label={t!("Open in system app", "Ouvrir avec l’application système")}
                        on:click=move |_| open_with_system(app, thread, path)
                    />
                </Show>
                <Show when=move || ready().is_some()>
                    <IconButton icon=Icon::Download label={t!("Save file", "Enregistrer le fichier")} on:click=save/>
                </Show>
                <IconButton
                    icon=Icon::FolderTree pressed=explorer
                    label=Signal::derive(move || {
                        if explorer.get() { t!("Hide file explorer", "Masquer l’explorateur") } else { t!("Show file explorer", "Afficher l’explorateur") }
                            .to_owned()
                    })
                    on:click=move |_| super::set_explorer(explorer, !explorer.get_untracked())
                />
            </div>
            <div class="file-notes">
                <Show when=move || ready().is_some()>
                    <div class="files-pdf-bar">
                        <IconButton
                            icon=Icon::ChevronLeft label={t!("Previous page", "Page précédente")}
                            disabled=Signal::derive(move || page.get() <= 1)
                            on:click=move |_| turn(-1)
                        />
                        <span aria-live="polite">
                            {move || {
                                let total = pages();
                                tf!("Page {} of {total}", "Page {} sur {total}", page.get())
                            }}
                        </span>
                        <IconButton
                            icon=Icon::ChevronRight label={t!("Next page", "Page suivante")}
                            disabled=Signal::derive(move || page.get() >= pages())
                            on:click=move |_| turn(1)
                        />
                        <span class="grow"></span>
                        <IconButton
                            icon=Icon::Minus label={t!("Zoom out", "Réduire")}
                            disabled=Signal::derive(move || zoom.get() <= ZOOMS[0])
                            on:click=move |_| zoom.update(|zoom| *zoom = zoomed(*zoom, -1))
                        />
                        <span>{move || tf!("{}%", "{} %", zoom.get())}</span>
                        <IconButton
                            icon=Icon::Plus label={t!("Zoom in", "Agrandir")}
                            disabled=Signal::derive(move || zoom.get() >= ZOOMS[ZOOMS.len() - 1])
                            on:click=move |_| zoom.update(|zoom| *zoom = zoomed(*zoom, 1))
                        />
                    </div>
                </Show>
            </div>
            <div class="file-main">
                {move || match found.get() {
                    Load::Waiting => view! {
                        <div class="panel-note"><Spinner label={t!("Loading file", "Chargement du fichier")}/></div>
                    }.into_any(),
                    Load::Failed(error) => view! {
                        <div class="panel-note" role="alert">
                            <p class="panel-failure">{error.message}</p>
                            <Button size=Size::Xs on:click=move |_| ask()>{common::TRY_AGAIN.get()}</Button>
                        </div>
                    }.into_any(),
                    Load::Ready(info) => view! { <Page app thread path info page zoom/> }.into_any(),
                }}
            </div>
        </div>
    }
}

fn save_file(app: App, file: Content, size: u64, name: String) {
    let refused = move || {
        app.ui.toasts.error(
            t!(
                "The browser refused to save the file.",
                "Le navigateur a refusé d’enregistrer le fichier."
            )
            .to_owned(),
        );
    };
    let link = app.net.link();
    if let Some(address) = link.address(&file) {
        if !content::follow(&address, &name) {
            refused();
        }
    } else if size > MAX_ATTACHMENT_BYTES as u64 {
        app.ui.toasts.error(tf!(
            "This connection carries files up to {} MB.",
            "Cette connexion transporte des fichiers de {} Mo au plus.",
            MAX_ATTACHMENT_BYTES / 1024 / 1024
        ));
    } else {
        spawn_local(async move {
            match link.fetch(&file).await {
                Ok(blob) => {
                    if !content::save_blob(&blob, &name) {
                        refused();
                    }
                }
                Err(error) => app.ui.toasts.error(error.message),
            }
        });
    }
}

/// The picture of the page that `page` names.
#[component]
fn Page(
    app: App,
    thread: StoredValue<ThreadId>,
    path: StoredValue<String>,
    info: PdfPages,
    page: RwSignal<u32>,
    zoom: RwSignal<u32>,
) -> impl IntoView {
    let source = RwSignal::new(None::<String>);
    let problem = RwSignal::new(None::<String>);
    let retries = RwSignal::new(0u32);
    // Holds the bytes on screen where the page has them itself, and the request for them.
    let object = StoredValue::new_local(None::<ObjectUrl>);
    let loading = StoredValue::new_local(None::<Running>);
    let failed = move || {
        t!(
            "This page cannot be shown.",
            "Impossible d’afficher cette page."
        )
        .to_owned()
    };
    // The server draws a wider picture for a larger zoom, up to its limit.
    let width = Memo::new(move |_| WIDTH * zoom.get().max(100) / 100);
    Effect::new(move || {
        let shot = Some((page.get(), width.get()));
        retries.track();
        let content = thread
            .with_value(|thread| path.with_value(|path| content_of(thread, path, &info, shot)));
        problem.set(None);
        let link = app.net.link();
        if let Some(address) = link.address(&content) {
            // A picture that failed is asked for again only under a new address.
            let retry = retries.get_untracked();
            source.set(Some(match retry {
                0 => address,
                retry => format!("{address}&retry={retry}"),
            }));
            return;
        }
        source.set(None);
        // Replacing it stops the request for the page left behind.
        loading.set_value(Some(Running::start(async move {
            match link.fetch(&content).await {
                Ok(blob) => match ObjectUrl::media(&blob) {
                    Some(url) => {
                        source.try_set(Some(url.address().to_owned()));
                        object.try_set_value(Some(url));
                    }
                    None => {
                        problem.try_set(Some(failed()));
                    }
                },
                Err(error) => {
                    problem.try_set(Some(error.message));
                }
            }
        })));
    });
    view! {
        <div class="files-pdf">
            {move || match (problem.get(), source.get()) {
                (Some(message), _) => view! {
                    <div class="panel-note" role="alert">
                        <p class="panel-failure">{message}</p>
                        <Button size=Size::Xs on:click=move |_| retries.update(|n| *n += 1)>
                            {common::TRY_AGAIN.get()}
                        </Button>
                    </div>
                }.into_any(),
                (None, Some(source)) => {
                    let label = tf!("Page {}", "Page {}", page.get_untracked());
                    view! {
                        <img
                            src=source alt=label
                            style:width=move || format!("{}%", zoom.get())
                            on:error=move |_| problem.set(Some(failed()))
                        />
                    }.into_any()
                }
                (None, None) => view! {
                    <div class="panel-note"><Spinner label={t!("Loading file", "Chargement du fichier")}/></div>
                }.into_any(),
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_and_zoom_stay_within_bounds() {
        assert_eq!(turned(1, -1, 3), 1);
        assert_eq!(turned(3, 1, 3), 3);
        assert_eq!(turned(2, 1, 3), 3);
        // The file became shorter, or has nothing.
        assert_eq!(turned(9, 0, 2), 2);
        assert_eq!(turned(1, 1, 0), 1);
        assert_eq!(turned(u32::MAX, 1, u32::MAX), u32::MAX);
        assert_eq!(zoomed(50, -1), 50);
        assert_eq!(zoomed(100, 1), 150);
        assert_eq!(zoomed(300, 1), 300);
        assert_eq!(zoomed(7, 0), 100);
    }
}
