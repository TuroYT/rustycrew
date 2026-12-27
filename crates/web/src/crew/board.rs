//! What the parts of the crew panel share: who is shown, and how to go to somebody else.

use super::order::{self, Listed, Place};
use super::roster::Roster;
use crate::app::App;
use crate::clock;
use crate::prefs::CrewView;
use crate::thread::chat::Chat;
use crate::ui::motion::matching;
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::*;

/// The view that shows until the user chooses one.
const FIRST_VIEW: CrewView = CrewView::Workshop;
/// Under this width, in pixels, there is one thing at a time.
const TWO_SIDES: f64 = 520.0;
/// Width of a phase as a column, and of all that is beside the columns.
const COLUMN: f64 = 150.0;
const BESIDE: f64 = 280.0;
/// What ended that long ago is news for somebody who opens the page.
const NEWS: Millis = 10 * 60_000;

#[derive(Clone, Copy)]
pub struct Board {
    pub app: App,
    pub chat: Chat,
    pub roster: Roster,
    pub place: Memo<Place>,
    pub view: Memo<CrewView>,
    pub listed: Memo<Listed>,
    /// The pointer or the keyboard is in the list: nobody changes place in it.
    pub held: RwSignal<bool>,
    pub width: RwSignal<f64>,
    pub narrow: Memo<bool>,
    pub root: NodeRef<html::Div>,
}

/// Names a member in the page.
pub fn name_of(id: &CrewId) -> String {
    match id.index {
        Some(index) => format!("{} {index}", id.row),
        None => id.row.to_string(),
    }
}

impl Board {
    /// Makes the board available to the components below the calling one.
    pub fn provide(chat: Chat) -> Self {
        let app = chat.app;
        let roster = chat.crew;
        let thread = chat.id();
        let since = app.review.crew_seen(&thread);
        let since = since.unwrap_or_else(|| clock::now() - NEWS);
        let left = thread.clone();
        on_cleanup(move || app.review.set_crew_seen(&left, clock::now()));

        let held = RwSignal::new(false);
        let width = RwSignal::new(0.0);
        let board = Self {
            app,
            chat,
            roster,
            place: Memo::new(move |_| {
                let place = app.review.crew_place(&thread);
                let is_there = place.id().is_none_or(|id| roster.has(id));
                if is_there { place } else { Place::All }
            }),
            view: Memo::new(move |_| app.prefs.with(|p| p.crew_view).unwrap_or(FIRST_VIEW)),
            listed: Memo::new(move |before: Option<&Listed>| {
                let jobs = roster.crew.with(order::jobs);
                order::listed(jobs, before, held.get(), since)
            }),
            held,
            narrow: Memo::new(move |_| width.with(|width| *width < TWO_SIDES)),
            width,
            root: NodeRef::new(),
        };
        provide_context(board);
        board
    }

    pub fn expect() -> Self {
        expect_context()
    }

    /// Whether phases stand side by side.
    pub fn fits(self, phases: usize) -> bool {
        self.width
            .with(|width| width - BESIDE >= phases as f64 * COLUMN)
    }

    pub fn go(self, place: Place) {
        self.app.review.go_to_crew(&self.chat.id(), place);
        // What had the focus may have gone.
        request_animation_frame(move || {
            if is_lost() {
                self.focus_root();
                self.focus(".crew-back");
            }
        });
    }

    /// Where going back leads, when there is somewhere to go back to. Tracked.
    pub fn up(self) -> Option<Place> {
        let place = self.place.get();
        let in_time = self.view.get() == CrewView::Time;
        match place {
            Place::Work(_) => place.up(),
            Place::At(_) if in_time => Some(Place::All),
            Place::At(_) if self.narrow.get() => place.up(),
            _ => None,
        }
    }

    /// Goes back, to the row one came from. False when this is the start.
    pub fn back(self) -> bool {
        let Some(up) = untrack(|| self.up()) else {
            return false;
        };
        let left = self.place.with_untracked(|place| place.id().map(name_of));
        self.app.review.go_to_crew(&self.chat.id(), up);
        request_animation_frame(move || {
            let row = left.and_then(|left| {
                let named = |item: &web_sys::HtmlElement| {
                    item.get_attribute("data-crew").as_ref() == Some(&left)
                };
                self.find("[data-crew]").into_iter().find(named)
            });
            if row.is_some() {
                crate::ui::refocus(row.as_ref());
            } else if is_lost() {
                self.focus_root();
            }
        });
        true
    }

    pub fn find(self, selector: &str) -> Vec<web_sys::HtmlElement> {
        let root = self.root.try_get_untracked().flatten();
        root.map_or_else(Vec::new, |root| matching(&root, selector))
    }

    pub fn focus(self, selector: &str) {
        crate::ui::refocus(self.find(selector).first());
    }

    /// Keeps the keys in the panel when there is nothing better to give the focus to.
    fn focus_root(self) {
        if let Some(root) = self.root.try_get_untracked().flatten() {
            let _ = root.focus();
        }
    }
}

fn is_lost() -> bool {
    crate::ui::focused().is_none_or(|now| now.tag_name() == "BODY")
}
