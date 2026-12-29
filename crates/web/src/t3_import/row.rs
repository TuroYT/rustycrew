//! The row of the settings.

use crate::app::use_app;
use crate::sessions::short_path;
use crate::settings::controls::{Row, locked};
use crate::settings::index;
use crate::ui::{Button, InlineButton, Overlay, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::ImportSource;
use rustycrew_proto::rpc::ImportFind;

#[derive(Clone, Debug, PartialEq)]
enum Found {
    Looking,
    /// The files are on the computer of the server, and this is another one.
    Elsewhere,
    At(String),
    Nowhere,
    Failed(String),
}

impl From<ImportSource> for Found {
    fn from(source: ImportSource) -> Self {
        match source {
            ImportSource { here: false, .. } => Self::Elsewhere,
            ImportSource { folder, .. } => folder.map_or(Self::Nowhere, Self::At),
        }
    }
}

/// Where T3 Code is, and the way to the preview.
#[component]
pub fn ImportRow() -> impl IntoView {
    let app = use_app();
    let locked = locked();
    let found = RwSignal::new(Found::Looking);
    let typed = RwSignal::new(String::new());
    let find = move || {
        found.set(Found::Looking);
        let reply = app.net.call(ImportFind {});
        spawn_local(async move {
            let next = match reply.await {
                Ok(source) => source.into(),
                Err(error) => Found::Failed(error.message),
            };
            let _ = found.try_set(next);
        });
    };
    // Once the server said who this device is.
    Effect::new(move |asked: Option<bool>| {
        let known = app.shell.server.with(Option::is_some);
        if known && !locked.get() && asked != Some(true) {
            find();
            return true;
        }
        asked == Some(true)
    });
    let open = move |folder| app.ui.show(Overlay::ImportT3(folder));
    let look_there = move || {
        let folder = typed.with_untracked(|folder| folder.trim().to_owned());
        if !folder.is_empty() {
            open(Some(folder));
        }
    };
    let note = move || {
        match found.get() {
        _ if locked.get() => t!(
            "Only a device with full access can import.",
            "Seul un appareil avec accès complet peut importer."
        )
        .into_any(),
        Found::Looking => t!("Looking for T3 Code…", "Recherche de T3 Code…").into_any(),
        Found::Elsewhere => {
            t!(
                "Open RustyCrew on the computer it runs on to import: only that computer may read those files.",
                "Pour importer, ouvrez RustyCrew sur l’ordinateur où il tourne : lui seul peut lire ces fichiers."
            )
            .into_any()
        }
        Found::At(folder) => {
            let home = app.shell.server.with(|server| {
                server.as_ref().map(|server| server.home.clone()).unwrap_or_default()
            });
            view! { {t!("Found in ", "Trouvé dans ")}<code dir="ltr">{short_path(&folder, &home)}</code> }.into_any()
        }
        Found::Nowhere => {
            t!(
                "T3 Code was not found in its usual folder. If its data is elsewhere, give the folder.",
                "T3 Code n’est pas dans son dossier habituel. Si ses données sont ailleurs, indiquez le dossier."
            )
            .into_any()
        }
        Found::Failed(why) => view! {
            {t!(
                format!("Could not look for T3 Code. {why} "),
                format!("Impossible de chercher T3 Code. {why} ")
            )}
            <InlineButton on:click=move |_| find()>{t!("Retry", "Réessayer")}</InlineButton>
        }
        .into_any(),
    }
    };
    let nowhere = Memo::new(move |_| !locked.get() && found.with(|f| *f == Found::Nowhere));
    let usual = Signal::derive(move || !locked.get() && found.with(|f| matches!(f, Found::At(_))));
    let nothing = Signal::derive(move || typed.with(|folder| folder.trim().is_empty()));
    view! {
        <Row
            words=&index::IMPORT_T3
            note=move || view! { <span role="status">{note()}</span> }
        >
            <Show
                when=move || nowhere.get()
                fallback=move || view! {
                    <Button
                        size=Size::Sm disabled=Signal::derive(move || !usual.get())
                        on:click=move |_| open(None)
                    >
                        {t!("Preview…", "Aperçu…")}
                    </Button>
                }
            >
                <div class="import-folder">
                    <input
                        class="input input-sm mono" type="text" aria-label=t!("Folder of T3 Code", "Dossier de T3 Code")
                        placeholder="~/.t3" autocomplete="off" autocapitalize="none" spellcheck="false"
                        prop:value=typed
                        on:input=move |event| typed.set(event_target_value(&event))
                        on:keydown=move |event| if event.key() == "Enter" { look_there() }
                    />
                    <Button size=Size::Sm disabled=nothing on:click=move |_| look_there()>
                        {t!("Preview…", "Aperçu…")}
                    </Button>
                </div>
            </Show>
        </Row>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_tells_where_from_why_not() {
        let source = |here, folder: Option<&str>| ImportSource {
            here,
            folder: folder.map(str::to_owned),
        };
        assert_eq!(Found::from(source(false, None)), Found::Elsewhere);
        assert_eq!(Found::from(source(true, None)), Found::Nowhere);
        assert_eq!(
            Found::from(source(true, Some("/x"))),
            Found::At("/x".into())
        );
    }
}
