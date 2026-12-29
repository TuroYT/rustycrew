//! One folder of the list, and its sessions.

use super::Finder;
use super::pick::{Key, Scope, Thing, count_of, is_gone, is_wanted, key, open_words, ticked};
use crate::clock::{ago_long, full_date};
use crate::router::Route;
use crate::ui::{AgentLogo, Button, Checkbox, Glyph, Icon, Kind, Select, SelectOption, Size};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{PastSession, ProjectId, SessionFolder};
use std::collections::HashMap;

/// Rows at first for each folder, when several are listed.
const FEW: usize = 5;
/// Rows at first for the only folder, and added by "Show more".
const MANY: usize = 50;

#[component]
pub(super) fn Folder(
    finder: Finder,
    messages: Memo<HashMap<Key, u32>>,
    /// `None` when the list just changed and this one is about to leave.
    folder: Memo<Option<SessionFolder>>,
) -> impl IntoView {
    let more = RwSignal::new(0usize);
    let gone = Memo::new(move |_| folder.with(|f| f.as_ref().is_some_and(is_gone)));
    let unfolded = RwSignal::new(false);
    // Dozens of them at the end of the list would only be in the way.
    let folded = Memo::new(move |_| {
        gone.get()
            && !unfolded.get()
            && finder.scope.with(|scope| *scope == Scope::All)
            && finder.query.with(|query| query.trim().is_empty())
    });
    let limit = Memo::new(move |_| {
        let alone = finder.scope.with(|scope| *scope != Scope::All);
        let searched = finder.query.with(|query| !query.trim().is_empty());
        let first = if alone || searched { MANY } else { FEW };
        first + more.get()
    });
    let sessions = move || {
        let limit = if folded.get() { 0 } else { limit.get() };
        folder.with(|folder| {
            let sessions = folder.iter().flat_map(|folder| &folder.sessions);
            sessions.take(limit).cloned().collect::<Vec<_>>()
        })
    };
    let hidden = Memo::new(move |_| {
        if folded.get() {
            return 0;
        }
        let all = folder.with(|folder| folder.as_ref().map_or(0, |f| f.sessions.len()));
        all.saturating_sub(limit.get())
    });
    let row_key = |session: &PastSession| {
        (
            key(session),
            session.thread_id.clone(),
            session.behind,
            session.last_active,
        )
    };
    view! {
        <section class="sessions-folder">
            <Head finder folder gone folded unfolded/>
            <Show when=move || gone.get() && !folded.get()><Gone finder/></Show>
            <ul>
                <For each=sessions key=row_key let:session>
                    <Row finder folder messages session/>
                </For>
            </ul>
            <Show when=move || hidden.get() != 0>
                <Button
                    kind=Kind::Ghost size=Size::Xs
                    on:click=move |_| more.update(|more| *more += MANY)
                >
                    {move || match hidden.get() {
                        left if left > MANY => t!(
                            format!("Show {MANY} more of {left}"),
                            format!("Afficher {MANY} de plus sur {left}")
                        ),
                        left => t!(format!("Show {left} more"), format!("Afficher {left} de plus")),
                    }}
                </Button>
            </Show>
        </section>
    }
}

/// The name of the folder, with a box for all of its sessions.
#[component]
fn Head(
    finder: Finder,
    folder: Memo<Option<SessionFolder>>,
    gone: Memo<bool>,
    folded: Memo<bool>,
    unfolded: RwSignal<bool>,
) -> impl IntoView {
    let picked = finder.picked;
    let of = move |read: fn(&SessionFolder) -> String| {
        move || folder.with(|folder| folder.as_ref().map(read).unwrap_or_default())
    };
    let state = Memo::new(move |_| {
        folder.with(|folder| {
            folder.as_ref().map_or((false, false), |folder| {
                picked.with(|picked| ticked(&folder.sessions, picked))
            })
        })
    });
    let locked = Signal::derive(move || {
        folder.with(|folder| {
            folder
                .as_ref()
                .is_none_or(|folder| !folder.sessions.iter().any(is_wanted))
        })
    });
    let change = move |on: bool| {
        folder.with_untracked(|folder| {
            let sessions = folder.iter().flat_map(|folder| &folder.sessions);
            let keys: Vec<Key> = sessions.filter(|s| is_wanted(s)).map(key).collect();
            picked.update(|picked| {
                for key in keys {
                    if on {
                        picked.insert(key);
                    } else {
                        picked.remove(&key);
                    }
                }
            });
        });
    };
    view! {
        <header class="sessions-head">
            <Checkbox
                label=Signal::derive(move || {
                    let name = of(|f| f.name.clone())();
                    t!(format!("All sessions of {name}"), format!("Toutes les sessions de {name}"))
                })
                bare=true disabled=locked checked=Signal::derive(move || state.get().0)
                partly=Signal::derive(move || state.get().1) on_change=change
            />
            <h3 class="truncate" dir="auto">
                <Show when=move || gone.get() fallback=move || of(|folder| folder.name.clone())>
                    <button
                        type="button" class="sessions-fold truncate"
                        aria-expanded=move || (!folded.get()).to_string()
                        on:click=move |_| unfolded.set(folded.get_untracked())
                    >
                        <Glyph icon=Icon::ChevronRight/>
                        {of(|folder| folder.name.clone())}
                    </button>
                </Show>
            </h3>
            <small class="truncate" dir="ltr">
                {move || folder.with(|f| f.as_ref().map(|f| finder.short(&f.path)))}
            </small>
            <small class="sessions-count">
                {of(|folder| count_of(folder.sessions.len(), Thing::Session))}
            </small>
        </header>
    }
}

