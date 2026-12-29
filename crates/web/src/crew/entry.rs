//! One member, or one workflow, as it is drawn everywhere: a gear, a name, a time and what it
//! does. What is around decides where each goes.

use super::{order, words};
use crate::app::use_app;
use crate::net::Connection;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Face {
    pub state: CrewState,
    pub title: String,
    /// `2nd try`
    pub again: Option<String>,
    pub doing: String,
    /// When it began and, once it is over, when it ended.
    pub span: Option<(Millis, Option<Millis>)>,
}

fn named(title: &str, otherwise: &str) -> String {
    let title = title.trim();
    if title.is_empty() { otherwise } else { title }.to_owned()
}

impl Face {
    pub fn of_member(member: &CrewMember, after: Option<String>) -> Self {
        Self {
            state: member.state,
            title: named(&member.title, t!("Agent", "Agent")),
            again: words::attempt(member.attempt),
            doing: words::doing(member, after),
            span: words::span(member),
        }
    }

    pub fn of_run(run: &CrewRun, members: &[&CrewMember]) -> Self {
        let ended = run.ended_at.unwrap_or(run.created_at);
        Self {
            state: order::run_state(run, members),
            title: named(&run.name, t!("Workflow", "Workflow")),
            again: None,
            doing: order::run_words(run, members),
            span: Some((run.created_at, run.state.is_over().then_some(ended))),
        }
    }
}

/// For the styles.
pub fn slug(state: CrewState) -> &'static str {
    match state {
        CrewState::Queued | CrewState::Unknown => "queued",
        CrewState::Running => "running",
        CrewState::Waiting => "waiting",
        CrewState::Done => "done",
        CrewState::Failed => "failed",
        CrewState::Stopped => "stopped",
    }
}

/// The gear of the logo, around its centre, and the hole in it.
const GEAR: &str = "M6.7 -2.1L9 -1.7L9 1.7L6.7 2.1L6.2 3.3L7.6 5.2L5.2 7.6L3.3 6.2L2.1 6.7L1.7 9L-1.7 9L-2.1 6.7L-3.3 6.2L-5.2 7.6L-7.6 5.2L-6.2 3.3L-6.7 2.1L-9 1.7L-9 -1.7L-6.7 -2.1L-6.2 -3.3L-7.6 -5.2L-5.2 -7.6L-3.3 -6.2L-2.1 -6.7L-1.7 -9L1.7 -9L2.1 -6.7L3.3 -6.2L5.2 -7.6L7.6 -5.2L6.2 -3.3zM3.1 0a3.1 3.1 0 1 0 -6.2 0a3.1 3.1 0 1 0 6.2 0z";
const TICK: &str = "M-5.5 .5l3.6 3.7L5.6 -4";
const CROSS: &str = "M-4.5 -4.5l9 9m0 -9l-9 9";
const SQUARE: &str = "M-4 -4h8v8h-8z";

/// The state: it turns at work, is an outline before, and a mark after. In words too.
#[component]
pub fn Gear(#[prop(into)] state: Signal<CrewState>) -> impl IntoView {
    let drawn = move || match state.get() {
        CrewState::Done => TICK,
        CrewState::Failed => CROSS,
        CrewState::Stopped => SQUARE,
        _ => GEAR,
    };
    view! {
        <span class="gear" data-state=move || slug(state.get())>
            <svg viewBox="-10 -10 20 20" aria-hidden="true"><path d=drawn/></svg>
            <span class="unseen">{move || format!("{}, ", words::state(state.get()))}</span>
        </span>
    }
}

/// How long, by the second while it lasts. It stands still while nobody can tell.
#[component]
fn Took(#[prop(into)] span: Signal<Option<(Millis, Option<Millis>)>>) -> impl IntoView {
    let app = use_app();
    let text = move || {
        span.get().map(|(start, end)| match end {
            Some(end) => words::duration(end - start).into_any(),
            None => {
                let second = app.clock.each_second();
                let text = Memo::new(move |before: Option<&String>| {
                    let is_live = app.net.status.get() == Connection::Live;
                    match before.filter(|_| !is_live) {
                        Some(before) => before.clone(),
                        None => words::duration(second.get() - start),
                    }
                });
                text.into_any()
            }
        })
    };
    view! { <span class="crew-took tabular">{text}</span> }
}

/// Goes inside of what has the class `crew-item`.
#[component]
pub fn Entry(#[prop(into)] face: Signal<Face>) -> impl IntoView {
    let state = Memo::new(move |_| face.with(|face| face.state));
    let title = Memo::new(move |_| face.with(|face| face.title.clone()));
    let again = Memo::new(move |_| face.with(|face| face.again.clone()));
    let doing = Memo::new(move |_| face.with(|face| face.doing.clone()));
    let span = Memo::new(move |_| face.with(|face| face.span));
    view! {
        <Gear state/>
        <span class="crew-name">
            <span class="truncate" dir="auto">{title}</span>
            {move || again.get().map(|again| view! { <span class="crew-again">{again}</span> })}
        </span>
        <Took span/>
        <span class="crew-doing" dir="auto">{doing}</span>
    }
}
