//! The list of all machines: in the sidebar, in its search and on the page of the account.

use super::rows::{FIRST, Found, Glimpse, Row, Standing, merge};
use super::search::search;
use super::{Fleet, Machine, address, begin};
use crate::app::use_app;
use crate::clock::{Ago, Elapsed, Timestamp};
use crate::connect::list::Follow;
use crate::fuzzy;
use crate::remote;
use crate::settings::controls::Block;
use crate::sidebar::search::marked;
use crate::sidebar::status::{mark, tone};
use crate::ui::{Glyph, Icon, Mark, Segmented, Spinner};
use leptos::prelude::*;
use rustycrew_i18n::{plural, t, tf};
use rustycrew_proto::{PRODUCT, Side, ThreadId};

/// This machine or all of them, above the list of the sidebar.
#[component]
pub fn Scope(fleet: Fleet) -> impl IntoView {
    let app = use_app();
    let all = app.prefs.memo(|prefs| prefs.all_machines);
    let choose = move |all| app.prefs.update(|prefs| prefs.all_machines = all);
    let waiting = Memo::new(move |_| fleet.waiting_elsewhere());
    view! {
        <div class="fleet-scope">
            <Segmented
                label={t!("Threads of", "Fils de")}
                options=vec![
                    (false, t!("This machine", "Cette machine")),
                    (true, t!("All machines", "Toutes les machines")),
                ]
                value=all on_change=choose
            />
        </div>
        <Show when=move || !all.get() && waiting.get() != 0>
            <button type="button" class="fleet-waiting" on:click=move |_| choose(true)>
                {move || {
                    let n = waiting.get();
                    plural!(
                        n,
                        ["{n} thread waits for you on another machine", "{n} threads wait for you on other machines"],
                        ["{n} fil vous attend sur une autre machine", "{n} fils vous attendent sur d’autres machines"]
                    )
                }}
            </button>
        </Show>
    }
}

/// In place of the list of the sidebar: the machines, then the threads of all of them.
#[component]
pub fn All(fleet: Fleet) -> impl IntoView {
    view! {
        <div class="fleet">
            <Machines fleet/>
            <List fleet/>
        </div>
    }
}

/// How things stand with each machine. A press on one shows its threads alone.
#[component]
fn Machines(fleet: Fleet) -> impl IntoView {
    view! {
        <ul class="fleet-machines" aria-label={t!("Machines", "Machines")}>
            <For each=move || fleet.machines() key=Machine::id children=move |machine| {
                let is_only = Memo::new(move |_| fleet.only.with(|only| only.as_ref() == Some(&machine.id())));
                let toggle = move |_| {
                    let only = (!is_only.get_untracked()).then(|| machine.id());
                    fleet.most.set(FIRST);
                    fleet.only.set(only);
                };
                view! {
                    <li class="fleet-machine">
                        <button
                            type="button" class="fleet-machine-name"
                            aria-pressed=move || if is_only.get() { "true" } else { "false" }
                            data-tip=t!("Show only this machine", "Afficher seulement cette machine")
                            on:click=toggle
                        >
                            <Glyph icon=Icon::Laptop/>
                            <span class="truncate" dir="auto">{move || machine.name.get()}</span>
                            <span class="fleet-standing"><InWords standing=machine.standing/></span>
                        </button>
                        <WayOut machine/>
                    </li>
                }
            }/>
        </ul>
    }
}

/// The state of a machine in a few words, the whole reason as a tooltip.
#[component]
fn InWords(standing: Memo<Standing>) -> impl IntoView {
    move || match standing.get() {
        Standing::Live => {
            view! { <span class="connected">{t!("Online", "En ligne")}</span> }.into_any()
        }
        Standing::Connecting => t!("Connecting", "Connexion").into_any(),
        Standing::NoNetwork => t!("No network here", "Pas de réseau ici").into_any(),
        Standing::Offline(Some(at)) => {
            view! { {t!("Offline since ", "Hors ligne depuis : ")}<Timestamp at/> }.into_any()
        }
        Standing::Offline(None) => t!("Offline", "Hors ligne").into_any(),
        Standing::Unapproved => t!("Not approved here", "Non autorisé ici").into_any(),
        Standing::Barred => t!("Closed to browsers", "Fermée aux navigateurs").into_any(),
        Standing::Outdated(Side::Client) => t!("Page too old", "Page trop ancienne").into_any(),
        Standing::Outdated(Side::Server) => {
            tf!("{PRODUCT} too old", "{PRODUCT} trop ancien").into_any()
        }
        Standing::Silent(why) => view! {
            <span data-tip=why>{t!("Does not answer", "Ne répond pas")}</span>
        }
        .into_any(),
    }
}

