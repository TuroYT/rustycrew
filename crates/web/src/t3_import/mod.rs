//! Importing the setup of T3 Code: a dialog shows what would change before anything does.
//! Styles: `styles/import.css`.
//!
//! The server reads the files of T3 Code and saves projects, agents, settings and shortcuts.
//! Preferences belong to this browser: [`pick`] compares them, and they are written here.
//! [`offer`] is the line of the welcome and of the empty sidebar, [`row`] the one of the
//! settings.

mod offer;
mod pick;
mod row;
mod rows;

pub use offer::{SidebarOffer, WelcomeOffer};
pub use row::ImportRow;

use crate::app::{App, use_app};
use crate::sessions::short_path;
use crate::ui::{Button, Dialog, Glyph, Icon, InlineButton, Kind, Overlay, Size, Spinner};
use leptos::prelude::*;
use leptos::task::spawn_local;
use pick::{Picked, button_words, compare, proposed, result_words, with_pref};
use rows::{Group, Lines};
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::{ImportApply, ImportPreview};
use rustycrew_proto::{ImportLine, ImportPlan, ImportResult, ImportState};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
enum Look {
    Reading,
    Ready,
    Failed(String),
    Done(ImportResult),
}

#[derive(Clone, Copy)]
struct Importer {
    app: App,
    /// Given by hand. `None` for the usual place.
    folder: StoredValue<Option<String>>,
    look: RwSignal<Look>,
    plan: RwSignal<ImportPlan>,
    picked: RwSignal<Picked>,
    busy: RwSignal<bool>,
    failed: RwSignal<Option<String>>,
}

impl Importer {
    fn new(app: App, folder: Option<String>) -> Self {
        Self {
            app,
            folder: StoredValue::new(folder),
            look: RwSignal::new(Look::Reading),
            plan: RwSignal::default(),
            picked: RwSignal::default(),
            busy: RwSignal::new(false),
            failed: RwSignal::new(None),
        }
    }

    fn read(self) {
        self.look.set(Look::Reading);
        let folder = self.folder.get_value();
        let reply = self.app.net.call(ImportPreview { folder });
        spawn_local(async move {
            let reply = reply.await;
            if self.look.is_disposed() {
                return;
            }
            match reply {
                Ok(plan) => {
                    let plan = self.app.prefs.with_untracked(|prefs| compare(plan, prefs));
                    self.picked.set(proposed(&plan));
                    self.plan.set(plan);
                    self.look.set(Look::Ready);
                }
                Err(error) => self.look.set(Look::Failed(error.message)),
            }
        });
    }

    fn chosen(&self) -> (Vec<ImportLine>, Vec<ImportLine>) {
        self.plan.with_untracked(|plan| {
            self.picked.with_untracked(|picked| {
                let chosen = plan.lines().filter(|line| picked.contains(&line.id));
                chosen.cloned().partition(|line| line.pref.is_some())
            })
        })
    }

    fn import(self) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.failed.set(None);
        let (own, others) = self.chosen();
        spawn_local(async move {
            let trust: Vec<String> = others
                .iter()
                .filter_map(|line| line.untrusted.clone())
                .collect();
            let folders: Vec<_> = trust.iter().map(crate::trust::at).collect();
            if !crate::trust::ask(self.app, &folders).await {
                let _ = self.busy.try_set(false);
                return;
            }
            // Browsers only listen to this right after a click.
            let turns_on = own.iter().any(is_notifications);
            let allowed = !turns_on || crate::notify::ask_permission().await;
            let result = if others.is_empty() {
                Ok(ImportResult::default())
            } else {
                let lines = others.into_iter().map(|line| line.id).collect();
                let folder = self.folder.get_value();
                let call = ImportApply {
                    folder,
                    lines,
                    trust,
                };
                self.app.net.call(call).await
            };
            let _ = self.busy.try_set(false);
            match result {
                Ok(mut result) => {
                    self.keep(own, allowed, &mut result);
                    offer::remember();
                    let _ = self.look.try_set(Look::Done(result));
                }
                Err(error) => {
                    let _ = self.failed.try_set(Some(error.message));
                }
            }
        });
    }

    /// Writes the preferences of this browser.
    fn keep(&self, own: Vec<ImportLine>, allowed: bool, result: &mut ImportResult) {
        for mut line in own {
            let Some(pref) = &line.pref else { continue };
            let next = self
                .app
                .prefs
                .with_untracked(|prefs| with_pref(prefs, pref));
            match next {
                Some(next) if allowed || !is_notifications(&line) => {
                    self.app.prefs.update(|prefs| *prefs = next);
                    result.done.push(line);
                }
                _ => {
                    line.state = ImportState::Blocked;
                    line.notes = vec![
                        t!(
                            "The browser does not allow notifications for this page.",
                            "Le navigateur n’autorise pas les notifications pour cette page."
                        )
                        .into(),
                    ];
                    result.failed.push(line);
                }
            }
        }
    }

    /// A path of the machine, short enough to read.
    fn short(&self, path: &str) -> String {
        self.app.shell.server.with_untracked(|server| {
            let home = server.as_ref().map_or("", |server| server.home.as_str());
            short_path(path, home)
        })
    }
}

/// Turning them on needs a yes of the browser.
fn is_notifications(line: &ImportLine) -> bool {
    line.pref
        .as_ref()
        .is_some_and(|pref| pref.key == "notifications" && pref.value == Value::Bool(true))
}

