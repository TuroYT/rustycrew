//! The conversations that Claude Code and Codex keep on the machine: a dialog lists them by
//! project and makes threads of those that are chosen. Styles: `styles/sessions.css`.
//!
//! [`pick`] holds what is listed and ticked, [`bring`] imports, [`rows`] draws, and [`offer`]
//! is the line of the sidebar about projects that were just added.

mod bring;
mod offer;
mod pick;
mod rows;

pub use bring::bring_in_recent;
pub use offer::{Offer, Offers, follow, listed};
pub use pick::{Thing, count_of, short_path};

use crate::app::{App, use_app};
use crate::ui::{Button, Dialog, Glyph, Icon, Kind, Select, SelectOption, Size, Spinner};
use bring::Wanted;
use leptos::prelude::*;
use leptos::task::spawn_local;
use pick::{Key, Scope, import_words, is_gone, is_wanted, key, shown};
use rows::Folder;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::SessionsList;
use rustycrew_proto::{PastSession, ProjectId, SessionFolder, SessionList};
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

/// Between two looks while messages are being counted.
const COUNTING: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug, PartialEq)]
enum Look {
    Running,
    Done,
    Failed(String),
}

/// What the dialog shows, and what was chosen in it.
#[derive(Clone, Copy)]
struct Finder {
    app: App,
    look: RwSignal<Look>,
    list: RwSignal<SessionList>,
    query: RwSignal<String>,
    scope: RwSignal<Scope>,
    picked: RwSignal<BTreeSet<Key>>,
    /// Where the sessions go whose folder is gone. `None` for no project.
    into: RwSignal<Option<ProjectId>>,
    /// The session being imported and opened.
    opening: RwSignal<Option<Key>>,
    failed: RwSignal<Option<String>>,
}

impl Finder {
    fn new(app: App, project: Option<ProjectId>) -> Self {
        Self {
            app,
            look: RwSignal::new(Look::Running),
            list: RwSignal::default(),
            query: RwSignal::default(),
            scope: RwSignal::new(project.map_or(Scope::All, Scope::Project)),
            picked: RwSignal::default(),
            into: RwSignal::default(),
            opening: RwSignal::new(None),
            failed: RwSignal::new(None),
        }
    }

    fn find(self) {
        self.look.set(Look::Running);
        self.ask();
    }

    /// Asks for the list, and again as long as messages are being counted.
    fn ask(self) {
        let reply = self.app.net.call(SessionsList {});
        spawn_local(async move {
            let reply = reply.await;
            if self.look.is_disposed() {
                return;
            }
            match reply {
                Ok(list) => {
                    let counting = list.counting;
                    self.list.set(list);
                    self.look.set(Look::Done);
                    if counting {
                        let again = move || {
                            if !self.look.is_disposed() {
                                self.ask();
                            }
                        };
                        set_timeout(again, COUNTING);
                    }
                }
                // What is on screen stays: only the numbers of messages are missing.
                Err(_) if self.look.get_untracked() == Look::Done => {}
                Err(error) => self.look.set(Look::Failed(error.message)),
            }
        });
    }

    /// What to import for `session`, and where to.
    fn wanted(&self, folder: &SessionFolder, session: &PastSession) -> Wanted {
        // One that is here already stays where it is.
        let goes_on = session.thread_id.is_some();
        let into = self
            .into
            .get_untracked()
            .filter(|_| is_gone(folder) && !goes_on);
        Wanted {
            no_project: is_gone(folder) && !goes_on && into.is_none(),
            new_project: becomes_project(folder, goes_on).then(|| folder.path.clone()),
            ..Wanted::new(session, into)
        }
    }

    /// What is ticked, newest first: the server leaves the first few among the active threads.
    fn chosen(&self) -> Vec<Wanted> {
        let mut chosen: Vec<Wanted> = self.picked.with_untracked(|picked| {
            self.list.with_untracked(|list| {
                let all = list.folders.iter().flat_map(|folder| {
                    let sessions = folder.sessions.iter().filter(|session| is_wanted(session));
                    sessions.map(move |session| (folder, session))
                });
                all.filter(|(_, session)| picked.contains(&key(session)))
                    .map(|(folder, session)| self.wanted(folder, session))
                    .collect()
            })
        });
        chosen.sort_by_key(|wanted| std::cmp::Reverse(wanted.last_active));
        chosen
    }