/// Where a person can do something about it: the page of the machine, which says what.
#[component]
fn WayOut(machine: Machine) -> impl IntoView {
    let verb = Memo::new(move |_| {
        if machine.is_here {
            return None;
        }
        machine.standing.with(|standing| match standing {
            Standing::Unapproved => Some(t!("Approve", "Autoriser")),
            Standing::Barred | Standing::Outdated(_) | Standing::Silent(_) => {
                Some(t!("See why", "Voir pourquoi"))
            }
            _ => None,
        })
    });
    move || {
        verb.get().map(|verb| {
            view! {
                <a
                    class="fleet-way-out" href=remote::path_of(&machine.id())
                    aria-label=move || format!("{verb} {}", machine.name.get())
                >{verb}</a>
            }
        })
    }
}

/// The threads of the machines that are shown, the most pressing first.
#[component]
fn List(fleet: Fleet) -> impl IntoView {
    let rows = Memo::new(move |_| merge(&fleet.shown()));
    let more = move || rows.with(Vec::len).saturating_sub(fleet.most.get());
    let shown = move || {
        let mut rows = rows.get();
        rows.truncate(fleet.most.get());
        rows
    };
    view! {
        <ul class="fleet-rows" aria-label={t!("Threads of all machines", "Fils de toutes les machines")}>
            <For each=shown key=Row::key children=move |row| view! { <li><Thread fleet row rows/></li> }/>
        </ul>
        <Show when=move || more() != 0>
            <button type="button" class="show-more" on:click=move |_| fleet.most.update(|most| *most += FIRST)>
                {move || tf!("Show more ({})", "Afficher plus ({})", more())}
            </button>
        </Show>
        <Show when=move || rows.with(Vec::is_empty)>
            <p class="search-state">{move || nothing(fleet)}</p>
        </Show>
    }
}

/// Why there is no thread.
fn nothing(fleet: Fleet) -> &'static str {
    let only = fleet.only.get();
    let mut machines = fleet.machines();
    machines.retain(|machine| only.as_ref().is_none_or(|only| *only == machine.id()));
    let all = |is: fn(&Standing) -> bool| machines.iter().all(|machine| machine.standing.with(is));
    if all(|standing| *standing == Standing::Live) {
        t!("No active thread", "Aucun fil en cours")
    } else if all(|standing| *standing == Standing::Unapproved) {
        t!(
            "Approve this browser on the machine to list its threads.",
            "Autorisez ce navigateur sur la machine pour voir ses fils."
        )
    } else {
        t!(
            "No thread known yet. They show up once the machine answers.",
            "Aucun fil connu. Ils apparaîtront dès que la machine répondra."
        )
    }
}

/// Opens the thread, and tells it is the one on screen.
#[component]
fn Link(fleet: Fleet, machine: String, thread: ThreadId, children: Children) -> impl IntoView {
    let app = use_app();
    let is_here = untrack(|| fleet.machine(&machine)).is_some_and(|machine| machine.is_here);
    let href = address(app, &machine, is_here, &thread);
    let current = Memo::new(move |_| is_here && app.router.thread().as_ref() == Some(&thread));
    view! {
        <a
            class="fleet-row" class:current=current href=href draggable="false"
            aria-current=move || current.get().then_some("page")
        >{children()}</a>
    }
}

/// One thread. It stays in place while it changes, so it keeps the focus.
#[component]
fn Thread(fleet: Fleet, row: Row, rows: Memo<Vec<Row>>) -> impl IntoView {
    let key = row.key();
    let (machine, thread) = key.clone();
    let row = Memo::new(move |last: Option<&Row>| {
        let found = rows.with(|rows| {
            let mut rows = rows.iter();
            rows.find(|row| row.machine == key.0 && row.glimpse.id == key.1)
                .cloned()
        });
        found
            .or_else(|| last.cloned())
            .unwrap_or_else(|| row.clone())
    });
    let title = Memo::new(move |_| row.with(|row| row.glimpse.title.clone()));
    let place = Memo::new(move |_| row.with(place));
    view! {
        <Link fleet machine thread>
            <State glimpse=Signal::derive(move || row.with(|row| row.glimpse.clone()))/>
            <span class="result-text">
                <span class="row-title truncate" dir="auto">{title}</span>
                <span class="result-excerpt truncate" dir="auto">{place}</span>
            </span>
            <Corner glimpse=Signal::derive(move || row.with(|row| row.glimpse.clone()))/>
        </Link>
    }
}

/// The machine and the project.
fn place(row: &Row) -> String {
    match row.glimpse.project.is_empty() {
        true => row.name.clone(),
        false => format!("{} · {}", row.name, row.glimpse.project),
    }
}