/// The preview, then what came of it. `folder` is the one given by hand.
#[component]
pub fn ImportT3(folder: Option<String>) -> impl IntoView {
    let app = use_app();
    let importer = Importer::new(app, folder);
    importer.read();
    // What is being saved is told: the dialog waits for it.
    let close = move || {
        if !importer.busy.get_untracked() {
            app.ui.close_overlay();
        }
    };
    let done = Memo::new(move |_| importer.look.with(|look| matches!(look, Look::Done(_))));
    let count = Memo::new(move |_| importer.picked.with(Picked::len));
    let idle =
        Signal::derive(move || count.get() == 0 || importer.look.with(|look| *look != Look::Ready));
    let footer = move || {
        view! {
            {move || if done.get() {
                view! {
                    <Button kind=Kind::Primary on:click=move |_| close()>{common::DONE.get()}</Button>
                }.into_any()
            } else {
                view! {
                    <Button disabled=importer.busy on:click=move |_| close()>{common::CANCEL.get()}</Button>
                    <Button
                        kind=Kind::Primary disabled=idle busy=importer.busy
                        on:click=move |_| importer.import()
                    >
                        {move || button_words(count.get())}
                    </Button>
                }.into_any()
            }}
        }
        .into_any()
    };
    let description = Signal::derive(move || {
        (!done.get()).then(|| {
            t!(
                "Nothing changes before you press Import. T3 Code keeps its own files as they are.",
                "Rien ne change avant que vous appuyiez sur Importer. T3 Code garde ses fichiers tels quels."
            )
            .to_owned()
        })
    });
    view! {
        <Dialog
            title=t!("Import from T3 Code", "Importer depuis T3 Code") size="large" description
            on_close=move |()| close() footer=Box::new(footer)
        >
            <div class="sessions import">
                {move || importer.failed.get().map(|why| view! {
                    <p class="form-error" role="alert">{tf!("Nothing was imported. {why}", "Rien n’a été importé. {why}")}</p>
                })}
                {move || match importer.look.get() {
                    Look::Reading => view! {
                        <div class="sessions-none">
                            <Spinner label=t!("Reading the setup of T3 Code", "Lecture de la configuration de T3 Code")/>
                            <p>{t!("Reading the setup of T3 Code…", "Lecture de la configuration de T3 Code…")}</p>
                        </div>
                    }.into_any(),
                    Look::Failed(why) => view! {
                        <div class="sessions-none" role="alert">
                            <Glyph icon=Icon::TriangleAlert/>
                            <p>{why}</p>
                            <Button size=Size::Sm on:click=move |_| importer.read()>{common::RETRY.get()}</Button>
                        </div>
                    }.into_any(),
                    Look::Ready => view! { <Preview importer/> }.into_any(),
                    Look::Done(result) => view! { <Outcome result/> }.into_any(),
                }}
            </div>
        </Dialog>
    }
}

#[component]
fn Preview(importer: Importer) -> impl IntoView {
    let plan = importer.plan.get_untracked();
    let folder = importer.short(&plan.folder);
    let empty = plan.groups.is_empty();
    let has_prefs = plan.lines().any(|line| line.pref.is_some());
    let to_sessions = move |_| importer.app.ui.show(Overlay::PastSessions(None));
    view! {
        <div class="sessions-list">
            <p class="import-note">{t!("Read from ", "Lu dans ")}<code dir="ltr">{folder}</code></p>
            {empty.then(|| view! {
                <p class="import-note" role="status">{t!("There is nothing to import: T3 Code was left as it came.", "Rien à importer : T3 Code est resté tel qu’à l’installation.")}</p>
            })}
            {plan.groups.into_iter().map(|group| view! { <Group importer group/> }).collect_view()}
            <section class="import-about">
                <h3>{t!("Good to know", "Bon à savoir")}</h3>
                <ul>
                    {has_prefs.then(|| view! {
                        <li>{t!("Look, chat, diff and notification settings only apply to this browser.", "Les réglages d’apparence, de conversation, de diff et de notifications ne s’appliquent qu’à ce navigateur.")}</li>
                    })}
                    {plan.notes.into_iter().map(|note| view! { <li>{note}</li> }).collect_view()}
                    <li>
                        {t!(
                            "Conversations are not part of this. RustyCrew lists those of Claude Code and Codex in ",
                            "Les conversations n’en font pas partie. RustyCrew liste celles de Claude Code et Codex dans les "
                        )}
                        <InlineButton disabled=importer.busy on:click=to_sessions>{t!("past sessions", "sessions passées")}</InlineButton>
                        "."
                    </li>
                </ul>
            </section>
            {(!plan.left_out.is_empty()).then(|| view! {
                <section class="import-about">
                    <h3>{t!("Not in RustyCrew", "Sans équivalent dans RustyCrew")}</h3>
                    <p>{plan.left_out.join(", ")}</p>
                </section>
            })}
        </div>
    }
}

/// What was imported, with the values it replaced.
#[component]
fn Outcome(result: ImportResult) -> impl IntoView {
    let ImportResult { done, failed } = result;
    let words = result_words(done.len(), failed.len());
    view! {
        <div class="sessions-list">
            <p class="import-result" role="status">{words}</p>
            {(!failed.is_empty()).then(|| view! {
                <section class="sessions-folder">
                    <header class="sessions-head"><h3>{t!("Not imported", "Non importé")}</h3></header>
                    <Lines lines=failed/>
                </section>
            })}
            {(!done.is_empty()).then(|| view! {
                <section class="sessions-folder">
                    <header class="sessions-head"><h3>{t!("Imported", "Importé")}</h3></header>
                    <Lines lines=done/>
                </section>
            })}
        </div>
    }
}
