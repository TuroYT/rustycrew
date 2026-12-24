//! The usage screen. Styles: `styles/usage.css`.

pub(crate) mod data;

use crate::app::{App, use_app};
use crate::clock::{full_date, until};
use crate::layout::{Crumb, RouteModal};
use crate::ui::{Button, Glyph, Icon, IconButton, Segmented};
use data::{Chart, Day, Group, LimitState, Metric, Range, Totals};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::UsageGet;
use rustycrew_proto::{AgentId, LimitWindow, UsageBucket, UsageReport};

const WIDTH: f64 = 720.0;
const HEIGHT: f64 = 260.0;
const LEFT: f64 = 56.0;
const RIGHT: f64 = 8.0;
const TOP: f64 = 10.0;
const BOTTOM: f64 = 28.0;
const MAX_BAR: f64 = 56.0;

/// East-positive, as the server wants it. JavaScript counts west.
fn utc_offset_minutes() -> i32 {
    -(js_sys::Date::new_0().get_timezone_offset() as i32)
}

#[derive(Clone, Debug)]
enum Load {
    Loading,
    Ready { report: UsageReport, days: Vec<Day> },
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Chart,
    Table,
}

fn agent_name(app: App) -> impl Fn(&AgentId) -> String {
    move |id| {
        app.shell
            .agent(id)
            .map_or_else(|| id.to_string(), |agent| agent.name)
    }
}