    /// How many ticked sessions are new, and how many went on since they were imported.
    fn counts(&self) -> (usize, usize) {
        self.picked.with(|picked| {
            self.list.with(|list| {
                let sessions = list.folders.iter().flat_map(|folder| &folder.sessions);
                let on =
                    sessions.filter(|session| is_wanted(session) && picked.contains(&key(session)));
                on.fold((0, 0), |(new, behind), session| match session.behind {
                    true => (new, behind + 1),
                    false => (new + 1, behind),
                })
            })
        })
    }

    /// A path of the machine, short enough to read.
    fn short(&self, path: &str) -> String {
        self.app.shell.server.with_untracked(|server| {
            let home = server.as_ref().map_or("", |server| server.home.as_str());
            pick::short_path(path, home)
        })
    }

    /// Imports one session and goes to it.
    fn open(self, wanted: Wanted) {
        if self.opening.get_untracked().is_some() {
            return;
        }
        let key = (wanted.call.agent.clone(), wanted.call.id.clone());
        self.opening.set(Some(key));
        self.failed.set(None);
        spawn_local(async move {
            let done = bring::open_one(self.app, wanted).await;
            if self.look.is_disposed() {
                return;
            }
            self.opening.set(None);
            match done {
                Ok(true) => self.app.ui.close_overlay(),
                Ok(false) => {}
                Err(error) => self.failed.set(Some(error.message)),
            }
        });
    }

    /// What the list can be limited to. The project that was asked for is always among them.
    fn scopes(&self) -> Vec<SelectOption> {
        let mut options = vec![SelectOption::new(
            "",
            t!("All folders", "Tous les dossiers"),
        )];
        self.list.with(|list| {
            options.extend(list.folders.iter().map(|folder| SelectOption {
                hint: self.short(&folder.path),
                detail: folder.sessions.len().to_string(),
                ..SelectOption::new(Scope::of(folder).to_value(), folder.name.clone())
            }));
        });
        let Scope::Project(id) = self.scope.get() else {
            return options;
        };
        let value = Scope::Project(id.clone()).to_value();
        if !options.iter().any(|option| option.value == value)
            && let Some(project) = self.app.shell.project(&id)
        {
            options.push(SelectOption::new(value, project.name));
        }
        options
    }
}

/// Whether importing a session of this folder makes a project of it.
fn becomes_project(folder: &SessionFolder, goes_on: bool) -> bool {
    folder.project_id.is_none() && !is_gone(folder) && !goes_on
}

/// Lists past sessions, those of one project first when it is given.
#[component]
pub fn PastSessions(project: Option<ProjectId>) -> impl IntoView {
    let app = use_app();
    let finder = Finder::new(app, project);
    finder.find();
    let close = move || app.ui.close_overlay();
    let count = Memo::new(move |_| finder.counts());
    let nothing =
        Signal::derive(move || count.get() == (0, 0) || finder.opening.with(Option::is_some));
    let import = move |_| {
        let chosen = finder.chosen();
        close();
        bring::bring_in(app, chosen);
    };
    let footer = move || {
        view! {
            <Button on:click=move |_| close()>{common::CANCEL.get()}</Button>
            <Button kind=Kind::Primary disabled=nothing on:click=import>
                {move || {
                    let (new, behind) = count.get();
                    import_words(new, behind)
                }}
            </Button>
        }
        .into_any()
    };
    view! {
        <Dialog
            title=t!("Import past sessions", "Importer des sessions passées") size="large"
            description=t!(
                "Conversations that Claude Code and Codex keep on this machine. An imported one goes on where it stopped.",
                "Les conversations que Claude Code et Codex gardent sur cette machine. Une conversation importée reprend là où elle s’est arrêtée."
            )
            on_close=move |()| close() footer=Box::new(footer)
        >
            <div class="sessions">
                <Search finder/>
                {move || finder.failed.get().map(|why| view! {
                    <p class="form-error" role="alert">{why}</p>
                })}
                <Body finder/>
            </div>
        </Dialog>
    }
}

