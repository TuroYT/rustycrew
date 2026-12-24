//! What a thread is doing, as an icon.

use super::icon::{Filled, FilledGlyph, Glyph, Icon};
use super::small::Spinner;
use crate::state::sidebar::Mark;
use leptos::prelude::*;
use rustycrew_proto::PrState;

#[component]
pub fn StatusMark(#[prop(into)] mark: Signal<Mark>) -> impl IntoView {
    move || {
        let mark = mark.get();
        let (class, shape) = match mark {
            Mark::Running => ("mark mark-running", view! { <Spinner/> }.into_any()),
            Mark::NeedsYou => (
                "mark mark-needs-you",
                view! { <FilledGlyph icon=Filled::Help/> }.into_any(),
            ),
            Mark::Failed => (
                "mark mark-failed",
                view! { <FilledGlyph icon=Filled::Alert/> }.into_any(),
            ),
            Mark::Unread => (
                "mark mark-unread",
                view! { <Glyph icon=Icon::CircleDot/> }.into_any(),
            ),
            Mark::Idle => return None,
        };
        Some(view! { <span class=class role="img" aria-label=mark.label()>{shape}</span> })
    }
}

/// The state of a pull request, as an icon in its colour.
#[component]
pub fn PrMark(#[prop(into)] state: Signal<PrState>) -> impl IntoView {
    let drawn = move || match state.get() {
        PrState::Draft => (Icon::GitPullRequestDraft, "pr-mark pr-draft", "Draft"),
        PrState::Open => (Icon::GitPullRequestArrow, "pr-mark pr-open", "Open"),
        PrState::Merged => (Icon::GitMerge, "pr-mark pr-merged", "Merged"),
        PrState::Closed => (Icon::GitPullRequestClosed, "pr-mark pr-closed", "Closed"),
    };
    view! {
        <span class=move || drawn().1 role="img" aria-label=move || drawn().2>
            <Glyph icon=Signal::derive(move || drawn().0)/>
        </span>
    }
}
