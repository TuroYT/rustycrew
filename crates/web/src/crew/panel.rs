//! The panel of the crew: who works, what they ask, and one of two views of the rest.

use super::ask::Asks;
use super::board::Board;
use super::member::MemberCard;
use super::order::{self, Listed, Place, counts, stoppable};
use super::time::Time;
use super::whole::Whole;
use super::words;
use super::workshop::{List, Shown};
use crate::net::Connection;
use crate::prefs::CrewView;
use crate::state::thread::Phase;
use crate::thread::chat::Chat;
use crate::ui::confirm::{Choice, Question};
use crate::ui::float::on_resize;
use crate::ui::{Button, Glyph, Icon, Segmented, Size, Skeleton};
use leptos::prelude::*;
use rustycrew_i18n::{common, t};
use rustycrew_proto::rpc::CrewStop;
use rustycrew_proto::*;

#[component]
pub fn CrewPanel(thread_id: ThreadId) -> impl IntoView {
    let app = crate::app::use_app();
    let state = app.open.open(&thread_id);
    let phase = RwSignal::from(state.phase.clone());
    let board = Board::provide(Chat::provide(state));
    on_resize(board.root, move || {
        if let Some(root) = board.root.try_get_untracked().flatten() {
            board.width.try_set(f64::from(root.client_width()));
        }
    });
    let is_empty = Memo::new(move |_| board.roster.crew.with(Crew::is_empty));
    let is_away = move || app.net.status.get() != Connection::Live;
    view! {
        <div
            class="crew" class:crew-narrow=board.narrow class:crew-away=is_away
            data-takes-escape="" tabindex="-1"
            node_ref=board.root on:keydown=move |event| on_key(board, &event)
        >
            {move || match phase.get() {
                Phase::Loading => view! {
                    <div class="crew-waits" role="status">
                        <span class="unseen">{t!("Loading the crew", "Chargement de la Crew")}</span>
                        <Skeleton width="40%" height="1.5rem"/><Skeleton height="3rem"/><Skeleton height="3rem"/>
                    </div>
                }
                .into_any(),
                Phase::Failed(error) => view! {
                    <div class="empty" role="alert">
                        <h2>{t!("Could not load the crew", "Impossible de charger la Crew")}</h2>
                        <p>{error.message}</p>
                        <Button on:click=move |_| app.open.retry(&board.chat.state())>{common::TRY_AGAIN.get()}</Button>
                    </div>
                }
                .into_any(),
                Phase::Ready if is_empty.get() => view! {
                    <div class="empty">
                        <h2>{t!("No crew yet", "Pas encore de Crew")}</h2>
                        <p>{t!("When the agent calls subagents or starts a workflow, you see here who works and on what.", "Quand l’agent appelle des sous-agents ou lance un workflow, vous voyez ici qui travaille et sur quoi.")}</p>
                    </div>
                }
                .into_any(),
                Phase::Ready => view! {
                    <Top/>
                    <Show when=is_away>
                        <p class="crew-note" role="status">{t!("Connection lost. This is how it was.", "Connexion perdue. Voici le dernier état connu.")}</p>
                    </Show>
                    <Asks/>
                    <Body/>
                }
                .into_any(),
            }}
        </div>
    }
}

