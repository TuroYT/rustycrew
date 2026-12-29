//! The usage window: cost and tokens by agent and time, and the limits of subscriptions.
//! Styles: `styles/usage.css`.

pub(crate) mod data;
mod resets;

use crate::app::{App, use_app};
use crate::clock::{full_date, until};
use crate::layout::{Crumb, RouteModal};
use crate::prefs::UsageMetric;
use crate::ui::{
    Badge, BadgeKind, Button, Glyph, Icon, IconButton, Kind, MenuButton, MenuEntry, Segmented,
    Select, SelectOption, Size, Spinner, button_classes,
};
use data::{Chart, LimitState, Metric, Range, Slot};
use leptos::prelude::*;
use leptos::task::spawn_local;
use resets::Resets;
use rustycrew_i18n::{one, t};
use rustycrew_proto::rpc::UsageGet;
use rustycrew_proto::{AgentId, HistoryProgress, LimitWindow, UsageReport, UsageRow};
use std::time::Duration;

const WIDTH: f64 = 720.0;
const HEIGHT: f64 = 240.0;
const LEFT: f64 = 52.0;
const RIGHT: f64 = 8.0;
const TOP: f64 = 10.0;
const BOTTOM: f64 = 26.0;
const MAX_BAR: f64 = 40.0;

/// East-positive, as the server wants it. JavaScript counts west.
fn utc_offset_minutes() -> i32 {
    -(js_sys::Date::new_0().get_timezone_offset() as i32)
}

fn agent_name(app: App) -> impl Fn(&AgentId) -> String {
    move |id| {
        app.shell
            .agent(id)
            .map_or_else(|| id.to_string(), |agent| agent.name)
    }
}

/// Between two looks while past conversations are read.
const LOOK_AGAIN: Duration = Duration::from_secs(3);

/// What the server answered for one period, with the bars that period is cut into.
#[derive(Clone, Debug, Default, PartialEq)]
struct Loaded {
    report: UsageReport,
    slots: Vec<Slot>,
}

#[derive(Clone, Copy)]
struct Page {
    app: App,
    loaded: RwSignal<Option<Loaded>>,
    problem: RwSignal<Option<String>>,
    loading: RwSignal<bool>,
    /// Agents the user left out of the figures.
    hidden: RwSignal<Vec<AgentId>>,
    /// How the table is cut.
    cut: RwSignal<Cut>,
}

impl Page {
    fn range(self) -> Range {
        Range::of(self.app.prefs.with(|p| p.usage_period))
    }
}

/// Tokens and estimated cost by time, agent and model, and subscription limits. Data: `UsageGet`.
#[component]
pub fn Usage() -> impl IntoView {
    let app = use_app();
    let page = Page {
        app,
        loaded: RwSignal::new(None),
        problem: RwSignal::new(None),
        loading: RwSignal::new(false),
        hidden: RwSignal::new(Vec::new()),
        cut: RwSignal::new(Cut::Model),
    };
    // Only the newest request may fill the screen: an older one may answer late.
    let latest = StoredValue::new(0u32);
    let fetch = move |keep: bool| {
        let ticket = latest.get_value() + 1;
        latest.set_value(ticket);
        let (now, offset) = (crate::clock::now(), utc_offset_minutes());
        let range = page.range();
        if !keep {
            page.loaded.set(None);
        }
        page.problem.set(None);
        page.loading.set(true);
        let reply = app.net.call(UsageGet {
            since: range.since(now, offset),
            utc_offset_minutes: offset,
            bucket: range.bucket(),
        });
        spawn_local(async move {
            let result = reply.await;
            if latest.try_get_value() != Some(ticket) {
                return;
            }
            match result {
                Ok(report) => {
                    let slots = range.slots(&report.rows, now, offset);
                    let next = Some(Loaded { report, slots });
                    if page.loaded.try_with_untracked(|loaded| *loaded != next) == Some(true) {
                        let _ = page.loaded.try_set(next);
                    }
                }
                Err(error) => {
                    let _ = page.problem.try_set(Some(error.message));
                }
            }
            let _ = page.loading.try_set(false);
        });
    };
    let period = app.prefs.memo(|p| p.usage_period);
    Effect::new(move |previous: Option<()>| {
        period.get();
        untrack(|| fetch(false));
        previous.unwrap_or_default()
    });
    register_shortcuts(app);
    // While past conversations are read, the figures grow: look again in a moment.
    let reading = Memo::new(move |_| {
        page.loaded
            .with(|loaded| loaded.as_ref().and_then(|loaded| loaded.report.history))
    });
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let answered = RwSignal::new(0u32);
    Effect::new(move |_| {
        answered.track();
        if let Some(handle) = timer.get_value() {
            handle.clear();
        }
        if reading.get().is_some() {
            let again = move || {
                // A newer request would drop the answer of one that is still on its way.
                if !page.loading.get_untracked() {
                    fetch(true);
                }
                answered.update(|n| *n += 1);
            };
            timer.set_value(set_timeout_with_handle(again, LOOK_AGAIN).ok());
        }
    });
    on_cleanup(move || {
        if let Some(Some(handle)) = timer.try_get_value() {
            handle.clear();
        }
    });
    let loaded = Memo::new(move |_| page.loaded.with(Option::is_some));
    view! {
        <RouteModal label={t!("Usage", "Utilisation")}>
            <div class="modal-bar">
                <nav class="crumbs" aria-label={t!("Breadcrumb", "Fil d’Ariane")}><ol><Crumb>{t!("Usage", "Utilisation")}</Crumb></ol></nav>
                <Controls page refresh=move |()| fetch(true)/>
            </div>
            <div class="page-scroll topbar-fade">
                <div class="page page-expanded usage">
                    {move || page.problem.get().map(|message| view! {
                        <div class="usage-problem" role="alert">
                            <p class="form-error">{message}</p>
                            <Button on:click=move |_| fetch(true)>{t!("Try again", "Réessayer")}</Button>
                        </div>
                    })}
                    {move || reading.get().map(|progress| view! { <Reading progress/> })}
                    {move || match loaded.get() {
                        true => view! { <Report page/> }.into_any(),
                        false if page.problem.with(Option::is_some) => ().into_any(),
                        false => view! {
                            <p class="usage-loading" role="status">
                                <Spinner label={t!("Loading usage", "Chargement de l’utilisation")}/>
                                {t!("Loading usage", "Chargement de l’utilisation")}
                            </p>
                        }.into_any(),
                    }}
                </div>
            </div>
        </RouteModal>
    }
}

