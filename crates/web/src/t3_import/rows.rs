//! The groups of the preview, and their lines.

use super::Importer;
use super::pick::{Parts, boxed, count_words, parts, state_words, ticked};
use crate::ui::{Checkbox, Glyph, Icon};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::{ImportChange, ImportGroup, ImportLine};

/// More lines than this of what cannot be chosen, or is not worth it, wait behind a button.
const FEW: usize = 3;

#[component]
pub(super) fn Group(importer: Importer, group: ImportGroup) -> impl IntoView {
    let Importer { picked, busy, .. } = importer;
    let label = group.area.label();
    let locked = boxed(&group).is_empty();
    let Parts {
        proposed,
        defaults,
        blocked,
        same,
    } = parts(&group);
    let group = StoredValue::new(group);
    let state = Memo::new(move |_| picked.with(|picked| group.with_value(|g| ticked(g, picked))));
    let change = move |on: bool| {
        group.with_value(|group| {
            picked.update(|picked| {
                // Off is off for all of them, also for what was ticked one by one.
                if on {
                    picked.extend(boxed(group).into_iter().map(|line| line.id.clone()));
                } else {
                    picked.retain(|id| !group.lines.iter().any(|line| line.id == *id));
                }
            });
        });
    };
    view! {
        <section class="sessions-folder" aria-label=label>
            <header class="sessions-head">
                <Checkbox
                    label=t!(format!("All of {label}"), format!("Tout : {label}")) bare=true
                    disabled=Signal::derive(move || locked || busy.get())
                    checked=Signal::derive(move || state.get().0)
                    partly=Signal::derive(move || state.get().1)
                    on_change=change
                />
                <h3>{label}</h3>
                <small class="sessions-count">
                    {move || picked.with(|picked| group.with_value(|g| count_words(g, picked)))}
                </small>
            </header>
            <Lines lines=proposed importer/>
            <Folded title=t!("Left as T3 Code came", "Jamais modifié dans T3 Code") lines=defaults importer/>
            <Folded title=t!("Cannot be imported", "Impossible à importer") lines=blocked importer/>
            <Folded title=t!("Already the same", "Déjà identique") lines=same importer always=true/>
        </section>
    }
}

/// Lines behind a button that counts them, unless there are few.
#[component]
fn Folded(
    title: &'static str,
    lines: Vec<ImportLine>,
    importer: Importer,
    #[prop(optional)] always: bool,
) -> impl IntoView {
    let count = lines.len();
    if count == 0 {
        return ().into_any();
    }
    if count <= FEW && !always {
        return view! { <Lines lines importer/> }.into_any();
    }
    let open = RwSignal::new(false);
    let lines = StoredValue::new(lines);
    view! {
        <button
            type="button" class="sessions-fold import-fold"
            aria-expanded=move || open.get().to_string()
            on:click=move |_| open.update(|open| *open = !*open)
        >
            <Glyph icon=Icon::ChevronRight/>
            {format!("{title} ({count})")}
        </button>
        <Show when=move || open.get()><Lines lines=lines.get_value() importer/></Show>
    }
    .into_any()
}

/// Lines to tick, or only to read without an `importer`.
#[component]
pub(super) fn Lines(
    lines: Vec<ImportLine>,
    #[prop(optional)] importer: Option<Importer>,
) -> impl IntoView {
    let lines = lines
        .into_iter()
        .map(|line| view! { <Line line importer/> })
        .collect_view();
    view! { <ul>{lines}</ul> }
}

#[component]
fn Line(line: ImportLine, importer: Option<Importer>) -> impl IntoView {
    let ImportLine {
        id,
        title,
        state,
        changes,
        notes,
        ..
    } = line;
    let tick = importer.map(|Importer { picked, busy, .. }| {
        let known = id.clone();
        view! {
            <Checkbox
                label=title.clone() bare=true
                disabled=Signal::derive(move || !state.is_open() || busy.get())
                checked=Signal::derive(move || picked.with(|picked| picked.contains(&known)))
                on_change=move |on: bool| picked.update(|picked| {
                    if on {
                        picked.insert(id.clone());
                    } else {
                        picked.remove(&id);
                    }
                })
            />
        }
    });
    view! {
        <li class="import-line" class:off=!state.is_open()>
            {tick}
            <div class="import-words">
                <span dir="auto">{title}</span>
                {changes.into_iter().map(|change| view! { <Change change/> }).collect_view()}
                {notes.into_iter().map(|note| view! { <p class="import-why">{note}</p> }).collect_view()}
            </div>
            {importer.map(|_| view! { <small class="import-state">{state_words(state)}</small> })}
        </li>
    }
}

/// "Program: claude → /opt/claude". Never cut: a command that will run is read in full.
#[component]
fn Change(change: ImportChange) -> impl IntoView {
    let ImportChange { label, from, to } = change;
    view! {
        <p class="import-change">
            {(!label.is_empty()).then(|| view! { <span>{format!("{label}: ")}</span> })}
            {from.map(|from| view! {
                <del dir="auto">{from}</del>
                <span class="import-to">{t!(" to ", " devient ")}</span>
            })}
            <ins dir="auto">{to}</ins>
        </p>
    }
}
