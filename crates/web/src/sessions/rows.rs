//! One folder of the list, and its sessions.

use super::Finder;
use super::pick::{Key, Scope, count_of, is_wanted, key, needs_project, open_words, ticked};
use crate::clock::{ago_long, full_date};
use crate::router::Route;
use crate::ui::{AgentLogo, Button, Checkbox, Glyph, Icon, Kind, Select, SelectOption, Size};
use leptos::prelude::*;
use rustycrew_proto::{PastSession, SessionFolder};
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
    let limit = Memo::new(move |_| {
        let alone = finder.scope.with(|scope| *scope != Scope::All);
        let searched = finder.query.with(|query| !query.trim().is_empty());
        let first = if alone || searched { MANY } else { FEW };
        first + more.get()
    });
    let sessions = move || {
        let limit = limit.get();
        folder.with(|folder| {
            let sessions = folder.iter().flat_map(|folder| &folder.sessions);
            sessions.take(limit).cloned().collect::<Vec<_>>()
        })
    };
    let hidden = Memo::new(move |_| {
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
            <Head finder folder/>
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
                        left if left > MANY => format!("Show {MANY} more of {left}"),
                        left => format!("Show {left} more"),
                    }}
                </Button>
            </Show>
        </section>
    }
}

/// The name of the folder, with a box for all of its sessions.
#[component]
fn Head(finder: Finder, folder: Memo<Option<SessionFolder>>) -> impl IntoView {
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
    let lost = Memo::new(move |_| folder.with(|f| f.as_ref().is_some_and(needs_project)));
    let locked = Signal::derive(move || {
        folder.with(|folder| {
            folder.as_ref().is_none_or(|folder| {
                !folder.sessions.iter().any(is_wanted) || !is_placed(finder, folder)
            })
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
                label=Signal::derive(move || format!("All sessions of {}", of(|f| f.name.clone())()))
                bare=true disabled=locked checked=Signal::derive(move || state.get().0)
                partly=Signal::derive(move || state.get().1) on_change=change
            />
            <h3 class="truncate" dir="auto">{of(|folder| folder.name.clone())}</h3>
            <small class="truncate" dir="ltr">{of(|folder| folder.path.clone())}</small>
            <small class="sessions-count">
                {of(|folder| count_of(folder.sessions.len(), "session"))}
            </small>
        </header>
        <Show when=move || lost.get()><Lost finder folder/></Show>
    }
}

/// Whether it is known which project the sessions of `folder` go to.
fn is_placed(finder: Finder, folder: &SessionFolder) -> bool {
    !needs_project(folder) || finder.into.with(|into| into.contains_key(&folder.path))
}

/// The folder is gone: asks for the project that its sessions go to.
#[component]
fn Lost(finder: Finder, folder: Memo<Option<SessionFolder>>) -> impl IntoView {
    let path = move || folder.with(|f| f.as_ref().map(|f| f.path.clone()).unwrap_or_default());
    let projects = Signal::derive(move || {
        finder.app.shell.projects.with(|projects| {
            let options = projects.iter().map(|project| SelectOption {
                hint: project.path.clone(),
                ..SelectOption::new(project.id.as_str(), project.name.clone())
            });
            options.collect::<Vec<_>>()
        })
    });
    let value = Signal::derive(move || {
        let path = path();
        let chosen = finder.into.with(|into| into.get(&path).cloned());
        chosen.map(|id| id.into_string()).unwrap_or_default()
    });
    let choose = move |id: String| {
        finder.into.update(|into| {
            into.insert(untrack(path), id.as_str().into());
        });
    };
    view! {
        <div class="sessions-lost">
            <Glyph icon=Icon::TriangleAlert/>
            <span>
                {move || if projects.with(Vec::is_empty) {
                    "This folder is gone. Add a project first, to import its sessions there."
                } else {
                    "This folder is gone. Choose the project its sessions go to."
                }}
            </span>
            <Show when=move || !projects.with(Vec::is_empty)>
                <Select
                    label="Project" placeholder="Choose a project" size=Size::Xs
                    options=projects value on_change=choose
                />
            </Show>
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
    let placed = move || {
        folder.with(|folder| {
            folder
                .as_ref()
                .is_some_and(|folder| is_placed(finder, folder))
        })
    };
    let (ticked, changed, counted, opening) = (id.clone(), id.clone(), id.clone(), id);
    let count = move || {
        let count = messages.with(|messages| messages.get(&counted).copied());
        count.map(|count| view! { <span>{count_of(count as usize, "message")}</span> })
    };
    let title = session.title.clone();
    let open = session.open_in.map(|holder| {
        let (words, meaning) = open_words(holder);
        view! {
            <span class="badge badge-info sessions-open" data-tip=meaning tabindex="0" aria-description=meaning>
                <Glyph icon=Icon::Terminal/>
                {words}
            </span>
        }
    });
    let branch = session.branch.clone().map(|branch| {
        view! { <span class="sessions-branch truncate" dir="auto"><Glyph icon=Icon::GitBranch/>{branch}</span> }
    });
    let ran_in = session.ran_in.clone().map(|ran_in| {
        let tip = ran_in.clone();
        view! { <span class="truncate sessions-place" dir="ltr" data-tip=tip>{ran_in}</span> }
    });
    let busy = Signal::derive(move || finder.opening.with(|at| at.as_ref() == Some(&opening)));
    let locked = Signal::derive(move || !placed() || finder.opening.with(Option::is_some));
    let button = match session.thread_id.clone().filter(|_| !session.behind) {
        Some(thread) => view! {
            <Button
                kind=Kind::Ghost size=Size::Xs attr:aria-label=format!("Open {title}")
                on:click=move |_| {
                    app.ui.close_overlay();
                    app.router.go(Route::Thread(thread.clone()));
                }
            >
                "Open"
            </Button>
        }
        .into_any(),
        None => {
            let words = if session.behind { "Update" } else { "Import" };
            let session = session.clone();
            let run = move |_| {
                let wanted = folder
                    .with_untracked(|folder| untrack(|| finder.wanted(folder.as_ref()?, &session)));
                if let Some(wanted) = wanted {
                    finder.open(wanted);
                }
            };
            view! {
                <Button
                    kind=Kind::Outline size=Size::Xs busy disabled=locked
                    attr:aria-label=format!("{words} and open {title}") on:click=run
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
                disabled=Signal::derive(move || !wanted || !placed())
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
                    <span data-tip=exact>{when}</span>
                    {count}
                    {branch}
                    {ran_in}
                </small>
            </div>
            {open}
            {session.behind.then(|| view! {
                <span class="badge badge-warning" data-tip="It went on elsewhere since it was imported">
                    "New messages"
                </span>
            })}
            {button}
        </li>
    }
}