/// The value of "No project" in the list of places.
const NO_PROJECT: &str = "";

/// Asks where the sessions go whose folder is gone. One answer for all of them.
#[component]
fn Gone(finder: Finder) -> impl IntoView {
    let places = Signal::derive(move || {
        let mut options = vec![SelectOption::new(
            NO_PROJECT,
            t!("No project", "Sans projet"),
        )];
        finder.app.shell.projects.with(|projects| {
            options.extend(projects.iter().map(|project| SelectOption {
                hint: finder.short(&project.path),
                ..SelectOption::new(project.id.as_str(), project.name.clone())
            }));
        });
        options
    });
    let value = Signal::derive(move || {
        let into = finder.into.get();
        into.map_or_else(|| NO_PROJECT.to_owned(), ProjectId::into_string)
    });
    let choose = move |id: String| {
        finder
            .into
            .set((id != NO_PROJECT).then(|| id.as_str().into()));
    };
    view! {
        <div class="sessions-gone">
            <span>{t!("They can still be read, and go on in a folder of another project or in one of their own.", "Elles restent lisibles, et peuvent continuer dans le dossier d’un autre projet ou dans le leur.")}</span>
            <Select label=t!("Bring them into", "Les placer dans") size=Size::Xs options=places value on_change=choose/>
        </div>
    }
}

#[component]
fn Row(
    finder: Finder,
    folder: Memo<Option<SessionFolder>>,
    messages: Memo<HashMap<Key, u32>>,
    session: PastSession,
) -> impl IntoView {
    let app = finder.app;
    let id = key(&session);
    let wanted = is_wanted(&session);
    let (now, format) = (
        app.clock.now.get_untracked(),
        app.prefs.with_untracked(|prefs| prefs.time_format),
    );
    let when = ago_long(now, session.last_active);
    let exact = full_date(session.last_active, format);
    let agent = session.agent.clone();
    let (ticked, changed, counted, opening) = (id.clone(), id.clone(), id.clone(), id);
    let count = move || {
        let count = messages.with(|messages| messages.get(&counted).copied());
        count.map(|count| view! { <span>{count_of(count as usize, Thing::Message)}</span> })
    };
    let title = session.title.clone();
    let open = session.open_in.map(|holder| {
        let (words, meaning) = open_words(holder);
        view! {
            <span class="sessions-state" data-tip=meaning tabindex="0" aria-description=meaning>{words}</span>
        }
    });
    let branch = session.branch.clone().map(|branch| {
        view! { <span class="sessions-branch truncate" dir="auto"><Glyph icon=Icon::GitBranch/>{branch}</span> }
    });
    let ran_in = session.ran_in.clone().map(|ran_in| {
        let tip = ran_in.clone();
        view! { <span class="truncate sessions-place" dir="ltr" data-tip=tip>{finder.short(&ran_in)}</span> }
    });
    let busy = Signal::derive(move || finder.opening.with(|at| at.as_ref() == Some(&opening)));
    let locked = Signal::derive(move || finder.opening.with(Option::is_some));
    let button = match session.thread_id.clone().filter(|_| !session.behind) {
        Some(thread) => view! {
            <Button
                kind=Kind::Ghost size=Size::Xs attr:aria-label=t!(format!("Open {title}"), format!("Ouvrir {title}"))
                on:click=move |_| {
                    app.ui.close_overlay();
                    app.router.go(Route::Thread(thread.clone()));
                }
            >
                {t!("Open", "Ouvrir")}
            </Button>
        }
        .into_any(),
        None => {
            let words = if session.behind {
                t!("Update", "Mettre à jour")
            } else {
                t!("Import", "Importer")
            };
            let session = session.clone();
            let run = move |_| {
                let wanted = folder.with_untracked(|folder| {
                    folder
                        .as_ref()
                        .map(|folder| finder.wanted(folder, &session))
                });
                if let Some(wanted) = wanted {
                    finder.open(wanted);
                }
            };
            view! {
                <Button
                    kind=Kind::Outline size=Size::Xs busy disabled=locked
                    attr:aria-label=t!(format!("{words} and open {title}"), format!("{words} et ouvrir {title}"))
                    on:click=run
                >
                    {words}
                </Button>
            }
            .into_any()
        }
    };
    view! {
        <li class="sessions-row">
            <Checkbox
                label=title.clone() bare=true
                disabled=!wanted
                checked=Signal::derive(move || {
                    wanted && finder.picked.with(|picked| picked.contains(&ticked))
                })
                on_change=move |on: bool| finder.picked.update(|picked| {
                    if on {
                        picked.insert(changed.clone());
                    } else {
                        picked.remove(&changed);
                    }
                })
            />
            <AgentLogo agent=Signal::derive(move || app.shell.agent(&agent))/>
            <div class="sessions-words">
                <span class="truncate" dir="auto">{title}</span>
                <small>
                    {open}
                    {session.behind.then(|| view! {
                        <span class="sessions-state" data-tip=t!("It went on elsewhere since it was imported", "Elle a continué ailleurs depuis son importation")>
                            {t!("New messages", "Nouveaux messages")}
                        </span>
                    })}
                    <span data-tip=exact>{when}</span>
                    {count}
                    {branch}
                    {ran_in}
                </small>
            </div>
            {button}
        </li>
    }
}
