//! An open file: where it is, what can be done with it, and its content.

use super::crumbs::Breadcrumbs;
use super::edit::File;
use super::folders::Folders;
use super::media::MediaView;
use super::source::SourceView;
use super::table::Table;
use super::text::{Preview, preview, size};
use crate::panel::diff::align::compare;
use crate::panel::diff::body::{Hunks, Look};
use crate::panel::diff::model::FileModel;
use crate::panel::lazy::Lazy;
use crate::panel::{Load, copy_path};
use crate::router::encode;
use crate::thread::copy::{CopyButton, download, download_url};
use crate::thread::editor;
use crate::thread::markdown::Markdown;
use crate::ui::{Button, Icon, IconButton, Kind, Size, Spinner};
use leptos::prelude::*;
use rustycrew_i18n::{Text, t};
use rustycrew_proto::{FileContent, FolderRef, media_kind};
use std::sync::Arc;

/// How the content is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Waiting,
    Failed,
    Text {
        truncated: bool,
    },
    Image,
    Binary,
    /// Of a kind that only a newer server knows.
    Unknown,
}

fn shape(content: &Load<FileContent>) -> Shape {
    match content {
        Load::Waiting => Shape::Waiting,
        Load::Failed(_) => Shape::Failed,
        Load::Ready(FileContent::Text { truncated, .. }) => Shape::Text {
            truncated: *truncated,
        },
        Load::Ready(FileContent::Image { .. }) => Shape::Image,
        Load::Ready(FileContent::Binary { .. }) => Shape::Binary,
        Load::Ready(FileContent::Unknown) => Shape::Unknown,
    }
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[component]
pub fn FileView(folders: Folders, path: String, explorer: RwSignal<bool>) -> impl IntoView {
    match media_kind(&path) {
        Some(kind) => view! { <MediaView folders path kind explorer/> }.into_any(),
        None => view! { <TextView folders path explorer/> }.into_any(),
    }
}

/// A file read whole: text to edit, or what the server says it is instead.
#[component]
pub fn TextView(folders: Folders, path: String, explorer: RwSignal<bool>) -> impl IntoView {
    let app = folders.app;
    let file = File::new(folders, path.clone());
    let kind = preview(&path);
    let rendered = RwSignal::new(true);
    let goal = RwSignal::new(None::<u32>);
    let commenting = RwSignal::new(false);
    // Goes where `panel::open` asked. A line can only be shown in the source.
    Effect::new(move || {
        let asked = app.review.file.get();
        let here = asked.filter(|target| {
            file.thread_id.with_value(|id| *id == target.thread_id)
                && file.path.with_value(|path| *path == target.path)
        });
        if let Some(target) = here {
            app.review.file.set(None);
            if target.line.is_some() {
                rendered.set(false);
                goal.set(target.line);
            }
        }
    });
    let shape = Memo::new(move |_| {
        // What was typed shows even when the file is gone.
        if file.typed.get() {
            Shape::Text { truncated: false }
        } else {
            file.content.with(shape)
        }
    });
    let text = Signal::derive(move || file.draft.with(|draft| draft.text.clone()));
    view! {
        <div class="file-view">
            <div class="panel-head">
                <Breadcrumbs folders path=path.clone()/>
                <Actions file shape kind rendered commenting/>
                <IconButton
                    icon=Icon::FolderTree pressed=explorer
                    label=Signal::derive(move || {
                        if explorer.get() { t!("Hide file explorer", "Masquer l’explorateur") } else { t!("Show file explorer", "Afficher l’explorateur") }.to_owned()
                    })
                    on:click=move |_| super::set_explorer(explorer, !explorer.get_untracked())
                />
            </div>
            <div class="file-notes"><Bars file shape/></div>
            <div class="file-main">
                {move || match shape.get() {
                    Shape::Waiting => view! {
                        <div class="panel-note"><Spinner label={t!("Loading file", "Chargement du fichier")}/></div>
                    }.into_any(),
                    Shape::Failed => view! { <Failed file/> }.into_any(),
                    Shape::Unknown => view! {
                        <p class="panel-note">{t!("Update to see this file.", "Mettez à jour pour voir ce fichier.")}</p>
                    }.into_any(),
                    Shape::Binary => {
                        let bytes = file.content.with_untracked(|content| match content {
                            Load::Ready(FileContent::Binary { size }) => *size,
                            _ => 0,
                        });
                        view! {
                            <p class="panel-note">
                                {t!(
                                    format!("This file is not text, or is too large to show ({}).", size(bytes)),
                                    format!("Ce fichier n’est pas du texte, ou est trop grand pour être affiché ({}).", size(bytes))
                                )}
                            </p>
                        }
                        .into_any()
                    }
                    Shape::Image => {
                        let source = move || file.content.with(image).unwrap_or_default();
                        view! { <Picture file source=Signal::derive(source)/> }.into_any()
                    }
                    Shape::Text { truncated } => match kind.filter(|kind| {
                        rendered.get() && !(truncated && *kind == Preview::Svg)
                    }) {
                        // Shown as an image, so that scripts inside it do not run.
                        Some(Preview::Svg) => {
                            let source = move || format!("data:image/svg+xml,{}", encode(&text.get()));
                            view! { <Picture file source=Signal::derive(source)/> }.into_any()
                        }
                        Some(Preview::Table(separator)) => view! { <Table text separator/> }.into_any(),
                        Some(Preview::Markdown) => view! {
                            <div class="files-preview" tabindex="-1">
                                <Markdown text streaming=Signal::derive(|| false)/>
                            </div>
                        }
                        .into_any(),
                        None => view! { <SourceView file goal commenting/> }.into_any(),
                    },
                }}
            </div>
        </div>
    }
}

/// The address of an image inside the page.
fn image(content: &Load<FileContent>) -> Option<String> {
    match content {
        Load::Ready(FileContent::Image { mime, data }) => {
            Some(format!("data:{mime};base64,{data}"))
        }
        _ => None,
    }
}

#[component]
fn Actions(
    file: File,
    shape: Memo<Shape>,
    kind: Option<Preview>,
    rendered: RwSignal<bool>,
    commenting: RwSignal<bool>,
) -> impl IntoView {
    let app = file.app;
    let prefs = app.prefs;
    let is_text = Memo::new(move |_| matches!(shape.get(), Shape::Text { .. }));
    let is_source = Memo::new(move |_| is_text.get() && (kind.is_none() || !rendered.get()));
    let wrap = prefs.memo(|p| p.wrap_code);
    let wrap_label = move || {
        if wrap.get() {
            t!("Disable word wrap", "Désactiver le retour à la ligne")
        } else {
            t!("Enable word wrap", "Activer le retour à la ligne")
        }
    };
    let other = move || match (kind, rendered.get()) {
        (Some(Preview::Markdown), true) => t!("Show markdown source", "Voir le source Markdown"),
        (Some(Preview::Markdown), false) => {
            t!("Show rendered markdown", "Voir le Markdown mis en forme")
        }
        (Some(Preview::Table(_)), false) => t!("Show table", "Voir le tableau"),
        (Some(Preview::Svg), false) => t!("Show image", "Voir l’image"),
        _ => t!("Show source", "Voir le source"),
    };
    let other_icon = move || match (kind, rendered.get()) {
        (_, true) => Icon::CodeXml,
        (Some(Preview::Table(_)), false) => Icon::Table2,
        _ => Icon::Eye,
    };
    let may_comment = Memo::new(move |_| is_source.get() && app.shell.full_access());
    let in_editor = move || {
        let line = None;
        let found = untrack(|| editor::chosen(app));
        if let Some(found) = found {
            let id = file.thread_id.get_value();
            file.path.with_value(|path| {
                editor::open(app, FolderRef::Thread(id), &found, Some(path), line)
            });
        }
    };
    let save_copy = move |_| {
        let done = file.path.with_value(|path| {
            let name = name(path);
            match file.content.with_untracked(image) {
                Some(address) => download_url(name, &address),
                None => file
                    .draft
                    .with_untracked(|draft| download(name, &draft.text)),
            }
        });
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
        <Show when=move || editor::chosen(app).is_some()>
            <IconButton
                icon=Icon::ExternalLink
                label=Signal::derive(move || {
                    let name = editor::chosen(app).map(|editor| editor.name);
                    let name = name.unwrap_or_default();
                    t!(format!("Open in {name}"), format!("Ouvrir dans {name}"))
                })
                on:click=move |_| in_editor()
            />
        </Show>
        <Show when=move || may_comment.get()>
            <IconButton
                icon=Icon::MessageSquarePlus label={t!("Comment on the selected lines", "Commenter les lignes sélectionnées")}
                // Else the selection of the text goes away.
                on:mousedown=|event: web_sys::MouseEvent| event.prevent_default()
                on:click=move |_| commenting.set(true)
            />
        </Show>
        <Show when=move || is_source.get()>
            <IconButton
                icon=Icon::TextWrap pressed=wrap
                label=Signal::derive(move || wrap_label().to_owned())
                on:click=move |_| prefs.update(|p| p.wrap_code = !p.wrap_code)
            />
        </Show>
        <Show when=move || kind.is_some() && is_text.get()>
            <IconButton
                icon=Signal::derive(other_icon) pressed=rendered
                label=Signal::derive(move || other().to_owned())
                on:click=move |_| rendered.update(|on| *on = !*on)
            />
        </Show>
        <Show when=move || is_text.get()>
            <CopyButton
                label={t!("Copy contents", "Copier le contenu")} kind=Kind::Ghost size=Size::Sm
                text=move |()| file.draft.with_untracked(|draft| draft.text.clone())
            />
        </Show>
        <Show when=move || matches!(shape.get(), Shape::Image | Shape::Text { truncated: false })>
            <IconButton icon=Icon::Download label={t!("Save file", "Enregistrer le fichier")} on:click=save_copy/>
        </Show>
    }
}

/// What the user must know about the file before its content.
#[component]
fn Bars(file: File, shape: Memo<Shape>) -> impl IntoView {
    let app = file.app;
    let comparing = RwSignal::new(false);
    let is_gone = move || {
        let conflict = file.conflict;
        conflict.with(|disk| disk.as_ref().is_some_and(|disk| disk.version.is_none()))
    };
    let overwrite = move |_| {
        if let Some(disk) = file.conflict.get_untracked() {
            file.write(disk.version);
        }
    };
    let conflict = move || {
        view! {
            <div class="panel-strip-note file-conflict" role="status">
                <span class="grow">
                    {move || if is_gone() {
                        t!("The file was deleted while you were editing it. Saving creates it again.", "Le fichier a été supprimé pendant que vous le modifiiez. L’enregistrer le recrée.")
                    } else {
                        t!("The file changed on disk while you were editing it. Saving replaces that change.", "Le fichier a changé sur le disque pendant que vous le modifiiez. L’enregistrer remplace ce changement.")
                    }}
                </span>
                <Show when=move || !is_gone()>
                    <Button
                        size=Size::Xs
                        on:click=move |_| comparing.update(|on| *on = !*on)
                    >{move || if comparing.get() { t!("Hide differences", "Masquer les écarts") } else { t!("Compare", "Comparer") }}</Button>
                </Show>
                <Button size=Size::Xs busy=file.saving on:click=overwrite>
                    {move || if is_gone() { t!("Save", "Enregistrer") } else { t!("Save anyway", "Enregistrer quand même") }}
                </Button>
                <Show when=move || !is_gone()>
                    <Button size=Size::Xs on:click=move |_| file.drop_edits()>
                        {t!("Drop my changes", "Abandonner mes modifications")}
                    </Button>
                </Show>
            </div>
            <Show when=move || comparing.get()><Differences file/></Show>
        }
    };
    let has_conflict = Memo::new(move |_| file.conflict.with(Option::is_some));
    view! {
        <Show when=move || shape.get() == Shape::Text { truncated: false } && !app.shell.full_access()>
            <p class="panel-strip-note">
                {t!("Read-only connection. Unsaved edits are kept until write access returns.", "Connexion en lecture seule. Les modifications non enregistrées sont gardées jusqu’au retour de l’accès en écriture.")}
            </p>
        </Show>
        <Show when=move || has_conflict.get()>{conflict()}</Show>
        {move || file.problem.get().map(|message| view! {
            <div class="panel-strip-note" role="alert">
                <span class="grow panel-failure">{t!(format!("Your changes are not saved. {message}"), format!("Vos modifications ne sont pas enregistrées. {message}"))}</span>
                <Button size=Size::Xs busy=file.saving on:click=move |_| file.save()>{t!("Try again", "Réessayer")}</Button>
            </div>
        })}
        <Show when=move || shape.get() == Shape::Text { truncated: true }>
            <p class="panel-strip-note warning">
                {t!("This file is too large to show in full. Only its start is here, to read.", "Ce fichier est trop grand pour être affiché en entier. Seul son début est lisible ici.")}
            </p>
        </Show>
    }
}

/// What the disk has against what was typed.
#[component]
fn Differences(file: File) -> impl IntoView {
    let lazy = Lazy::default();
    let model = Signal::derive(move || {
        let disk = file
            .conflict
            .get()
            .map(|disk| super::text::for_field(&disk.text));
        let compared = file.path.with_value(|path| {
            file.draft
                .with(|draft| compare(path, &disk.unwrap_or_default(), &draft.text))
        });
        Arc::new(FileModel::new(compared))
    });
    let look = Look {
        lazy,
        notes: None,
        find: None,
        on_more: None,
    };
    view! {
        <div class="file-differences" node_ref=lazy.root>
            <p class="files-note">{t!("Removed lines are on disk only, added lines are in your text only.", "Les lignes supprimées ne sont que sur le disque, les lignes ajoutées que dans votre texte.")}</p>
            <Hunks file=model look/>
        </div>
    }
}

#[component]
fn Failed(file: File) -> impl IntoView {
    let message = move || {
        file.content.with(|content| match content {
            Load::Failed(error) => error.message.clone(),
            _ => String::new(),
        })
    };
    view! {
        <div class="panel-note" role="alert">
            <p class="panel-failure">{t!("Unable to load file preview.\n", "Impossible de charger l’aperçu du fichier.\n")}{message}</p>
            <Button size=Size::Xs on:click=move |_| file.refresh()>{t!("Try again", "Réessayer")}</Button>
        </div>
    }
}

#[component]
fn Picture(file: File, source: Signal<String>) -> impl IntoView {
    let dimensions = RwSignal::new(String::new());
    let measure = move |event: web_sys::Event| {
        let image = event_target::<web_sys::HtmlElement>(&event);
        let read = |name: &str| {
            js_sys::Reflect::get(&image, &name.into())
                .ok()
                .and_then(|value| value.as_f64())
                .unwrap_or_default()
        };
        let (width, height) = (read("naturalWidth"), read("naturalHeight"));
        dimensions.set(format!("{width} × {height}"));
    };
    let name = file.path.with_value(|path| name(path).to_owned());
    let on_menu = move |event: web_sys::MouseEvent| {
        let mut entries = vec![file.path.with_value(|path| copy_path(file.app, path))];
        entries.extend(file.thread_id.with_value(|id| {
            file.path
                .with_value(|path| editor::reveal(file.app, id, path))
        }));
        file.app.ui.context_menu(&event, entries);
    };
    view! {
        <figure class="files-image" on:contextmenu=on_menu>
            <img src=source alt=name on:load=measure/>
            <figcaption>{dimensions}</figcaption>
        </figure>
    }
}
