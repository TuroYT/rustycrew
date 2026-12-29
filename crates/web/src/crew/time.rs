//! The second view: everybody along the hours, up to now.

use super::axis::{Axis, joined, steady};
use super::board::Board;
use super::member::MemberCard;
use super::order::{self, Column, Place, job_id};
use super::words;
use super::workshop::{Folded, Item};
use crate::clock::{full_date, local_offset, time_of_day};
use crate::net::Connection;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::*;

/// Members of a workflow in sight before the finished ones are folded.
const ROOM: usize = 12;
/// Most hours written over the bars.
const HOURS: usize = 5;
/// Room for an hour such as `12:30 AM`, and what is beside the bars in a wide panel, in pixels.
const HOUR_WIDTH: f64 = 76.0;
const NAMES: f64 = 340.0;
/// From there on the words of a bar end with it instead of starting with it.
const LATE: f64 = 62.0;

/// From where to where, in percent.
type Bar = (f64, f64);

/// The bar of a member. One that waits has the place of its phase after now.
fn bar_of(member: &CrewMember, columns: &[Column], axis: &Axis) -> Bar {
    let Some((from, to)) = words::span(member) else {
        let waiting = waiting_columns(columns);
        let own = |at: &usize| columns[*at].members.iter().any(|(id, _)| *id == member.id);
        let turn = waiting.iter().position(own).unwrap_or(0);
        return axis.later(turn, waiting.len());
    };
    let from = axis.at(from);
    (from, to.map_or(axis.end, |to| axis.at(to)).max(from))
}

fn run_bar(run: &CrewRun, axis: &Axis) -> Bar {
    let end = run.state.is_over().then_some(run.ended_at).flatten();
    (
        axis.at(run.created_at),
        end.map_or(axis.end, |end| axis.at(end)),
    )
}

fn waits(column: &Column) -> bool {
    let mut states = column.members.iter().map(|(_, state)| *state);
    states.any(|state| state == CrewState::Queued)
}

fn waiting_columns(columns: &[Column]) -> Vec<usize> {
    (0..columns.len())
        .filter(|at| waits(&columns[*at]))
        .collect()
}

/// Where each phase began, or its turn after now. Phases without anybody have no mark.
fn phase_marks(columns: &[Column], members: &[&CrewMember], axis: &Axis) -> Vec<(String, f64)> {
    let waiting = waiting_columns(columns);
    let began = |column: &Column| {
        let own = members
            .iter()
            .filter(|member| column.members.iter().any(|(id, _)| *id == member.id));
        own.filter_map(|member| words::span(member))
            .map(|span| span.0)
            .min()
    };
    let marks = columns.iter().enumerate().filter_map(|(at, column)| {
        let turn = waiting.iter().position(|waiting| *waiting == at);
        let place = began(column)
            .map(|from| axis.at(from))
            .or_else(|| Some(axis.later(turn?, waiting.len()).0))?;
        (!column.title.is_empty()).then(|| (column.title.clone(), place))
    });
    joined(marks.collect())
}

/// Everything that is drawn, for the length of the axis.
fn spans(crew: &Crew, shown: &[CrewId]) -> (Vec<(Millis, Option<Millis>)>, bool) {
    let mut spans = Vec::new();
    let mut later = false;
    for id in shown {
        if let Some(run) = crew.run(&id.row) {
            let end = run.state.is_over().then_some(run.ended_at).flatten();
            // The time between two members is work too.
            spans.push((run.created_at, end));
        }
        let own = crew.members.iter().filter(|member| member.id.row == id.row);
        for member in own {
            later |= member.state == CrewState::Queued;
            spans.extend(words::span(member));
        }
    }
    (spans, later)
}

#[component]
pub fn Time() -> impl IntoView {
    let board = Board::expect();
    let (app, crew, listed) = (board.app, board.roster.crew, board.listed);
    let fold = board.chat.fold("crew finished", false); // not translated
    // In the order they began, as one reads.
    let order = move |jobs: &[order::Job]| -> Vec<(CrewId, bool)> {
        let mut jobs: Vec<_> = jobs.iter().collect();
        jobs.sort_by_key(|job| (job.is_run, job.started_at));
        jobs.iter()
            .map(|job| (job.id.clone(), job.is_run))
            .collect()
    };
    let open = Memo::new(move |_| listed.with(|listed| order(&listed.open)));
    let folded = Memo::new(move |_| {
        let shows = fold.open.get();
        listed.with(|listed| {
            if shows {
                order(&listed.folded)
            } else {
                Vec::new()
            }
        })
    });
    let ended = Memo::new(move |_| {
        listed.with(|listed| words::ended(listed.folded.iter().map(|job| job.state)))
    });
    let second = app.clock.each_second();
    let axis = Memo::new(move |before: Option<&(Axis, Millis)>| {
        let is_live = app.net.status.get() == Connection::Live;
        let shown = open.get().into_iter().chain(folded.get());
        let shown: Vec<CrewId> = shown.map(|(id, _)| id).collect();
        let (spans, later) = crew.with(|crew| spans(crew, &shown));
        let first = spans.iter().map(|(from, _)| *from).min();
        let now = match before.filter(|_| !is_live) {
            Some((_, now)) => *now,
            None => second.get(),
        };
        let shown_now = steady(first.unwrap_or(now), now);
        (Axis::new(&spans, shown_now, later), shown_now)
    });
    let axis = Memo::new(move |_| axis.with(|(axis, _)| axis.clone()));
    let job = move |(id, is_run): (CrewId, bool)| {
        if is_run {
            view! { <Run row=id.row axis/> }.into_any()
        } else {
            view! { <Row id columns=Memo::new(|_| Vec::new()) axis/> }.into_any()
        }
    };
    view! {
        <div class="crew-time" data-lane="">
            <Hours axis/>
            <For each=move || open.get() key=Clone::clone children=job/>
            <Show when=move || ended.with(|ended| !ended.is_empty())>
                <Folded text=ended open=fold.open on_toggle=move |()| fold.toggle()/>
            </Show>
            <For each=move || folded.get() key=Clone::clone children=job/>
        </div>
    }
}