/// Tokens and estimated cost by day, agent and model, and subscription limits. Data: `UsageGet`.
#[component]
pub fn Usage() -> impl IntoView {
    let app = use_app();
    let range = RwSignal::new(Range::Week);
    let metric = RwSignal::new(Metric::Cost);
    let group = RwSignal::new(Group::Agent);
    let shown = RwSignal::new(Shown::Chart);
    let load = RwSignal::new(Load::Loading);
    // Only the newest request may fill the screen: an older one may answer late.
    let latest = StoredValue::new(0u32);
    let fetch = move || {
        let ticket = latest.get_value() + 1;
        latest.set_value(ticket);
        let (now, offset) = (crate::clock::now(), utc_offset_minutes());
        let range = range.get_untracked();
        let days = range.window(now, offset);
        load.set(Load::Loading);
        let reply = app.net.call(UsageGet {
            since: range.since(now, offset),
            utc_offset_minutes: offset,
            bucket: UsageBucket::Day,
        });
        spawn_local(async move {
            let result = match reply.await {
                Ok(report) => Load::Ready { report, days },
                Err(error) => Load::Failed(error.message),
            };
            if latest.try_get_value() == Some(ticket) {
                let _ = load.try_set(result);
            }
        });
    };
    Effect::new(move |_| {
        range.track();
        fetch();
    });
    let periods: Vec<(Range, &'static str)> = Range::ALL.iter().map(|r| (*r, r.label())).collect();
    view! {
        <RouteModal label="Usage">
        <div class="modal-bar">
            <nav class="crumbs" aria-label="Breadcrumb"><ol><Crumb>"Usage"</Crumb></ol></nav>
            <div class="topbar-actions">
                <IconButton icon=Icon::RefreshCw label="Refresh usage" on:click=move |_| fetch()/>
            </div>
        </div>
        <div class="page-scroll topbar-fade">
        <div class="page page-expanded usage">
            <div class="usage-controls">
                <Segmented
                    label="Period" options=periods
                    value=range on_change=move |r| range.set(r)
                />
            </div>
            {move || match load.get() {
                Load::Loading => view! { <p class="usage-note" role="status">"Loading usage"</p> }.into_any(),
                Load::Failed(message) => view! {
                    <p class="form-error" role="alert">{message}</p>
                    <Button on:click=move |_| fetch()>"Try again"</Button>
                }.into_any(),
                Load::Ready { report, days } => view! {
                    <Report app report days range=range.get_untracked() metric group shown/>
                }.into_any(),
            }}
        </div>
        </div>
        </RouteModal>
    }
}

#[component]
fn Report(
    app: App,
    report: UsageReport,
    days: Vec<Day>,
    range: Range,
    metric: RwSignal<Metric>,
    group: RwSignal<Group>,
    shown: RwSignal<Shown>,
) -> impl IntoView {
    let totals = data::totals(&report.rows, &days);
    let empty = totals.turns == 0 && report.rows.iter().all(|row| row.usage.total() == 0);
    // Without any reported cost the cost chart would be a flat line of zeros.
    let costed = totals.cost.is_some();
    let rows = StoredValue::new(report.rows);
    let days = StoredValue::new(days);
    let active = Signal::derive(move || if costed { metric.get() } else { Metric::Tokens });
    let chart = Memo::new(move |_| {
        rows.with_value(|rows| {
            days.with_value(|days| {
                data::chart(rows, days, active.get(), group.get(), &agent_name(app))
            })
        })
    });
    let lines = rows.with_value(|rows| days.with_value(|days| data::breakdown(rows, days)));
    view! {
        <Summary totals=totals.clone() range/>
        {if empty {
            view! { <Empty/> }.into_any()
        } else {
            view! {
                <div class="usage-controls">
                    <Show when=move || costed>
                        <Segmented
                            label="Measure" options=vec![(Metric::Cost, "Cost"), (Metric::Tokens, "Tokens")]
                            value=metric on_change=move |m| metric.set(m)
                        />
                    </Show>
                    <Segmented
                        label="Group by" options=vec![(Group::Agent, "By agent"), (Group::Model, "By model")]
                        value=group on_change=move |g| group.set(g)
                    />
                    <Segmented
                        label="Show" options=vec![(Shown::Chart, "Chart"), (Shown::Table, "Table")]
                        value=shown on_change=move |s| shown.set(s)
                    />
                </div>
                <Show when=move || !costed>
                    <p class="usage-note">
                        "No agent reported a cost in this period, so only tokens are shown."
                    </p>
                </Show>
                {move || match shown.get() {
                    Shown::Chart => view! { <ChartView chart=chart.get() metric=active.get() range/> }.into_any(),
                    Shown::Table => view! { <TableView chart=chart.get() metric=active.get()/> }.into_any(),
                }}
                <Breakdown lines=lines.clone() app/>
            }
            .into_any()
        }}
        <Limits limits=report.limits app/>
        <p class="usage-note">
            "Costs are estimates at API prices, reported by each agent. If you use a subscription, it bills differently, so they are not what you pay. Tokens counted in the chart are those read and written; cached tokens are listed apart."
        </p>
    }
}

#[component]
fn Summary(totals: Totals, range: Range) -> impl IntoView {
    let cost = totals
        .cost
        .map_or_else(|| "Not reported".to_owned(), data::money);
    let tokens = &totals.tokens;
    view! {
        <dl class="usage-totals" aria-label=format!("Totals for the last {}", range.label())>
            <div>
                <dt>"Estimated cost"</dt>
                <dd>{cost}</dd>
                {totals.cost_partial.then(|| view! {
                    <p class="note">"Some turns reported no cost and are left out."</p>
                })}
            </div>
            <div>
                <dt>"Tokens read and written"</dt>
                <dd>{data::compact((tokens.input + tokens.output) as f64)}</dd>
                <p class="note">
                    {data::compact(tokens.input as f64)} " in, " {data::compact(tokens.output as f64)} " out"
                </p>
            </div>
            <div>
                <dt>"Cached tokens"</dt>
                <dd>{data::compact((tokens.cache_read + tokens.cache_write) as f64)}</dd>
                <p class="note">
                    {data::compact(tokens.cache_read as f64)} " read, " {data::compact(tokens.cache_write as f64)} " written"
                </p>
            </div>
            <div>
                <dt>"Turns"</dt>
                <dd>{totals.turns}</dd>
            </div>
        </dl>
    }
}

#[component]
fn Empty() -> impl IntoView {
    view! {
        <div class="empty usage-empty">
            <p>"No usage in this period."</p>
            <p class="note">
                "Usage is recorded when an agent finishes a turn. Start a thread, or pick a longer period."
            </p>
            <a class="button" href="/">"Start a thread"</a>
        </div>
    }
}

fn x_of(index: usize, count: usize) -> (f64, f64) {
    let slot = (WIDTH - LEFT - RIGHT) / count.max(1) as f64;
    let width = (slot * 0.7).min(MAX_BAR);
    (LEFT + slot * index as f64 + (slot - width) / 2.0, width)
}

/// Stacked bars, one per day. The table beside it holds the same numbers.
#[component]
fn ChartView(chart: Chart, metric: Metric, range: Range) -> impl IntoView {
    let (top, step) = data::axis(chart.max);
    let plot = HEIGHT - TOP - BOTTOM;
    let y_of = move |value: f64| TOP + plot * (1.0 - value / top);
    let lines: Vec<f64> = (0..=((top / step).round() as usize))
        .map(|i| step * i as f64)
        .collect();
    let every = data::label_every(chart.bars.len());
    let count = chart.bars.len();
    let summary = format!(
        "{} per day for the last {}, {} in total",
        if metric == Metric::Cost {
            "Estimated cost"
        } else {
            "Tokens"
        },
        range.label(),
        data::amount(chart.bars.iter().map(|b| b.total).sum(), metric),
    );
    let names: Vec<String> = chart.series.iter().map(|s| s.name.clone()).collect();
    let bars = chart
        .bars
        .iter()
        .enumerate()
        .map(|(index, bar)| {
            let (x, width) = x_of(index, count);
            let mut floor = 0.0;
            let segments = bar
                .parts
                .iter()
                .enumerate()
                .filter(|(_, part)| **part > 0.0)
                .map(|(at, part)| {
                    let (from, to) = (y_of(floor + part), y_of(floor));
                    floor += part;
                    let class = if chart.series[at].other { "chart-seg series-other".to_owned() } else { format!("chart-seg series-{at}") };
                    view! { <rect class=class x=x y=from width=width height=(to - from).max(0.0)/> }
                })
                .collect_view();
            let detail = bar
                .parts
                .iter()
                .zip(&names)
                .filter(|(part, _)| **part > 0.0)
                .map(|(part, name)| format!("{name} {}", data::amount(*part, metric)))
                .collect::<Vec<_>>()
                .join(", ");
            let tip = format!("{}: {}{}{detail}", bar.day.long(), data::amount(bar.total, metric), if detail.is_empty() { "" } else { ". " });
            let label = (index % every == 0).then(|| {
                view! { <text class="chart-axis" x=x + width / 2.0 y=HEIGHT - 8.0 text-anchor="middle">{bar.day.short()}</text> }
            });
            view! { <g class="chart-bar"><title>{tip}</title>{segments}{label}</g> }
        })
        .collect_view();
    view! {
        <figure class="chart">
            <div class="chart-scroll">
                <svg viewBox=format!("0 0 {WIDTH} {HEIGHT}") role="img" aria-label=summary>
                    {lines
                        .into_iter()
                        .map(|value| view! {
                            <g>
                                <line class="chart-grid" x1=LEFT x2=WIDTH - RIGHT y1=y_of(value) y2=y_of(value)/>
                                <text class="chart-axis" x=LEFT - 8.0 y=y_of(value) dy="0.32em" text-anchor="end">
                                    {data::amount(value, metric)}
                                </text>
                            </g>
                        })
                        .collect_view()}
                    {bars}
                </svg>
            </div>
            <Legend chart=chart.clone() metric/>
        </figure>
    }
}

#[component]
fn Legend(chart: Chart, metric: Metric) -> impl IntoView {
    view! {
        <ul class="chart-legend">
            {chart
                .series
                .iter()
                .enumerate()
                .map(|(at, series)| {
                    let class = if series.other { "chart-key series-other".to_owned() } else { format!("chart-key series-{at}") };
                    view! {
                        <li>
                            <span class=class aria-hidden="true"></span>
                            <span dir="auto">{series.name.clone()}</span>
                            <span class="chart-total">{data::amount(series.total, metric)}</span>
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
}

#[component]
fn TableView(chart: Chart, metric: Metric) -> impl IntoView {
    let head = chart
        .series
        .iter()
        .map(|s| view! { <th scope="col" class="num" dir="auto">{s.name.clone()}</th> })
        .collect_view();
    let body = chart
        .bars
        .iter()
        .rev()
        .map(|bar| {
            let cells = bar
                .parts
                .iter()
                .map(|part| view! { <td class="num">{data::amount(*part, metric)}</td> })
                .collect_view();
            view! {
                <tr>
                    <th scope="row">{bar.day.long()}</th>
                    {cells}
                    <td class="num">{data::amount(bar.total, metric)}</td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <div class="table-scroll">
            <table class="usage-table">
                <caption>{if metric == Metric::Cost { "Estimated cost per day" } else { "Tokens read and written per day" }}</caption>
                <thead><tr><th scope="col">"Day"</th>{head}<th scope="col" class="num">"Total"</th></tr></thead>
                <tbody>{body}</tbody>
            </table>
        </div>
    }
}

#[component]
fn Breakdown(lines: Vec<data::Line>, app: App) -> impl IntoView {
    let rows = lines
        .into_iter()
        .map(|line| {
            let cost = line.usage.cost_usd.map_or_else(|| "n/a".to_owned(), data::money);
            let agent = line.agent;
            view! {
                <tr>
                    <th scope="row" dir="auto">{move || agent_name(app)(&agent)}</th>
                    <td class="mono" dir="auto">{if line.model.is_empty() { "unknown".to_owned() } else { line.model }}</td>
                    <td class="num">{line.turns}</td>
                    <td class="num">{data::compact(line.usage.input as f64)}</td>
                    <td class="num">{data::compact(line.usage.output as f64)}</td>
                    <td class="num">{data::compact((line.usage.cache_read + line.usage.cache_write) as f64)}</td>
                    <td class="num">{cost}</td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <details class="usage-breakdown">
            <summary>"By agent and model"</summary>
            <div class="table-scroll">
                <table class="usage-table">
                    <thead>
                        <tr>
                            <th scope="col">"Agent"</th>
                            <th scope="col">"Model"</th>
                            <th scope="col" class="num">"Turns"</th>
                            <th scope="col" class="num">"In"</th>
                            <th scope="col" class="num">"Out"</th>
                            <th scope="col" class="num">"Cached"</th>
                            <th scope="col" class="num">"Est. cost"</th>
                        </tr>
                    </thead>
                    <tbody>{rows}</tbody>
                </table>
            </div>
        </details>
    }
}

#[component]
fn Limits(limits: Vec<LimitWindow>, app: App) -> impl IntoView {
    let body = if limits.is_empty() {
        view! {
            <p class="usage-note">
                "No agent has reported a limit yet. Agents on a subscription report them while they work."
            </p>
        }
        .into_any()
    } else {
        view! {
            <ul class="limits">
                {limits.into_iter().map(|limit| view! { <LimitRow limit app/> }).collect_view()}
            </ul>
        }
        .into_any()
    };
    view! {
        <section class="usage-limits">
            <h2>"Limits"</h2>
            {body}
        </section>
    }
}

#[component]
fn LimitRow(limit: LimitWindow, app: App) -> impl IntoView {
    let percent = data::percent(limit.used);
    let label = Memo::new(move |_| format!("{}, {}", agent_name(app)(&limit.agent), limit.label));
    let (resets_at, updated_at) = (limit.resets_at, limit.updated_at);
    let state = move || data::limit_state(resets_at, app.clock.now.get());
    let status = move || {
        let now = app.clock.now.get();
        match (state(), resets_at) {
            (LimitState::Reset, _) => {
                "This window has reset since the last report, so the figure is out of date."
                    .to_owned()
            }
            (_, Some(at)) => format!(
                "Resets {} ({})",
                full_date(at, app.prefs.with(|p| p.time_format)),
                until(now, at)
            ),
            (_, None) => "No reset time reported.".to_owned(),
        }
    };
    view! {
        <li class="limit" class:limit-stale=move || state() == LimitState::Reset>
            <div class="limit-head">
                <span dir="auto">{label}</span>
                <span class="limit-percent">
                    {(percent >= 90).then(|| view! { <Glyph icon=Icon::TriangleAlert/> })}
                    {format!("{percent}% used")}
                    {(percent >= 100).then_some(", limit reached")}
                </span>
            </div>
            <div class="limit-bar" role="progressbar" aria-label=label aria-valuemin="0" aria-valuemax="100" aria-valuenow=percent>
                <span style:width=format!("{percent}%") class:limit-full=(percent >= 90)></span>
            </div>
            <p class="note">
                {status}
                {move || match crate::clock::ago(app.clock.now.get(), updated_at).as_str() {
                    "now" => " Reported just now.".to_owned(),
                    age => format!(" Reported {age} ago."),
                }}
            </p>
        </li>
    }
}
