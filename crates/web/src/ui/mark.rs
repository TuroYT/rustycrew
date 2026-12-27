//! The gear of the logo as the state of a thread or of a turn. A word always stands beside it.

use leptos::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkState {
    /// Nothing runs and nothing is new.
    #[default]
    Rest,
    /// Turns slowly, unless less movement is asked for.
    Working,
    /// An approval or an answer is asked for.
    Waiting,
    Done,
    Failed,
    /// Goes on by itself when a limit is lifted.
    Limited,
    /// A snooze has ended.
    Woke,
}

/// Filled. The signs are drawn after it as holes.
pub const GEAR: &str = "M-2.4 -8.4L-2 -11.1A11.3 11.3 0 0 1 2 -11.1L2.4 -8.4A8.7 8.7 0 0 1 4.3 -7.6L6.4 -9.3\
    A11.3 11.3 0 0 1 9.3 -6.4L7.6 -4.3A8.7 8.7 0 0 1 8.4 -2.4L11.1 -2A11.3 11.3 0 0 1 11.1 2\
    L8.4 2.4A8.7 8.7 0 0 1 7.6 4.3L9.3 6.4A11.3 11.3 0 0 1 6.4 9.3L4.3 7.6\
    A8.7 8.7 0 0 1 2.4 8.4L2 11.1A11.3 11.3 0 0 1 -2 11.1L-2.4 8.4A8.7 8.7 0 0 1 -4.3 7.6\
    L-6.4 9.3A11.3 11.3 0 0 1 -9.3 6.4L-7.6 4.3A8.7 8.7 0 0 1 -8.4 2.4L-11.1 2\
    A11.3 11.3 0 0 1 -11.1 -2L-8.4 -2.4A8.7 8.7 0 0 1 -7.6 -4.3L-9.3 -6.4\
    A11.3 11.3 0 0 1 -6.4 -9.3L-4.3 -7.6A8.7 8.7 0 0 1 -2.4 -8.4z";
/// The same as a line.
const OUTLINE: &str = "M-2.1 -8L-1.8 -10.8A10.9 10.9 0 0 1 1.8 -10.8L2.1 -8A8.3 8.3 0 0 1 4.2 -7.2L6.3 -8.9\
    A10.9 10.9 0 0 1 8.9 -6.3L7.2 -4.2A8.3 8.3 0 0 1 8 -2.1L10.8 -1.8\
    A10.9 10.9 0 0 1 10.8 1.8L8 2.1A8.3 8.3 0 0 1 7.2 4.2L8.9 6.3A10.9 10.9 0 0 1 6.3 8.9\
    L4.2 7.2A8.3 8.3 0 0 1 2.1 8L1.8 10.8A10.9 10.9 0 0 1 -1.8 10.8L-2.1 8\
    A8.3 8.3 0 0 1 -4.2 7.2L-6.3 8.9A10.9 10.9 0 0 1 -8.9 6.3L-7.2 4.2A8.3 8.3 0 0 1 -8 2.1\
    L-10.8 1.8A10.9 10.9 0 0 1 -10.8 -1.8L-8 -2.1A8.3 8.3 0 0 1 -7.2 -4.2L-8.9 -6.3\
    A10.9 10.9 0 0 1 -6.3 -8.9L-4.2 -7.2A8.3 8.3 0 0 1 -2.1 -8z";

const STAR: &str = "M0 -5.8Q1.3 -1.3 5.8 0Q1.3 1.3 0 5.8Q-1.3 1.3 -5.8 0Q-1.3 -1.3 0 -5.8z";
const TICK: &str = "M-5.2 .5L-1.1 4.7L5.4 -2.5L3.7 -4.1L-1.1 1.3L-3.6 -1.1z";
const CROSS: &str = "M-1.8 -3.4L0 -1.6L1.8 -3.4L3.4 -1.8L1.6 0L3.4 1.8L1.8 3.4L0 1.6L-1.8 3.4\
    L-3.4 1.8L-1.6 0L-3.4 -1.8z";
const PAUSE: &str = "M-3.2 -4H-1V4H-3.2zM1 -4H3.2V4H1z";
const CLOSED_EYE: &str = "M-4 -.4Q0 3.4 4 -.4";

impl MarkState {
    #[cfg(test)]
    const ALL: [Self; 7] = [
        Self::Rest,
        Self::Working,
        Self::Waiting,
        Self::Done,
        Self::Failed,
        Self::Limited,
        Self::Woke,
    ];

    const fn class(self) -> &'static str {
        match self {
            Self::Rest => "mark mark-rest",
            Self::Working => "mark mark-working",
            Self::Waiting => "mark mark-waiting",
            Self::Done => "mark mark-done",
            Self::Failed => "mark mark-failed",
            Self::Limited => "mark mark-limited",
            Self::Woke => "mark mark-woke",
        }
    }

    /// What is filled, and what is a line. Either may be empty.
    fn paths(self) -> (String, String) {
        let holed = |sign: &str| (format!("{GEAR}{sign}"), String::new());
        match self {
            Self::Rest => (String::new(), format!("{OUTLINE}{CLOSED_EYE}")),
            Self::Woke => (STAR.to_owned(), OUTLINE.to_owned()),
            Self::Working | Self::Waiting => holed(STAR),
            Self::Done => holed(TICK),
            Self::Failed => holed(CROSS),
            Self::Limited => holed(PAUSE),
        }
    }
}

/// 20px, in the colour of its state. Hidden from screen readers, which have the word.
#[component]
pub fn Mark(#[prop(into)] state: Signal<MarkState>) -> impl IntoView {
    view! {
        <svg class=move || state.get().class() viewBox="-12 -12 24 24" aria-hidden="true">
            <path d=move || state.get().paths().0/>
            <path class="mark-line" d=move || state.get().paths().1/>
        </svg>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_its_own_drawing_and_class() {
        for (at, state) in MarkState::ALL.iter().enumerate() {
            let (filled, line) = state.paths();
            assert!(!(filled.is_empty() && line.is_empty()), "{state:?}");
            for other in &MarkState::ALL[at + 1..] {
                assert_ne!(state.class(), other.class());
                let moves = [*state, *other] == [MarkState::Working, MarkState::Waiting];
                assert!(
                    moves || state.paths() != other.paths(),
                    "{state:?} {other:?}"
                );
            }
        }
    }
}