/// The hours, the time when nobody worked, and now.
#[component]
fn Hours(axis: Memo<Axis>) -> impl IntoView {
    let board = Board::expect();
    let format = board.app.prefs.memo(|prefs| prefs.time_format);
    let marks = move || {
        let beside = if board.narrow.get() { 40.0 } else { NAMES };
        let room = (board.width.get() - beside).max(HOUR_WIDTH);
        let apart = HOUR_WIDTH / room * 100.0;
        let offset = local_offset(crate::clock::now());
        let marks = axis.with(|axis| axis.marks(offset, HOURS, apart));
        let mark = |(moment, at): (Millis, f64)| {
            let format = format.get();
            view! {
                <span class="crew-hour tabular" style:left=format!("{at}%") data-tip=full_date(moment, format)>
                    {time_of_day(moment, format)}
                </span>
            }
        };
        marks.into_iter().map(mark).collect_view()
    };
    let gaps = move || {
        let gap = |(from, to, lasted): super::axis::Gap| {
            view! {
                <span
                    class="crew-gap" style:left=format!("{from}%") style:width=format!("{}%", to - from)
                    data-tip=t!(
                        format!("Nobody worked for {}", words::duration(lasted)),
                        format!("Personne n’a travaillé pendant {}", words::duration(lasted))
                    )
                ></span>
            }
        };
        axis.with(Axis::gaps).into_iter().map(gap).collect_view()
    };
    view! {
        <div class="crew-hours" aria-hidden="true">
            {marks}
            {gaps}
            <span class="crew-line" style:left=move || format!("{}%", axis.with(|axis| axis.end))>
                <span>{t!("now", "maintenant")}</span>
            </span>
        </div>
    }
}

/// A member, or a workflow that called nobody, and its bar.
#[component]
fn Row(id: CrewId, columns: Memo<Vec<Column>>, axis: Memo<Axis>) -> impl IntoView {
    let board = Board::expect();
    let crew = board.roster.crew;
    let own = StoredValue::new(id.clone());
    let member = board.roster.member(&id);
    let bar = Memo::new(move |before: Option<&Bar>| {
        axis.with(|axis| match member {
            Some(member) => {
                Some(member.with(|member| columns.with(|all| bar_of(member, all, axis))))
            }
            None => own.with_value(|id| crew.with(|crew| Some(run_bar(crew.run(&id.row)?, axis)))),
        })
        .or(before.copied())
        .unwrap_or_default()
    });
    let is_open = Memo::new(move |_| {
        let place = board.place.get();
        own.with_value(|id| place.id() == Some(id)) && !board.narrow.get()
    });
    let press = move |()| {
        board.go(if is_open.get_untracked() {
            Place::All
        } else {
            Place::At(own.get_value())
        });
    };
    view! {
        <div
            class="crew-span" class:crew-late=move || { bar.get().0 > LATE }
            style=move || {
                let (from, to) = bar.get();
                format!("--from:{from:.3}%;--to:{to:.3}%")
            }
        >
            <Item id class="crew-bar-row" chosen=is_open on_press=press>
                <span class="crew-bar"></span>
            </Item>
        </div>
        <Show when=move || is_open.get() && member.is_some()>
            <MemberCard id=own.get_value()/>
        </Show>
    }
}

