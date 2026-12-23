//! The shape left of a thread's title.

use crate::state::sidebar::Mark;
use leptos::prelude::*;

/// A turning arc, a rust flag, a cross, a disc, or nothing. Always 10 px wide, so that
/// titles stay aligned.
#[component]
pub fn StatusMark(#[prop(into)] mark: Signal<Mark>) -> impl IntoView {
    move || {
        let mark = mark.get();
        let shape = match mark {
            Mark::Running => Some(("mark-running", "M9 5a4 4 0 1 1-4-4")),
            Mark::NeedsYou => Some(("mark-needs-you", "M1.5 1h7.5L7 3.75 9 6.5H3V10H1.5z")),
            Mark::Failed => Some(("mark-failed", "M2 2l6 6M8 2L2 8")),
            Mark::Unread => Some(("mark-unread", "M5 8.5a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7z")),
            Mark::Idle => None,
        };
        view! {
            <span class="mark">
                {shape.map(|(class, path)| view! {
                    <svg class=class viewBox="0 0 10 10" width="10" height="10" role="img" aria-label=mark.label()>
                        <path d=path/>
                    </svg>
                })}
            </span>
        }
    }
}