#[component]
fn State(glimpse: Signal<Glimpse>) -> impl IntoView {
    let state = Memo::new(move |_| {
        let label = glimpse.with(|glimpse| glimpse.label);
        label.map(|(label, _)| mark(label)).unwrap_or_default()
    });
    view! { <Mark state/> }
}

/// What the thread does, or when something last happened.
#[component]
fn Corner(glimpse: Signal<Glimpse>) -> impl IntoView {
    let label = Memo::new(move |_| glimpse.with(|glimpse| glimpse.label));
    let at = Memo::new(move |_| glimpse.with(|glimpse| glimpse.at));
    move || {
        match label.get() {
        Some((label, since)) => view! {
            <span class=tone(label)>
                {label.text()}
                {label.is_timed().then(|| view! { <Elapsed start=Signal::stored(since) short=true/> })}
            </span>
        }
        .into_any(),
        None => view! { <span class="status-time tabular"><Ago at/></span> }.into_any(),
    }
    }
}

/// What a search found: the title with what matched, then the message or the place.
#[component]
pub fn FoundElsewhere(query: String, found: Found) -> impl IntoView {
    let Found {
        row,
        chars,
        excerpt,
    } = found;
    let words = excerpt.map(|text| {
        let chars = fuzzy::find(&query, &text).map(|found| found.chars);
        view! {
            <span class="result-excerpt truncate" dir="auto">{marked(&text, &chars.unwrap_or_default())}</span>
        }
    });
    let glimpse = Signal::stored(row.glimpse.clone());
    view! {
        <State glimpse/>
        <span class="result-text">
            <span class="result-title truncate" dir="auto">{marked(&row.glimpse.title, &chars)}</span>
            {words}
            <span class="result-excerpt truncate" dir="auto">{place(&row)}</span>
        </span>
        <Corner glimpse/>
    }
}

/// On the page of the account: the threads of its machines, and a search over them.
#[component]
pub fn Home(list: Follow) -> impl IntoView {
    let fleet = begin(list, None);
    let query = RwSignal::new(String::new());
    let on = Memo::new(move |_| query.with(|query| !query.trim().is_empty()));
    let results = search(move || fleet.machines(), move || query.get());
    let unapproved = Memo::new(move |_| {
        let machines = fleet.machines().into_iter();
        let machines = machines
            .filter(|machine| machine.standing.with(|s| *s == Standing::Unapproved))
            .map(|machine| machine.name.get());
        machines.collect::<Vec<_>>().join(", ")
    });
    let found = move || {
        let text = query.get_untracked();
        let found = results.found.get().into_iter();
        let rows = found.map(|found| {
            let (machine, thread) = found.row.key();
            let query = text.clone();
            view! { <li><Link fleet machine thread><FoundElsewhere query found/></Link></li> }
        });
        rows.collect_view()
    };
    view! {
        <Block title={t!("Threads", "Fils")} card=false>
            <div class="fleet">
                <div class="search-field fleet-search">
                    <Glyph icon=Icon::Search/>
                    <input
                        type="search" placeholder=t!("Search all machines", "Rechercher sur toutes les machines")
                        aria-label=t!("Search the threads of all machines", "Rechercher dans les fils de toutes les machines")
                        autocomplete="off" spellcheck="false" enterkeyhint="search"
                        bind:value=query
                    />
                </div>
                <Show when=move || !unapproved.with(String::is_empty)>
                    <p class="note">{move || tf!(
                        "Open {} once to approve this browser. Its threads are then listed here.",
                        "Ouvrez {} une fois pour autoriser ce navigateur. Ses fils apparaîtront ensuite ici.",
                        unapproved.get()
                    )}</p>
                </Show>
                <Show when=move || on.get() fallback=move || view! { <List fleet/> }>
                    <ul class="fleet-rows" aria-label=t!("Threads found", "Fils trouvés")>{found}</ul>
                    <Notes is_asking=results.is_asking missing=results.missing is_empty=Signal::derive(move || results.found.with(Vec::is_empty))/>
                </Show>
            </div>
        </Block>
    }
}

/// What a list of results cannot say.
#[component]
pub fn Notes(
    is_asking: Memo<bool>,
    missing: Memo<Option<String>>,
    /// Nothing was found at all.
    is_empty: Signal<bool>,
) -> impl IntoView {
    view! {
        <div role="status">
            {move || is_asking.get().then(|| view! {
                <p class="search-state"><Spinner/>{t!("Searching the other machines…", "Recherche sur les autres machines…")}</p>
            })}
            {move || (is_empty.get() && !is_asking.get()).then(|| view! {
                <p class="search-state">{t!("No threads found", "Aucun fil trouvé")}</p>
            })}
            {move || missing.get().map(|text| view! { <p class="search-state">{text}</p> })}
        </div>
    }
}
