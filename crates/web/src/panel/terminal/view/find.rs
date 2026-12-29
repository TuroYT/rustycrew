//! Finding text in what a terminal printed.

use super::View;
use crate::panel::find::{FindBar, step};
use crate::panel::terminal::selection::Point;
use leptos::prelude::*;
use rustycrew_i18n::t;

type Place = (Point, Point);

/// The places found, and which one shows.
#[derive(Clone, Copy)]
struct Found {
    places: RwSignal<Vec<Place>>,
    at: RwSignal<Option<usize>>,
}

/// The match to go to: `current` may have moved in the list since, or be gone.
fn after(places: &[Place], current: Option<Place>, forward: bool) -> Option<usize> {
    let Some(current) = current else {
        return step(None, places.len(), forward);
    };
    let at = places.partition_point(|place| place.0 < current.0);
    let same = places.get(at).is_some_and(|place| place.0 == current.0);
    match (forward, same) {
        (true, false) if at < places.len() => Some(at),
        (true, false) => step(None, places.len(), true),
        _ => step(Some(at), places.len(), forward),
    }
}

#[component]
pub fn Find(view: View) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let found = Found {
        places: RwSignal::new(Vec::new()),
        at: RwSignal::new(None),
    };
    let search = move || {
        let places = query.with_untracked(|query| view.with(|live| live.emulator.find(query)));
        found.places.set(places.unwrap_or_default());
    };
    let show = move |at: Option<usize>| {
        found.at.set(at);
        let place = at.and_then(|at| found.places.with_untracked(|all| all.get(at).copied()));
        view.with(|live| match place {
            Some(place) => live.emulator.reveal(place),
            None => live.emulator.selection = None,
        });
        view.repaint();
    };
    Effect::new(move |typed_before: Option<()>| {
        query.track();
        if typed_before.is_some() {
            search();
            // The newest first: it is the nearest to the prompt.
            show(found.places.with_untracked(|all| all.len().checked_sub(1)));
        }
    });
    let on_step = move |forward| {
        let current = found.at.get_untracked();
        let current =
            current.and_then(|at| found.places.with_untracked(|all| all.get(at).copied()));
        // More may have been printed since.
        search();
        let next = found
            .places
            .with_untracked(|all| after(all, current, forward));
        show(next);
    };
    let on_close = move |()| {
        // A selected match would turn the next copy shortcut into a copy of it.
        show(None);
        view.finding.set(false);
        view.focus();
    };
    view! {
        <FindBar
            label={t!("Find in terminal", "Rechercher dans le terminal")} query
            count=Signal::derive(move || found.places.with(Vec::len))
            at=found.at asked=view.find_asked on_step on_close
        />
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_start_from_the_match_on_screen_even_when_the_list_changed() {
        let place = |line| (Point { line, col: 0 }, Point { line, col: 2 });
        let places = [place(2), place(5), place(9)];
        assert_eq!(after(&places, Some(place(5)), true), Some(2));
        assert_eq!(after(&places, Some(place(5)), false), Some(0));
        assert_eq!(after(&places, Some(place(9)), true), Some(0));
        assert_eq!(after(&places, Some(place(2)), false), Some(2));
        // It left the history.
        assert_eq!(after(&places, Some(place(3)), true), Some(1));
        assert_eq!(after(&places, Some(place(3)), false), Some(0));
        assert_eq!(after(&places, Some(place(10)), true), Some(0));
        assert_eq!(after(&places, None, true), Some(0));
        assert_eq!(after(&[], Some(place(3)), true), None);
    }
}