/// How many there are of each, the views, and the button that stops everybody.
#[component]
fn Top() -> impl IntoView {
    let board = Board::expect();
    let (app, crew) = (board.app, board.roster.crew);
    let counted = Memo::new(move |_| crew.with(counts));
    let sentence = move || {
        let now = counted.get();
        let all = [
            (now.work, t!("at work", "en cours")),
            (now.wait, t!("waiting", "en attente")),
            (now.need, words::needs(now.need)),
        ];
        let some: Vec<_> = all.into_iter().filter(|(count, _)| *count > 0).collect();
        if some.is_empty() {
            return t!("Nobody at work", "Personne au travail").into_any();
        }
        let part = |(at, (count, word)): (usize, (usize, &'static str))| {
            let comma = (at > 0).then_some(", ");
            view! { {comma}<strong>{count}</strong>" "{word} }
        };
        some.into_iter()
            .enumerate()
            .map(part)
            .collect_view()
            .into_any()
    };
    let can_stop = Memo::new(move |_| crew.with(|crew| stoppable(crew).len() > 1));
    let stop = move |_| {
        let stop = move || {
            for id in crew.with_untracked(stoppable) {
                let thread_id = board.chat.id();
                app.run(CrewStop { thread_id, id });
            }
        };
        app.ui.ask(
            Question::new(
                t!("Stop everybody?", "Tout arrêter ?"),
                t!("All subagents and workflows of this thread stop where they are. What they changed in files stays. The agent of the thread goes on.", "Tous les sous-agents et workflows de ce fil s’arrêtent là où ils en sont. Leurs modifications de fichiers restent. L’agent du fil continue."),
            ),
            vec![Choice::danger(t!("Stop all", "Tout arrêter"), stop)],
        );
    };
    let options = CrewView::ALL.iter().map(|view| (*view, view.label()));
    view! {
        <header class="crew-top">
            <h2 class="cut">{t!("Crew", "Crew")}</h2>
            <p class="crew-counts" role="status">{sentence}</p>
            <div class="crew-tools">
                <Segmented
                    label={t!("View", "Affichage")} options=options.collect() value=board.view
                    on_change=move |view| app.prefs.update(|prefs| prefs.crew_view = Some(view))
                />
                <Show when=move || can_stop.get() && board.chat.can_act()>
                    <Button size=Size::Sm on:click=stop>{t!("Stop all", "Tout arrêter")}</Button>
                </Show>
            </div>
        </header>
    }
}

/// What the panel shows under its top.
#[derive(Clone, PartialEq)]
enum Scene {
    List,
    Sides,
    Time,
    One(CrewId),
    Whole(CrewId),
}

fn scene(place: Place, view: CrewView, narrow: bool) -> Scene {
    match (place, view) {
        (Place::Work(id), _) => Scene::Whole(id),
        (Place::At(id), _) if narrow => Scene::One(id),
        (_, CrewView::Time) => Scene::Time,
        _ if narrow => Scene::List,
        _ => Scene::Sides,
    }
}

#[component]
fn Body() -> impl IntoView {
    let board = Board::expect();
    let crew = board.roster.crew;
    let scene = Memo::new(move |_| scene(board.place.get(), board.view.get(), board.narrow.get()));
    // The one chosen, or the first of the list, which then stays whatever moves in the list.
    let shown = Memo::new(move |before: Option<&Option<CrewId>>| {
        if let Some(id) = board.place.get().id() {
            return Some(order::job_id(&id.row));
        }
        let before = before.cloned().flatten();
        before
            .filter(|id| board.roster.has(id))
            .or_else(|| board.listed.with(first))
    });
    move || match scene.get() {
        Scene::List => view! { <div class="crew-scroll"><List shown=None/></div> }.into_any(),
        Scene::Sides => view! {
            <div class="crew-sides">
                <List shown/>
                <div class="crew-main">
                    {move || shown.get().map(|id| view! { <Shown id/> })}
                </div>
            </div>
        }
        .into_any(),
        Scene::Time => view! { <div class="crew-scroll"><Time/></div> }.into_any(),
        Scene::One(id) => {
            let is_member = id.index.is_some() || !untrack(|| board.roster.is_run(&id));
            view! {
                <Back/>
                <div class="crew-scroll">
                    {if is_member {
                        view! { <div class="crew-shown"><MemberCard id/></div> }.into_any()
                    } else {
                        view! { <Shown id/> }.into_any()
                    }}
                </div>
            }
            .into_any()
        }
        Scene::Whole(id) => {
            let title = crew.with_untracked(|crew| crew.member(&id).map(|m| m.title.clone()));
            view! {
                <Back/>
                <h3 class="crew-whole-name" dir="auto">{title}</h3>
                <div class="crew-whole"><Whole id/></div>
            }
            .into_any()
        }
    }
}

fn first(listed: &Listed) -> Option<CrewId> {
    let first = listed.open.first().or(listed.folded.first());
    first.map(|job| job.id.clone())
}

/// Says where it leads.
#[component]
fn Back() -> impl IntoView {
    let board = Board::expect();
    let crew = board.roster.crew;
    let to = Memo::new(move |_| {
        let up = board.up()?;
        let Some(id) = up.id() else {
            return Some(t!("Crew", "Crew").to_owned());
        };
        crew.with(|crew| {
            let member = crew.member(id).map(|member| member.title.clone());
            member.or_else(|| crew.run(&id.row).map(|run| run.name.clone()))
        })
    });
    let press = move |_| {
        board.back();
    };
    view! {
        <button type="button" class="crew-back" on:click=press>
            <Glyph icon=Icon::ChevronLeft/>
            <span class="unseen">{t!("Back to ", "Retour à ")}</span>
            <span class="truncate" dir="auto">{to}</span>
        </button>
    }
}

/// Arrows go through everybody, Escape goes back. Enter is the press of the button itself.
fn on_key(board: Board, event: &web_sys::KeyboardEvent) {
    let held = event.ctrl_key() || event.meta_key() || event.alt_key() || event.shift_key();
    if held || event.default_prevented() || event.is_composing() {
        return;
    }
    let key = event.key();
    if key == "Escape" {
        if !event.repeat() && board.back() {
            event.prevent_default();
        }
        return;
    }
    let Some(to) = neighbour(board, &key) else {
        return;
    };
    event.prevent_default();
    if to.closest(".crew-list").ok().flatten().is_some() {
        board.held.set(true);
    }
    crate::ui::refocus(Some(&to));
}

/// The member an arrow leads to from the one that has the focus.
fn neighbour(board: Board, key: &str) -> Option<web_sys::HtmlElement> {
    // not translated
    if !key.starts_with("Arrow") {
        return None;
    }
    let focused = crate::ui::focused()?;
    let mut lanes: Vec<Vec<web_sys::HtmlElement>> = board
        .find("[data-lane]")
        .iter()
        .map(|lane| crate::ui::motion::matching(lane, ".crew-item, .crew-folded"))
        .collect();
    if board.find(".crew-list").is_empty() {
        lanes.insert(0, Vec::new());
    }
    let from = lanes.iter().enumerate().find_map(|(lane, items)| {
        let at = items.iter().position(|item| *item == focused)?;
        Some((lane, at))
    })?;
    let counts: Vec<usize> = lanes.iter().map(Vec::len).collect();
    let stacked = !board.find(".crew-stacked").is_empty();
    let to = order::step(&counts, from, key, stacked)?;
    // The way back to the list is the way to the one that shows.
    let chosen = (to.0 == 0 && from.0 != 0)
        .then(|| {
            lanes[0]
                .iter()
                .find(|item| item.has_attribute("aria-current"))
        })
        .flatten();
    chosen.or_else(|| lanes[to.0].get(to.1)).cloned()
}

/// How many work or wait for the user, for the tab.
#[component]
pub fn AtWork(thread: ThreadId) -> impl IntoView {
    let crew = RwSignal::from(crate::app::use_app().open.open(&thread).crew);
    let busy = Memo::new(move |_| {
        let counts = crew.with(counts);
        (counts.work + counts.need, counts.need > 0)
    });
    move || {
        let (count, asks) = busy.get();
        (count > 0).then(|| {
            view! {
                <span class="panel-tab-count tabular" class:asks=asks>
                    {count}<span class="unseen">{t!(" at work", " en cours")}</span>
                </span>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_panel_shows_one_thing_at_a_time() {
        let id = order::job_id(&"a".into());
        let at = || Place::At(id.clone());
        let (workshop, time) = (CrewView::Workshop, CrewView::Time);
        assert!(scene(Place::All, workshop, false) == Scene::Sides);
        assert!(scene(at(), workshop, false) == Scene::Sides);
        assert!(scene(Place::All, workshop, true) == Scene::List);
        assert!(scene(at(), workshop, true) == Scene::One(id.clone()));
        assert!(scene(at(), time, false) == Scene::Time);
        assert!(scene(at(), time, true) == Scene::One(id.clone()));
        assert!(scene(Place::Work(id.clone()), time, false) == Scene::Whole(id.clone()));
    }
}
