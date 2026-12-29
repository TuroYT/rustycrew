//! The first view: everybody on the left, and on the right the phases of a workflow side by
//! side, or a subagent by itself.

use super::board::{Board, name_of};
use super::entry::{Entry, slug};
use super::member::{MemberCard, Told};
use super::order::{self, Column, Fold, Place, ROOM};
use super::words;
use crate::ui::{Button, Glyph, Icon, Size};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::CrewStop;
use rustycrew_proto::*;

/// A button that shows a member or a workflow.
#[component]
pub fn Item(
    id: CrewId,
    class: &'static str,
    #[prop(into)] chosen: Signal<bool>,
    #[prop(into)] on_press: Callback<()>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let roster = Board::expect().roster;
    let face = if untrack(|| roster.is_run(&id)) {
        Some(roster.run_face(&id.row))
    } else {
        roster.face(&id)
    };
    let own = id.clone();
    let tone = Memo::new(move |_| roster.tone(&own));
    face.map(|face| {
        view! {
            <button
                type="button" class=format!("crew-item {class}") data-crew=name_of(&id) data-tone=tone
                data-state=move || face.with(|face| slug(face.state))
                aria-current=move || chosen.get().then_some("true")
                on:click=move |_| on_press.run(())
            >
                <Entry face/>
                {children.map(|children| children())}
            </button>
        }
    })
}

/// A line that stands for many, and opens.
#[component]
pub fn Folded(
    #[prop(into)] text: Signal<String>,
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] on_toggle: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            type="button" class="crew-folded"
            aria-expanded=move || if open.get() { "true" } else { "false" }
            on:click=move |_| on_toggle.run(())
        >
            {text}
            <span class="chevron" class:open=open><Glyph icon=Icon::ChevronRight/></span>
        </button>
    }
}

/// Everybody. `shown` is on the right of it.
#[component]
pub fn List(#[prop(into)] shown: Signal<Option<CrewId>>) -> impl IntoView {
    let board = Board::expect();
    let (listed, held) = (board.listed, board.held);
    let fold = board.chat.fold("crew finished", false); // not translated
    let row = move |id: CrewId| {
        let own = StoredValue::new(id.clone());
        let chosen = Memo::new(move |_| {
            shown.with(|shown| own.with_value(|own| shown.as_ref() == Some(own)))
        });
        let go = move |()| board.go(Place::At(own.get_value()));
        view! { <Item id class="crew-row" chosen on_press=go/> }
    };
    let ids =
        |jobs: &[order::Job]| -> Vec<CrewId> { jobs.iter().map(|job| job.id.clone()).collect() };
    let open = move || listed.with(|listed| ids(&listed.open));
    let folded = move || listed.with(|listed| ids(&listed.folded));
    let ended = Memo::new(move |_| {
        listed.with(|listed| words::ended(listed.folded.iter().map(|job| job.state)))
    });
    view! {
        <div
            class="crew-list" role="group" aria-label={t!("Everybody", "Tout le monde")} data-lane=""
            on:pointerenter=move |event| held.set(event.pointer_type() == "mouse")
            on:pointerleave=move |_| held.set(false)
            on:focusout=move |_| held.set(false)
        >
            <For each=open key=Clone::clone children=row/>
            <Show when=move || ended.with(|ended| !ended.is_empty())>
                <Folded text=ended open=fold.open on_toggle=move |()| fold.toggle()/>
                <Show when=move || fold.open.get()>
                    <For each=folded key=Clone::clone children=row/>
                </Show>
            </Show>
        </div>
    }
}

/// A workflow or a subagent, with all there is to say about it.
#[component]
pub fn Shown(id: CrewId) -> impl IntoView {
    let board = Board::expect();
    let job = StoredValue::new(id.clone());
    let is_run = Memo::new(move |_| job.with_value(|job| board.roster.is_run(job)));
    move || {
        let id = id.clone();
        if is_run.get() {
            view! { <Run row=id.row/> }.into_any()
        } else {
            view! { <div class="crew-shown"><MemberCard id/></div> }.into_any()
        }
    }
}