#[component]
fn Search(finder: Finder) -> impl IntoView {
    let Finder { query, scope, .. } = finder;
    view! {
        <div class="sessions-search">
            <input
                class="input" type="search" autofocus aria-label=t!("Search past sessions", "Rechercher des sessions passées")
                placeholder=t!("Search by title, branch or folder", "Titre, branche ou dossier") autocomplete="off" spellcheck="false"
                prop:value=query
                on:input=move |event| query.set(event_target_value(&event))
            />
            <Select
                label=t!("Folder", "Dossier") icon=Icon::Folder
                options=Signal::derive(move || finder.scopes())
                value=Signal::derive(move || scope.with(Scope::to_value))
                on_change=move |value: String| scope.set(Scope::from_value(&value))
            />
        </div>
    }
}

/// The list, or why there is none.
#[component]
fn Body(finder: Finder) -> impl IntoView {
    let folders = Memo::new(move |_| {
        finder.list.with(|list| {
            finder.scope.with(|scope| {
                finder
                    .query
                    .with(|query| shown(&list.folders, scope, query))
            })
        })
    });
    let look = Memo::new(move |_| match finder.look.get() {
        Look::Done if folders.with(Vec::is_empty) => {
            Err(finder.list.with(|l| l.folders.is_empty()))
        }
        look => Ok(look),
    });
    move || {
        match look.get() {
        Ok(Look::Running) => view! {
            <div class="sessions-none">
                <Spinner label=t!("Looking for past sessions", "Recherche de sessions passées")/>
                <p>{t!("Looking for past sessions…", "Recherche de sessions passées…")}</p>
            </div>
        }
        .into_any(),
        Ok(Look::Failed(why)) => view! {
            <div class="sessions-none" role="alert">
                <Glyph icon=Icon::TriangleAlert/>
                <p>{tf!("Could not read the past sessions. {why}", "Impossible de lire les sessions passées. {why}")}</p>
                <Button size=Size::Sm on:click=move |_| finder.find()>{common::RETRY.get()}</Button>
            </div>
        }
        .into_any(),
        Ok(Look::Done) => view! { <List finder folders/> }.into_any(),
        Err(nowhere) => view! { <Nothing finder nowhere/> }.into_any(),
    }
    }
}

/// Nothing to list: on the whole machine, in the folder, or for the search.
#[component]
fn Nothing(finder: Finder, nowhere: bool) -> impl IntoView {
    let words = move || {
        if nowhere {
            t!(
                "No past sessions of Claude Code or Codex on this machine.",
                "Aucune session passée de Claude Code ou Codex sur cette machine."
            )
        } else if finder.query.with(|query| !query.trim().is_empty()) {
            t!("No session matches.", "Aucune session ne correspond.")
        } else {
            t!(
                "No past sessions in this project.",
                "Aucune session passée dans ce projet."
            )
        }
    };
    let limited = move || !nowhere && finder.scope.with(|scope| *scope != Scope::All);
    view! {
        <div class="sessions-none" role="status">
            <Glyph icon=Icon::History/>
            <p>{words}</p>
            <Show when=limited>
                <Button size=Size::Sm on:click=move |_| finder.scope.set(Scope::All)>
                    {t!("Look in all folders", "Chercher dans tous les dossiers")}
                </Button>
            </Show>
        </div>
    }
}

#[component]
fn List(finder: Finder, folders: Memo<Vec<SessionFolder>>) -> impl IntoView {
    let paths = move || folders.with(|all| all.iter().map(|f| f.path.clone()).collect::<Vec<_>>());
    // The count comes later than the rest: a row must not be drawn again for it.
    let messages = Memo::new(move |_| {
        finder.list.with(|list| {
            let sessions = list.folders.iter().flat_map(|folder| &folder.sessions);
            let counted = sessions.filter_map(|session| Some((key(session), session.messages?)));
            counted.collect::<HashMap<Key, u32>>()
        })
    });
    view! {
        <div class="sessions-list">
            <For each=paths key=String::clone let:path>
                <Folder
                    finder messages
                    folder=Memo::new(move |_| {
                        folders.with(|all| all.iter().find(|folder| folder.path == path).cloned())
                    })
                />
            </For>
            <Show when=move || finder.list.with(|list| list.truncated)>
                <p class="sessions-note">{t!("Only the newest 5,000 sessions of each agent are listed.", "Seules les 5 000 sessions les plus récentes de chaque agent sont listées.")}</p>
            </Show>
        </div>
    }
}