/// How far the count of past conversations is.
#[component]
fn Reading(progress: HistoryProgress) -> impl IntoView {
    let percent = data::percent(progress.done_bytes as f64 / progress.total_bytes.max(1) as f64);
    let size = |bytes: u64| {
        let number = data::compact(bytes as f64).replace('B', "G");
        t!(format!("{number}B"), format!("{number}o"))
    };
    view! {
        <div class="usage-reading" role="status">
            <p>
                <Spinner label={t!("Reading past conversations", "Lecture des anciennes conversations")}/>
                <span>{t!("Reading past conversations. The figures grow as it goes.", "Lecture des anciennes conversations. Les chiffres montent au fur et à mesure.")}</span>
                <span class="tabular">
                    {t!(
                        format!("{percent}% of {}", size(progress.total_bytes)),
                        format!("{percent} % de {}", size(progress.total_bytes))
                    )}
                </span>
            </p>
            <div
                class="usage-limit-bar" role="progressbar" aria-label={t!("Past conversations read", "Anciennes conversations lues")}
                aria-valuemin="0" aria-valuemax="100" aria-valuenow=percent
            >
                <span style=format!("width: {percent}%")></span>
            </div>
        </div>
    }
}

/// `c`, `t`, `l` and Ctrl+Shift+1 to 4 while the window is open.
fn register_shortcuts(app: App) {
    for (id, metric) in [
        ("usage.cost", UsageMetric::Cost),
        ("usage.tokens", UsageMetric::Tokens),
        ("usage.limits", UsageMetric::Limits),
    ] {
        app.commands
            .on(id, move || app.prefs.update(|p| p.usage_metric = metric));
    }
    for (id, range) in [
        ("usage.day", Range::Day),
        ("usage.week", Range::Week),
        ("usage.month", Range::Month),
        ("usage.quarter", Range::Quarter),
    ] {
        app.commands.on(id, move || {
            app.prefs.update(|p| p.usage_period = range.period())
        });
    }
}