#[component]
fn Run(row: ItemId) -> impl IntoView {
    let board = Board::expect();
    let (app, crew) = (board.app, board.roster.crew);
    let own = StoredValue::new(row.clone());
    let run = Memo::new(move |_| own.with_value(|row| crew.with(|crew| crew.run(row).cloned())));
    let columns = Memo::new(move |_| {
        crew.with(|crew| {
            own.with_value(|row| {
                let members: Vec<&CrewMember> = crew.members_of(row).collect();
                crew.run(row).map(|run| order::columns(run, &members))
            })
        })
        .unwrap_or_default()
    });
    // The one chosen, or whoever is worth looking at, until they are done.
    let chosen = Memo::new(move |before: Option<&Option<CrewId>>| {
        let place = board.place.get();
        let asked = place.id().filter(|id| id.index.is_some());
        if let Some(id) = asked.filter(|id| own.with_value(|row| id.row == *row)) {
            return Some(id.clone());
        }
        crew.with(|crew| {
            let before = before.and_then(Option::as_ref);
            let stays = |id: &&CrewId| crew.member(id).is_some_and(|m| !m.state.is_over());
            before.filter(stays).cloned().or_else(|| {
                own.with_value(|row| {
                    let members: Vec<&CrewMember> = crew.members_of(row).collect();
                    order::lead(&members)
                })
            })
        })
    });
    let title = Memo::new(move |_| run.with(|run| run.as_ref().map(|run| run.name.clone())));
    let about = Memo::new(move |_| run.with(|run| run.as_ref().and_then(|run| run.about.clone())));
    let can_stop = Memo::new(move |_| run.with(|run| run.as_ref().is_some_and(|r| r.can_stop)));
    let result = Memo::new(move |_| {
        run.with(|run| {
            let run = run.as_ref()?;
            Some((run.state, run.result.clone()?))
        })
    });
    let stop = move |_| {
        app.run(CrewStop {
            thread_id: board.chat.id(),
            id: order::job_id(&own.get_value()),
        });
    };
    let count = Memo::new(move |_| columns.with(Vec::len));
    let is_wide = Memo::new(move |_| board.fits(count.get()));
    view! {
        <div class="crew-shown" class:crew-stacked=move || !is_wide.get()>
            <header class="crew-run-head">
                <h3 class="crew-run-name" dir="auto">{title}</h3>
                {move || about.get().map(|about| view! { <p class="muted" dir="auto">{about}</p> })}
                <Show when=move || can_stop.get() && board.chat.can_act()>
                    <Button size=Size::Sm on:click=stop>{t!("Stop", "Arrêter")}</Button>
                </Show>
            </header>
            {move || result.get().map(|(state, text)| {
                // not translated
                let key = format!("crew {} result", own.get_value());
                let title = if state == CrewState::Failed {
                    t!("Why it failed", "Pourquoi l’échec")
                } else {
                    t!("What came of it", "Résultat")
                };
                view! { <Told title text key open=state == CrewState::Failed/> }
            })}
            <Show
                when=move || { count.get() > 0 }
                fallback=|| view! { <p class="muted">{t!("Nobody was called yet.", "Personne n’a encore été appelé.")}</p> }
            >
                <div class="crew-phases" style:--phases=move || count.get().to_string()>
                    <For each=move || 0..count.get() key=|at| *at let:at>
                        <Phase row=own.get_value() at columns chosen is_wide/>
                    </For>
                </div>
            </Show>
            {move || chosen.get().filter(|_| !board.narrow.get()).map(|id| view! { <MemberCard id/> })}
        </div>
    }
}