#[component]
fn Run(row: ItemId, axis: Memo<Axis>) -> impl IntoView {
    let board = Board::expect();
    let crew = board.roster.crew;
    // not translated
    let fold = board.chat.fold(&format!("crew {row} finished"), false);
    let own = StoredValue::new(row.clone());
    let columns = Memo::new(move |_| {
        own.with_value(|row| {
            crew.with(|crew| {
                let members: Vec<&CrewMember> = crew.members_of(row).collect();
                crew.run(row).map(|run| order::columns(run, &members))
            })
        })
        .unwrap_or_default()
    });
    let marks = Memo::new(move |_| {
        axis.with(|axis| {
            columns.with(|columns| {
                own.with_value(|row| {
                    crew.with(|crew| {
                        let members: Vec<&CrewMember> = crew.members_of(row).collect();
                        phase_marks(columns, &members, axis)
                    })
                })
            })
        })
    });
    let shown = Memo::new(move |_| {
        columns.with(|columns| {
            let members: Vec<(CrewId, CrewState)> = columns
                .iter()
                .flat_map(|column| column.members.clone())
                .collect();
            let place = board.place.get();
            let room = if fold.open.get() { usize::MAX } else { ROOM };
            order::fold(&members, room, place.id())
        })
    });
    let hidden = Memo::new(move |_| {
        columns.with(|columns| {
            let all: Vec<_> = columns.iter().flat_map(|c| c.members.clone()).collect();
            let fold = order::fold(&all, ROOM, None);
            words::list(&[
                (fold.finished.len(), words::finished(fold.finished.len())),
                (fold.waiting.len(), t!("more waiting", "autres en attente")),
            ])
        })
    });
    let name = Memo::new(move |_| {
        own.with_value(|row| crew.with(|crew| crew.run(row).map(|run| run.name.clone())))
    });
    let progress = Memo::new(move |_| {
        columns.with(|columns| {
            let states = columns.iter().flat_map(|column| &column.members);
            let over = states.clone().filter(|(_, state)| state.is_over()).count();
            let all = states.count();
            (all > 0).then(|| {
                t!(
                    format!("{over} of {all} finished"),
                    format!("{over} sur {all} terminés")
                )
            })
        })
    });
    view! {
        <section class="crew-time-run">
            <Show
                when=move || progress.with(Option::is_some)
                fallback=move || view! { <Row id=job_id(&own.get_value()) columns axis/> }
            >
                <h4><span dir="auto">{name}</span><span class="muted">{progress}</span></h4>
                <Show when=move || marks.with(|marks| !marks.is_empty())>
                    <div class="crew-marks">
                        {move || marks.get().into_iter().map(|(title, at)| {
                            view! { <span dir="auto" style:left=format!("{at}%")>{title}</span> }
                        }).collect_view()}
                    </div>
                </Show>
                <For each=move || shown.with(|fold| fold.shown.clone()) key=Clone::clone let:id>
                    <Row id columns axis/>
                </For>
                <Show when=move || hidden.with(|hidden| !hidden.is_empty())>
                    <Folded text=hidden open=fold.open on_toggle=move |()| fold.toggle()/>
                </Show>
            </Show>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Millis = 3_600_000;

    fn crew() -> Crew {
        let member = |index, phase, state, started_at| CrewMember {
            phase: Some(phase),
            state,
            started_at,
            ended_at: (state == CrewState::Done).then_some(HOUR),
            ..CrewMember::new(
                CrewId {
                    row: "r".into(),
                    index: Some(index),
                },
                index.to_string(),
                0,
            )
        };
        let phase = |index, title: &str| CrewPhase {
            index,
            title: title.into(),
        };
        Crew {
            runs: vec![CrewRun {
                phases: vec![phase(0, "Make"), phase(1, "Review"), phase(2, "Finish")],
                ..CrewRun::new("r".into(), "r", 0)
            }],
            members: vec![
                member(0, 0, CrewState::Done, Some(0)),
                member(1, 1, CrewState::Running, Some(HOUR)),
                member(2, 2, CrewState::Queued, None),
            ],
        }
    }

    #[test]
    fn bars_end_with_the_work_or_now() {
        let crew = crew();
        let (spans, later) = spans(&crew, &[job_id(&"r".into())]);
        assert_eq!((spans.len(), later), (3, true));
        let axis = Axis::new(&spans, 2 * HOUR, later);
        let members: Vec<&CrewMember> = crew.members.iter().collect();
        let columns = order::columns(&crew.runs[0], &members);
        let bars: Vec<Bar> = members.iter().map(|m| bar_of(m, &columns, &axis)).collect();
        assert_eq!(bars[0], (0.0, axis.end / 2.0));
        assert_eq!(bars[1], (axis.end / 2.0, axis.end));
        assert!(bars[2].0 > axis.end && bars[2].1 <= 100.0);
        assert_eq!(run_bar(&crew.runs[0], &axis), (0.0, axis.end));

        let marks = phase_marks(&columns, &members, &axis);
        let names: Vec<&str> = marks.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["Make", "Review", "Finish"]);
        assert_eq!(marks[2].1, bars[2].0);
    }

    #[test]
    fn nobody_makes_no_bars() {
        assert_eq!(
            spans(&Crew::default(), &[job_id(&"r".into())]),
            (vec![], false)
        );
        assert_eq!(spans(&crew(), &[]), (vec![], false));
    }
}