/// Period, measure, providers and refresh, in the bar of the window.
#[component]
fn Controls(page: Page, #[prop(into)] refresh: Callback<()>) -> impl IntoView {
    let app = page.app;
    let periods: Vec<(Range, &'static str)> = Range::ALL.iter().map(|r| (*r, r.label())).collect();
    let metrics: Vec<(UsageMetric, &'static str)> =
        UsageMetric::ALL.iter().map(|m| (*m, m.label())).collect();
    let period = Signal::derive(move || page.range());
    let metric = app.prefs.memo(|p| p.usage_metric);
    let period_options = Signal::derive(|| {
        Range::ALL
            .iter()
            .map(|r| SelectOption::new(r.label(), r.label()))
            .collect::<Vec<_>>()
    });
    let metric_options = Signal::derive(|| {
        UsageMetric::ALL
            .iter()
            .map(|m| SelectOption::new(m.label(), m.label()))
            .collect::<Vec<_>>()
    });
    let agents = Memo::new(move |_| {
        let mut ids: Vec<AgentId> = page.loaded.with(|loaded| {
            loaded.as_ref().map_or_else(Vec::new, |loaded| {
                loaded
                    .report
                    .rows
                    .iter()
                    .map(|row| row.agent.clone())
                    .chain(loaded.report.limits.iter().map(|limit| limit.agent.clone()))
                    .collect()
            })
        });
        ids.sort();
        ids.dedup();
        ids
    });
    let provider_entries = move || {
        let name = agent_name(app);
        agents
            .get()
            .into_iter()
            .map(|id| {
                let shown = {
                    let id = id.clone();
                    Signal::derive(move || !page.hidden.with(|hidden| hidden.contains(&id)))
                };
                let toggle = id.clone();
                MenuEntry::item(name(&id), move || {
                    page.hidden
                        .update(|hidden| match hidden.iter().position(|a| *a == toggle) {
                            Some(at) => {
                                hidden.remove(at);
                            }
                            None => hidden.push(toggle.clone()),
                        });
                })
                .checked(shown)
                .stay()
                .into()
            })
            .collect::<Vec<_>>()
    };
    let refresh_label = Signal::derive(move || {
        if metric.get() == UsageMetric::Limits {
            t!("Refresh limits", "Actualiser les limites").to_owned()
        } else {
            t!("Refresh usage", "Actualiser l’utilisation").to_owned()
        }
    });
    view! {
        <div class="usage-controls">
            <div class="usage-segments">
                <Segmented
                    label={t!("Period", "Période")} options=periods value=period
                    on_change=move |range: Range| app.prefs.update(|p| p.usage_period = range.period())
                />
                <Segmented
                    label={t!("Measure", "Mesure")} options=metrics value=metric
                    on_change=move |next| app.prefs.update(|p| p.usage_metric = next)
                />
            </div>
            <div class="usage-selects">
                <Select
                    size=Size::Sm label={t!("Period", "Période")} options=period_options
                    value=Signal::derive(move || page.range().label().to_owned())
                    on_change=move |text: String| {
                        if let Some(range) = Range::ALL.into_iter().find(|r| r.label() == text) {
                            app.prefs.update(|p| p.usage_period = range.period());
                        }
                    }
                />
                <Select
                    size=Size::Sm label={t!("Measure", "Mesure")} options=metric_options
                    value=Signal::derive(move || metric.get().label().to_owned())
                    on_change=move |text: String| {
                        if let Some(next) = UsageMetric::ALL.iter().copied().find(|m| m.label() == text) {
                            app.prefs.update(|p| p.usage_metric = next);
                        }
                    }
                />
            </div>
            <Show when=move || agents.with(|agents| agents.len() > 1)>
                <MenuButton
                    label={t!("Providers", "Fournisseurs")} entries=provider_entries
                    class=button_classes(Kind::Ghost, Size::Sm)
                >
                    <Glyph icon=Icon::Bot/>
                    <span class="usage-providers">{t!("Providers", "Fournisseurs")}</span>
                    {move || {
                        let hidden = page.hidden.with(Vec::len);
                        (hidden > 0).then(|| view! { <Badge small=true kind=BadgeKind::Secondary>{hidden}</Badge> })
                    }}
                </MenuButton>
            </Show>
            <IconButton
                icon=Icon::RefreshCw label=refresh_label
                disabled=page.loading on:click=move |_| refresh.run(())
            />
        </div>
    }
}

/// The agents the user left in, for the figures and charts.
fn visible_rows(rows: &[UsageRow], hidden: &[AgentId]) -> Vec<UsageRow> {
    rows.iter()
        .filter(|row| !hidden.contains(&row.agent))
        .cloned()
        .collect()
}

#[component]
fn Report(page: Page) -> impl IntoView {
    let app = page.app;
    let metric = app.prefs.memo(|p| p.usage_metric);
    let slots = Memo::new(move |_| {
        page.loaded
            .with(|loaded| loaded.as_ref().map_or_else(Vec::new, |l| l.slots.clone()))
    });
    let rows = Memo::new(move |_| {
        page.loaded.with(|loaded| {
            let rows = loaded.as_ref().map_or(&[][..], |l| &l.report.rows);
            page.hidden.with(|hidden| visible_rows(rows, hidden))
        })
    });
    let limits = Memo::new(move |_| {
        page.loaded.with(|loaded| {
            page.hidden.with(|hidden| {
                loaded
                    .iter()
                    .flat_map(|l| &l.report.limits)
                    .filter(|limit| !hidden.contains(&limit.agent))
                    .cloned()
                    .collect::<Vec<_>>()
            })
        })
    });
    view! {
        {move || if metric.get() == UsageMetric::Limits {
            view! { <Limits app limits/> }.into_any()
        } else {
            let measure = if metric.get() == UsageMetric::Cost { Metric::Cost } else { Metric::Tokens };
            view! { <Spending page rows slots measure/> }.into_any()
        }}
    }
}

#[component]
fn Spending(
    page: Page,
    rows: Memo<Vec<UsageRow>>,
    slots: Memo<Vec<Slot>>,
    measure: Metric,
) -> impl IntoView {
    let app = page.app;
    let totals =
        Memo::new(move |_| slots.with(|slots| rows.with(|rows| data::totals(rows, slots))));
    // Without any reported cost a cost chart would be a flat line of zeros.
    let costed = Memo::new(move |_| totals.with(|t| t.cost.is_some()));
    let shown = Signal::derive(move || {
        if costed.get() {
            measure
        } else {
            Metric::Tokens
        }
    });
    let chart = Memo::new(move |_| {
        slots
            .with(|slots| rows.with(|rows| data::chart(rows, slots, shown.get(), &agent_name(app))))
    });
    let shares = Memo::new(move |_| {
        slots.with(|slots| rows.with(|rows| data::shares(rows, slots, shown.get())))
    });
    view! {
        <Show when=move || measure == Metric::Cost && !costed.get()>
            <p class="usage-note" role="status">
                {t!("No agent reported a cost in this period, so tokens are shown instead.", "Aucun agent n’a indiqué de coût sur cette période : les tokens sont affichés à la place.")}
            </p>
        </Show>
        <section class="usage-top">
            <div class="usage-figure">
                <Figure totals shown/>
                <Shares app shares shown/>
            </div>
            <ChartView chart slots metric=shown/>
        </section>
        <Totals totals/>
        <Breakdown page rows slots shown/>
        <p class="usage-note">
            {t!("Costs are estimates at API prices, reported by each agent. The files of past conversations hold no price, so what was done outside RustyCrew counts in tokens only. On a subscription you are billed differently, so costs are not what you pay.", "Les coûts sont des estimations aux prix de l’API, indiquées par chaque agent. Les fichiers des anciennes conversations ne contiennent aucun prix : ce qui a été fait hors de RustyCrew ne compte qu’en tokens. Avec un abonnement, la facturation est différente : ces coûts ne sont pas ce que vous payez.")}
        </p>
    }
}

/// The big number, and how many turns it covers.
#[component]
fn Figure(totals: Memo<data::Totals>, shown: Signal<Metric>) -> impl IntoView {
    let big = move || {
        totals.with(|t| match shown.get() {
            Metric::Cost => data::money(t.cost.unwrap_or(0.0)),
            Metric::Tokens => data::compact(t.processed() as f64),
        })
    };
    let line = move || {
        totals.with(|t| {
            let turns = if t.turns == 1 {
                t!("1 turn", "1 tour").to_owned()
            } else {
                let plural = if one(t.turns) { "" } else { "s" };
                t!(
                    format!("{} turns", t.turns),
                    format!("{} tour{plural}", t.turns)
                )
            };
            match (shown.get(), t.cost_partial) {
                (Metric::Cost, true) => t!(
                    format!("{turns} \u{b7} API estimate, a minimum"),
                    format!("{turns} \u{b7} estimation API, un minimum")
                ),
                (Metric::Cost, false) => t!(
                    format!("{turns} \u{b7} API estimate"),
                    format!("{turns} \u{b7} estimation API")
                ),
                (Metric::Tokens, _) => t!(
                    format!("{turns} \u{b7} tokens processed"),
                    format!("{turns} \u{b7} tokens traités")
                ),
            }
        })
    };
    view! {
        <div>
            <p class="usage-big tabular">{big}</p>
            <p class="usage-sub">{line}</p>
        </div>
    }
}

/// One bar per agent: its part of the whole.
#[component]
fn Shares(app: App, shares: Memo<Vec<data::Share>>, shown: Signal<Metric>) -> impl IntoView {
    view! {
        <ul class="usage-shares" aria-label={t!("Share of each agent", "Part de chaque agent")}>
            {move || {
                let metric = shown.get();
                shares
                    .get()
                    .into_iter()
                    .enumerate()
                    .map(|(at, share)| {
                        let class = series_class(at);
                        let percent = (share.fraction * 100.0).round() as u32;
                        let text = match metric {
                            Metric::Cost => t!(
                                format!(
                                    "{percent}% of cost \u{b7} {} tokens",
                                    data::compact(share.tokens as f64)
                                ),
                                format!(
                                    "{percent} % du coût \u{b7} {} tokens",
                                    data::compact(share.tokens as f64)
                                )
                            ),
                            Metric::Tokens => {
                                let cost = share.cost.map_or_else(
                                    || t!("no cost", "sans coût").to_owned(),
                                    data::money,
                                );
                                t!(
                                    format!("{percent}% of tokens \u{b7} {cost}"),
                                    format!("{percent} % des tokens \u{b7} {cost}")
                                )
                            }
                        };
                        let name = agent_name(app)(&share.agent);
                        view! {
                            <li class="usage-share">
                                <span class=format!("chart-key {class}") aria-hidden="true"></span>
                                <span class="usage-share-text">
                                    <span class="usage-share-name" dir="auto">{name}</span>
                                    <span class="usage-share-detail">{text}</span>
                                </span>
                                <span class="usage-share-bar" aria-hidden="true">
                                    <span class=class style=format!("width: {percent}%")></span>
                                </span>
                            </li>
                        }
                    })
                    .collect_view()
            }}
        </ul>
    }
}

fn series_class(at: usize) -> String {
    if at < data::MAX_SERIES {
        format!("series-{at}")
    } else {
        "series-other".to_owned()
    }
}

fn x_of(index: usize, count: usize) -> (f64, f64) {
    let slot = (WIDTH - LEFT - RIGHT) / count.max(1) as f64;
    let width = (slot * 0.72).min(MAX_BAR);
    (LEFT + slot * index as f64 + (slot - width) / 2.0, width)
}

/// Stacked bars, one per day or hour. Hovering or focusing a bar reads it out above the chart.
#[component]
fn ChartView(chart: Memo<Chart>, slots: Memo<Vec<Slot>>, metric: Signal<Metric>) -> impl IntoView {
    let hovered = RwSignal::new(None::<usize>);
    let title = move || {
        let every = slots.with(|slots| data::bar_words(slots).0);
        if metric.get() == Metric::Cost {
            t!(format!("{every} cost"), format!("Coût {every}"))
        } else {
            t!(
                format!("{every} processed tokens"),
                format!("Tokens traités {every}")
            )
        }
    };
    let readout = move || {
        chart.with(|chart| {
            let metric = metric.get();
            match hovered.get().and_then(|at| chart.bars.get(at)) {
                Some(bar) => {
                    let parts = bar
                        .parts
                        .iter()
                        .zip(&chart.series)
                        .filter(|(part, _)| **part > 0.0)
                        .map(|(part, series)| {
                            format!("{} {}", series.name, data::amount(*part, metric))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    let (when, total) = (bar.slot.long(), data::amount(bar.total, metric));
                    let stop = if parts.is_empty() { "" } else { ". " };
                    t!(
                        format!("{when}: {total}{stop}{parts}"),
                        format!("{when} : {total}{stop}{parts}")
                    )
                }
                None => {
                    let total: f64 = chart.bars.iter().map(|b| b.total).sum();
                    let total = data::amount(total, metric);
                    t!(format!("{total} in total"), format!("{total} au total"))
                }
            }
        })
    };
    let summary = move || {
        chart.with(|chart| {
            let total: f64 = chart.bars.iter().map(|b| b.total).sum();
            let (title, total) = (title(), data::amount(total, metric.get()));
            t!(
                format!("{title}, {total} in total"),
                format!("{title}, {total} au total")
            )
        })
    };
    view! {
        <figure class="usage-chart">
            <figcaption>
                <h2>{title}</h2>
                <p class="usage-readout" aria-live="off">{readout}</p>
            </figcaption>
            <svg viewBox=format!("0 0 {WIDTH} {HEIGHT}") role="img" aria-label=summary>
                <defs>
                    <pattern id="usage-hatch" width="4" height="4" patternUnits="userSpaceOnUse">
                        <path class="chart-hatch" d="M-1 1L1 -1M0 4L4 0M3 5L5 3"/>
                    </pattern>
                    <pattern id="usage-hatch-back" width="4" height="4" patternUnits="userSpaceOnUse">
                        <path class="chart-hatch" d="M-1 3L1 5M0 0L4 4M3 -1L5 1"/>
                    </pattern>
                </defs>
                {move || chart.with(|chart| chart_body(chart, metric.get(), hovered))}
            </svg>
        </figure>
    }
}

fn chart_body(
    chart: &Chart,
    metric: Metric,
    hovered: RwSignal<Option<usize>>,
) -> impl IntoView + use<> {
    let (top, step) = data::axis(chart.max);
    let plot = HEIGHT - TOP - BOTTOM;
    let y_of = move |value: f64| TOP + plot * (1.0 - value / top);
    let lines = (0..=((top / step).round() as usize))
        .map(|i| step * i as f64)
        .map(|value| {
            view! {
                <g>
                    <line class="chart-grid" x1=LEFT x2=WIDTH - RIGHT y1=y_of(value) y2=y_of(value)/>
                    <text class="chart-axis" x=LEFT - 8.0 y=y_of(value) dy="0.32em" text-anchor="end">
                        {data::amount(value, metric)}
                    </text>
                </g>
            }
        })
        .collect_view();
    let every = data::label_every(chart.bars.len());
    let count = chart.bars.len();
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
                    let class = if chart.series[at].other {
                        "chart-seg series-other".to_owned()
                    } else {
                        format!("chart-seg series-{at}")
                    };
                    view! { <rect class=class x=x y=from width=width height=(to - from).max(0.0)/> }
                })
                .collect_view();
            let label = (index % every == 0).then(|| {
                view! { <text class="chart-axis" x=x + width / 2.0 y=HEIGHT - 8.0 text-anchor="middle">{bar.slot.short()}</text> }
            });
            let slot = bar.slot.long();
            view! {
                <g
                    class="chart-bar" tabindex="0" role="img"
                    aria-label=t!(
                        format!("{slot}: {}", data::amount(bar.total, metric)),
                        format!("{slot} : {}", data::amount(bar.total, metric))
                    )
                    on:mouseenter=move |_| hovered.set(Some(index))
                    on:mouseleave=move |_| hovered.set(None)
                    on:focus=move |_| hovered.set(Some(index))
                    on:blur=move |_| hovered.set(None)
                >
                    <rect class="chart-hit" x=x - 2.0 y=TOP width=width + 4.0 height=plot/>
                    {segments}
                    {label}
                </g>
            }
        })
        .collect_view();
    view! { {lines}{bars} }
}