#[component]
fn Phase(
    row: ItemId,
    at: usize,
    columns: Memo<Vec<Column>>,
    chosen: Memo<Option<CrewId>>,
    is_wide: Memo<bool>,
) -> impl IntoView {
    let board = Board::expect();
    let read = move |read: fn(&Column) -> bool| {
        Memo::new(move |_| columns.with(|all| all.get(at).is_some_and(read)))
    };
    let is_now = read(|column| column.is_now);
    let is_over = read(Column::is_over);
    let title = Memo::new(move |_| {
        columns.with(|all| all.get(at).map(|c| c.title.clone()).unwrap_or_default())
    });
    let key = |what: &str| format!("crew {row} {at} {what}");
    let shows = board.chat.fold(
        &key("phase"),
        Signal::derive(move || is_now.get() || !is_over.get()),
    );
    let (past, next) = (
        board.chat.fold(&key("finished"), false),
        board.chat.fold(&key("waiting"), false),
    );
    let fold = Memo::new(move |_| {
        // Nobody is picked out for the reader where only one thing shows.
        let chosen = chosen.get().filter(|_| !board.narrow.get());
        columns.with(|all| {
            all.get(at)
                .map(|column| order::fold(&column.members, ROOM, chosen.as_ref()))
                .unwrap_or_default()
        })
    });
    let count = Memo::new(move |_| columns.with(|all| all.get(at).map_or(0, |c| c.members.len())));
    let summary = Memo::new(move |_| {
        columns.with(|all| {
            all.get(at)
                .map(|column| words::states(column.members.iter().map(|(_, state)| *state)))
                .unwrap_or_default()
        })
    });
    let heading = move || {
        if is_wide.get() {
            return view! {
                <span class="crew-phase-name">
                    <span class="truncate" dir="auto">{title}</span>
                    <Show when=move || { count.get() > ROOM }>
                        <span class="tabular">{count}</span>
                    </Show>
                </span>
            }
            .into_any();
        }
        view! {
            <button
                type="button" class="crew-phase-name" aria-expanded=move || shows.expanded()
                on:click=move |_| shows.toggle()
            >
                <span class="chevron" class:open=move || shows.open.get()><Glyph icon=Icon::ChevronRight/></span>
                <span class="truncate" dir="auto">{title}</span>
                <span class="crew-phase-count">{summary}</span>
            </button>
        }
        .into_any()
    };
    let plate = move |id: CrewId| {
        let own = StoredValue::new(id.clone());
        let is_chosen = Memo::new(move |_| {
            let one_thing = board.narrow.get();
            chosen.with(|chosen| own.with_value(|own| !one_thing && chosen.as_ref() == Some(own)))
        });
        let go = move |()| board.go(Place::At(own.get_value()));
        view! { <Item id class="crew-plate" chosen=is_chosen on_press=go/> }
    };
    let part = move |read: fn(&Fold) -> &Vec<CrewId>| fold.with(|fold| read(fold).clone());
    let ended = Memo::new(move |_| fold.with(|fold| fold.finished.len()));
    let waiting = Memo::new(move |_| fold.with(|fold| fold.waiting.len()));
    let shows_members = move || is_wide.get() || shows.open.get() || title.with(String::is_empty);
    view! {
        <section class="crew-phase" class:crew-phase-now=is_now>
            <Show when=move || !title.with(String::is_empty)><h4>{heading}</h4></Show>
            <Show when=shows_members>
                <div class="crew-members" data-lane="">
                    <Show when=move || { ended.get() > 0 }>
                        <Folded
                            text=Signal::derive(move || {
                                let ended = ended.get();
                                let word = words::finished(ended);
                                format!("{ended} {word}")
                            })
                            open=past.open on_toggle=move |()| past.toggle()
                        />
                        <Show when=move || past.open.get()>
                            <For each=move || part(|fold| &fold.finished) key=Clone::clone children=plate/>
                        </Show>
                    </Show>
                    <For each=move || part(|fold| &fold.shown) key=Clone::clone children=plate/>
                    <Show when=move || { waiting.get() > 0 }>
                        <Folded
                            text=Signal::derive(move || t!(
                                format!("{} more waiting", waiting.get()),
                                format!("{} autres en attente", waiting.get())
                            ))
                            open=next.open on_toggle=move |()| next.toggle()
                        />
                        <Show when=move || next.open.get()>
                            <For each=move || part(|fold| &fold.waiting) key=Clone::clone children=plate/>
                        </Show>
                    </Show>
                    <Show when=move || count.get() == 0>
                        <p class="crew-nobody">{t!("Nobody yet", "Personne pour l’instant")}</p>
                    </Show>
                </div>
            </Show>
        </section>
    }
}
