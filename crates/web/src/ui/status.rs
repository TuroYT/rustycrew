//! The state of a pull request, as an icon.

use super::icon::{Glyph, Icon};
use leptos::prelude::*;
use rustycrew_proto::PrState;

/// In the colour of the state.
#[component]
pub fn PrMark(#[prop(into)] state: Signal<PrState>) -> impl IntoView {
    let drawn = move || match state.get() {
        PrState::Draft => (Icon::GitPullRequestDraft, "pr-mark pr-draft", "Draft"),
        PrState::Open => (Icon::GitPullRequestArrow, "pr-mark pr-open", "Open"),
        PrState::Merged => (Icon::GitMerge, "pr-mark pr-merged", "Merged"),
        PrState::Closed => (Icon::GitPullRequestClosed, "pr-mark pr-closed", "Closed"),
        PrState::Unknown => (Icon::CircleHelp, "pr-mark pr-draft", "Unknown state"),
    };
    view! {
        <span class=move || drawn().1 role="img" aria-label=move || drawn().2>
            <Glyph icon=Signal::derive(move || drawn().0)/>
        </span>
    }
}