/// The five totals under the chart.
#[component]
fn Totals(totals: Memo<data::Totals>) -> impl IntoView {
    let cell = move |label: &'static str, value: Box<dyn Fn() -> String + Send + Sync>| {
        view! {
            <div>
                <dt>{label}</dt>
                <dd class="tabular">{move || value()}</dd>
            </div>
        }
    };
    view! {
        <section class="usage-section">
            <h2>{t!("Totals", "Totaux")}</h2>
            <dl class="usage-totals">
                {cell(t!("Processed tokens", "Tokens traités"), Box::new(move || totals.with(|t| data::compact(t.processed() as f64))))}
                {cell(t!("Cached input", "Entrée en cache"), Box::new(move || totals.with(|t| data::compact(t.tokens.cache_read as f64))))}
                {cell(t!("Uncached input", "Entrée hors cache"), Box::new(move || totals.with(|t| data::compact(t.uncached() as f64))))}
                {cell(t!("Output", "Sortie"), Box::new(move || totals.with(|t| data::compact(t.tokens.output as f64))))}
                {cell(t!("Cache savings", "Économies du cache"), Box::new(move || totals.with(|t| {
                    t.cache_share().map_or_else(
                        || t!("n/a", "n/d").to_owned(),
                        |share| t!(format!("{share}% of input"), format!("{share} % de l’entrée")),
                    )
                })))}
            </dl>
        </section>
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cut {
    Model,
    Time,
}

/// The same numbers as a table: by model, or by day or hour.
#[component]
fn Breakdown(
    page: Page,
    rows: Memo<Vec<UsageRow>>,
    slots: Memo<Vec<Slot>>,
    shown: Signal<Metric>,
) -> impl IntoView {
    let (app, cut) = (page.app, page.cut);
    // All of time turns from days to weeks as past conversations are read.
    let time_word = Memo::new(move |_| slots.with(|slots| data::bar_words(slots).1));
    let models = Memo::new(move |_| {
        slots.with(|slots| rows.with(|rows| data::breakdown(rows, slots, shown.get())))
    });
    let times =
        Memo::new(move |_| slots.with(|slots| rows.with(|rows| data::time_lines(rows, slots))));
    let unpriced = || view! { <Badge kind=BadgeKind::Outline small=true>{t!("Unpriced", "Sans prix")}</Badge> };
    let by_model = move || {
        let lines = models.get();
        if lines.is_empty() {
            return view! { <p class="usage-note">{t!("No activity in this window.", "Aucune activité sur cette période.")}</p> }.into_any();
        }
        let body = lines
            .into_iter()
            .enumerate()
            .map(|(at, line)| {
                let cost = line.usage.cost_usd.map(data::money);
                let agent = line.agent.clone();
                let model = if line.model.trim().is_empty() { t!("Unknown model", "Modèle inconnu").to_owned() } else { line.model };
                view! {
                    <tr>
                        <td class="num">{at + 1}</td>
                        <th scope="row">
                            <span class="mono" dir="auto">{model}</span>
                            <span class="usage-by" dir="auto">{move || agent_name(app)(&agent)}</span>
                        </th>
                        <td class="num">
                            {line.unpriced.then(unpriced)}
                            {cost.unwrap_or_else(|| t!("n/a", "n/d").to_owned())}
                        </td>
                        <td class="num">{data::compact(line.usage.total() as f64)}</td>
                    </tr>
                }
            })
            .collect_view();
        view! {
            <div class="table-scroll">
                <table class="usage-table">
                    <thead>
                        <tr>
                            <th scope="col" class="num">"#"</th>
                            <th scope="col">{t!("Model", "Modèle")}</th>
                            <th scope="col" class="num">{t!("Cost", "Coût")}</th>
                            <th scope="col" class="num">{t!("Tokens", "Tokens")}</th>
                        </tr>
                    </thead>
                    <tbody>{body}</tbody>
                </table>
            </div>
        }
        .into_any()
    };
    let by_time = move || {
        let lines = times.get();
        if lines
            .iter()
            .all(|line| line.tokens == 0 && line.cost.is_none())
        {
            return view! { <p class="usage-note">{t!("No activity in this window.", "Aucune activité sur cette période.")}</p> }.into_any();
        }
        let body = lines
            .into_iter()
            .map(|line| {
                view! {
                    <tr class:usage-idle=line.tokens == 0>
                        <th scope="row">{line.slot.long()}</th>
                        <td class="num">
                            {line.unpriced.then(unpriced)}
                            {line.cost.map_or_else(|| t!("n/a", "n/d").to_owned(), data::money)}
                        </td>
                        <td class="num">{data::compact(line.tokens as f64)}</td>
                    </tr>
                }
            })
            .collect_view();
        view! {
            <div class="table-scroll">
                <table class="usage-table">
                    <thead>
                        <tr>
                            <th scope="col">{move || time_word.get()}</th>
                            <th scope="col" class="num">{t!("Total", "Total")}</th>
                            <th scope="col" class="num">{t!("Tokens", "Tokens")}</th>
                        </tr>
                    </thead>
                    <tbody>{body}</tbody>
                </table>
            </div>
        }
        .into_any()
    };
    view! {
        <section class="usage-section">
            <div class="usage-section-head">
                <h2>{t!("Breakdown", "Détail")}</h2>
                <Segmented
                    label={t!("Usage breakdown", "Détail de l’utilisation")}
                    options=vec![(Cut::Model, t!("Model", "Modèle")), (Cut::Time, t!("Time", "Date"))]
                    value=cut on_change=move |next| cut.set(next)
                />
            </div>
            {move || match cut.get() {
                Cut::Model => by_model(),
                Cut::Time => by_time(),
            }}
        </section>
    }
}

#[component]
fn Limits(app: App, limits: Memo<Vec<LimitWindow>>) -> impl IntoView {
    view! {
        <Show
            when=move || !limits.with(Vec::is_empty)
            fallback=|| view! {
                <p class="usage-note usage-none">
                    {t!("No agent has reported a limit yet. Agents on a subscription report them while they work.", "Aucun agent n’a encore signalé de limite. Les agents sur abonnement les signalent pendant qu’ils travaillent.")}
                </p>
            }
        >
            <ul class="usage-limits">
                {move || {
                    limits
                        .get()
                        .into_iter()
                        .map(|limit| view! { <LimitRow limit app/> })
                        .collect_view()
                }}
            </ul>
        </Show>
        <Resets/>
    }
}

#[component]
fn LimitRow(limit: LimitWindow, app: App) -> impl IntoView {
    let show_used = app.prefs.memo(|p| p.usage_show_used);
    let used = limit.used;
    let (resets_at, updated_at, window_ms) = (limit.resets_at, limit.updated_at, limit.window_ms);
    let label =
        Memo::new(move |_| format!("{} \u{b7} {}", agent_name(app)(&limit.agent), limit.label));
    let state = move || data::limit_state(resets_at, app.clock.now.get());
    let percent = move || data::bar_percent(used, show_used.get());
    let reading = move || {
        if show_used.get() {
            t!(
                format!("{}% used", data::percent(used)),
                format!("{} % utilisés", data::percent(used))
            )
        } else {
            t!(
                format!("{}% left", 100 - data::percent(used)),
                format!("{} % restants", 100 - data::percent(used))
            )
        }
    };
    let left = move || data::window_left(resets_at, window_ms, app.clock.now.get());
    let status = move || {
        let now = app.clock.now.get();
        match (state(), resets_at) {
            (LimitState::Reset, _) => t!(
                "This window has reset since the last report, so the figure is out of date",
                "Cette période a été réinitialisée depuis le dernier relevé : le chiffre est périmé"
            )
            .to_owned(),
            (_, Some(at)) => {
                let date = full_date(at, app.prefs.with(|p| p.time_format));
                let left = until(now, at);
                t!(
                    format!("Resets {date} \u{b7} {left}"),
                    format!("Réinitialisation {date} \u{b7} {left}")
                )
            }
            (_, None) => t!(
                "No reset time reported",
                "Aucune heure de réinitialisation indiquée"
            )
            .to_owned(),
        }
    };
    let nearly_full = move || data::percent(used) >= 90;
    view! {
        <li class="usage-limit" class:usage-limit-stale=move || state() == LimitState::Reset>
            <div class="usage-limit-head">
                <span dir="auto">{label}</span>
                <span class="usage-limit-percent">
                    {move || nearly_full().then(|| view! { <Glyph icon=Icon::TriangleAlert/> })}
                    {reading}
                    {move || left().map(|left| {
                        let percent = (left * 100.0).round() as u32;
                        t!(
                            format!(" \u{b7} {percent}% of the window left"),
                            format!(" \u{b7} {percent} % de la période restante")
                        )
                    })}
                </span>
            </div>
            <div
                class="usage-limit-bar" role="progressbar" aria-label=label
                aria-valuemin="0" aria-valuemax="100" aria-valuenow=percent
            >
                <span style=move || format!("width: {}%", percent()) class:usage-limit-full=nearly_full></span>
                {move || left().map(|left| view! {
                    <i
                        class="usage-limit-pace" style=format!("inset-inline-start: {}%", data::pace_percent(left, show_used.get()))
                        data-tip={t!("The line is where even spending would be.", "La ligne montre où en serait une consommation régulière.")}
                    ></i>
                })}
            </div>
            <p class="note">
                {status}
                {move || {
                    let now = app.clock.now.get();
                    // Under a minute, `ago` has no number to give.
                    if now.saturating_sub(updated_at) < 60_000 {
                        t!(" \u{b7} Reported just now", " \u{b7} Relevé à l’instant").to_owned()
                    } else {
                        let age = crate::clock::ago(now, updated_at);
                        t!(
                            format!(" \u{b7} Reported {age} ago"),
                            format!(" \u{b7} Relevé il y a {age}")
                        )
                    }
                }}
            </p>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(agent: &str) -> UsageRow {
        UsageRow {
            day: "2026-12-23".into(),
            agent: agent.into(),
            model: "m".into(),
            turns: 1,
            usage: rustycrew_proto::TokenUsage::default(),
            unpriced: false,
        }
    }

    #[test]
    fn hidden_agents_leave_the_figures() {
        let rows = [row("claude"), row("codex"), row("claude")];
        assert_eq!(visible_rows(&rows, &[]).len(), 3);
        assert_eq!(visible_rows(&rows, &["codex".into()]).len(), 2);
        assert!(visible_rows(&rows, &["codex".into(), "claude".into()]).is_empty());
        assert!(visible_rows(&[], &["codex".into()]).is_empty());
    }

    #[test]
    fn the_first_five_series_have_a_colour_and_the_rest_share_one() {
        assert_eq!(series_class(0), "series-0");
        assert_eq!(series_class(data::MAX_SERIES - 1), "series-4");
        assert_eq!(series_class(data::MAX_SERIES), "series-other");
        assert_eq!(series_class(99), "series-other");
    }

    #[test]
    fn bars_stay_inside_the_plot_and_never_overlap() {
        for count in [0, 1, 2, 24, 25, 90, 400] {
            let mut end = LEFT;
            for index in 0..count {
                let (x, width) = x_of(index, count);
                assert!(width > 0.0 && width <= MAX_BAR);
                assert!(x >= end - 1e-9, "{count} bars, bar {index}");
                end = x + width;
            }
            assert!(end <= WIDTH - RIGHT + 1e-9);
        }
    }
}
