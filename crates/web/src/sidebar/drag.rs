//! Moving a row to another place or section with the mouse.

use super::state::visible;
use crate::app::App;
use crate::state::sidebar::Place;
use crate::thread_actions;
use leptos::prelude::*;
use rustycrew_i18n::{common, t};
use rustycrew_proto::ThreadId;
use rustycrew_proto::rpc::ThreadSection;
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, PointerEvent};

/// The pointer travels this far before a press becomes a drag.
const START: f64 = 6.0;
/// Near an end of the list, it scrolls by this much at each move.
const EDGE: f64 = 28.0;
const SCROLL: i32 = 8;

/// Where the row would land.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drop {
    /// Right above another row, or last.
    Pinned(Option<ThreadId>),
    Active(Option<ThreadId>),
    Settled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    pub id: ThreadId,
    pub from: Place,
    /// How far it follows the pointer, in pixels.
    pub by: f64,
    pub over: Option<Drop>,
}

impl Drag {
    /// What dropping it here does, in a word. Nothing for a move inside a section.
    pub fn verb(&self) -> Option<&'static str> {
        match (self.over.as_ref()?, self.from) {
            (Drop::Pinned(_), Place::Pinned)
            | (Drop::Active(_), Place::Active | Place::Working)
            | (Drop::Settled, Place::Settled) => None,
            (Drop::Pinned(_), _) => Some(t!("Pin", "Épingler")),
            (Drop::Settled, _) => Some(t!("Settle", "Classer")),
            (Drop::Active(_), Place::Pinned) => Some(common::UNPIN.get()),
            (Drop::Active(_), Place::Settled) => Some(t!("Un-settle", "Rouvrir")),
            (Drop::Active(_), Place::Snoozed) => Some(t!("Wake", "Réveiller")),
        }
    }

    pub fn is_over(&self, place: Place) -> bool {
        matches!(
            (&self.over, place),
            (Some(Drop::Pinned(_)), Place::Pinned)
                | (Some(Drop::Active(_)), Place::Active)
                | (Some(Drop::Settled), Place::Settled)
        )
    }

    /// The row it would land above.
    pub fn above(&self) -> Option<&ThreadId> {
        match &self.over {
            Some(Drop::Pinned(before) | Drop::Active(before)) => before.as_ref(),
            _ => None,
        }
    }
}

/// The first row whose middle is under `y`. `rows` go from top to bottom.
fn row_under(rows: &[(ThreadId, f64)], y: f64) -> Option<ThreadId> {
    let found = rows.iter().find(|(_, middle)| *middle > y);
    found.map(|(id, _)| id.clone())
}

/// The part of the list at `y`: the last one that starts above it, as gaps between two
/// parts belong to the one before.
fn zone_at(zones: &[(Option<Place>, f64)], y: f64) -> Option<Place> {
    let above = zones.iter().rev().find(|(_, top)| *top <= y);
    above.or_else(|| zones.first())?.0
}

pub fn elements(selector: &str) -> Vec<HtmlElement> {
    let found = document().query_selector_all(selector);
    let Ok(found) = found else { return Vec::new() };
    (0..found.length())
        .filter_map(|at| found.item(at)?.dyn_into().ok())
        .collect()
}

fn place_named(name: &str) -> Option<Place> {
    match name {
        "pinned" => Some(Place::Pinned),
        "active" => Some(Place::Active),
        "settled" => Some(Place::Settled),
        _ => None,
    }
}

/// The name of a part of the list in the page, for `data-zone`.
pub fn zone_name(place: Place) -> &'static str {
    match place {
        Place::Pinned => "pinned",
        Place::Active => "active",
        Place::Working => "working",
        Place::Snoozed => "snoozed",
        Place::Settled => "settled",
    }
}

fn target(app: App, dragged: &ThreadId, from: Place, y: f64) -> Option<Drop> {
    let zones: Vec<_> = elements("[data-zone]")
        .into_iter()
        .map(|zone| {
            let name = zone.get_attribute("data-zone").unwrap_or_default();
            (place_named(&name), zone.get_bounding_client_rect().top())
        })
        .collect();
    let place = zone_at(&zones, y)?;
    let folders = app.prefs.with_untracked(|prefs| prefs.folder_mode);
    let before = || {
        let rows: Vec<_> = elements(&format!("[data-zone='{}'] [data-row-id]", zone_name(place)))
            .into_iter()
            .filter_map(|row| {
                let id = ThreadId::from(row.get_attribute("data-row-id")?);
                let rect = row.get_bounding_client_rect();
                (id != *dragged).then(|| (id, rect.top() + rect.height() / 2.0))
            })
            .collect();
        row_under(&rows, y)
    };
    match place {
        Place::Pinned => Some(Drop::Pinned(before())),
        // Folders sort by themselves: a thread of theirs has no other place.
        Place::Active if folders => (from != Place::Active).then_some(Drop::Active(None)),
        Place::Active => Some(Drop::Active(before())),
        Place::Settled => Some(Drop::Settled),
        Place::Working | Place::Snoozed => None,
    }
}

fn finish(app: App, drag: Drag) {
    let ids = std::slice::from_ref(&drag.id);
    let folders = app.prefs.with_untracked(|prefs| prefs.folder_mode);
    match (drag.over, drag.from) {
        (None, _) | (Some(Drop::Settled), Place::Settled) => {}
        (Some(Drop::Settled), _) => thread_actions::settle(app, ids),
        (Some(Drop::Pinned(before)), _) => {
            thread_actions::reorder(app, drag.id, ThreadSection::Pinned, before);
        }
        (Some(Drop::Active(_)), Place::Pinned) if folders => thread_actions::unpin(app, ids),
        (Some(Drop::Active(_)), Place::Settled) if folders => thread_actions::unsettle(app, ids),
        (Some(Drop::Active(_)), Place::Snoozed) if folders => thread_actions::wake(app, ids),
        (Some(Drop::Active(before)), _) => {
            thread_actions::reorder(app, drag.id, ThreadSection::Active, before);
        }
    }
}

/// A press that may become a drag.
#[derive(Clone, Copy)]
struct Press {
    x: f64,
    y: f64,
    /// From the top of the row to the pointer.
    grip: f64,
    started: bool,
}

fn row_of(event: &PointerEvent) -> Option<web_sys::Element> {
    event.current_target()?.dyn_into().ok()
}

/// The handlers of one row.
#[derive(Clone, Copy)]
pub struct Handle {
    app: App,
    press: StoredValue<Option<Press>>,
}

impl Handle {
    pub fn new(app: App) -> Self {
        Self {
            app,
            press: StoredValue::new(None),
        }
    }

    pub fn press(self, event: &PointerEvent) {
        let modified = event.ctrl_key() || event.meta_key() || event.shift_key();
        let on_button = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            // A CSS selector, not translated.
            .is_some_and(|target| matches!(target.closest("button, input"), Ok(Some(_))));
        let allowed = untrack(|| self.app.shell.full_access());
        let plain = event.button() == 0 && event.pointer_type() == "mouse" && !modified;
        if let Some(row) = row_of(event).filter(|_| plain && !on_button && allowed) {
            let (x, y) = (f64::from(event.client_x()), f64::from(event.client_y()));
            self.press.set_value(Some(Press {
                x,
                y,
                grip: y - row.get_bounding_client_rect().top(),
                started: false,
            }));
        }
    }

    pub fn travel(self, event: &PointerEvent, id: &ThreadId, place: Place) {
        let (Some(press), Some(row)) = (self.press.get_value(), row_of(event)) else {
            return;
        };
        let (x, y) = (f64::from(event.client_x()), f64::from(event.client_y()));
        let drag = self.app.sidebar.drag;
        let by = drag.with_untracked(|drag| drag.as_ref().map(|drag| drag.by));
        if by.is_none() {
            // Escape gave this one up.
            if press.started || (x - press.x).hypot(y - press.y) < START {
                return;
            }
            let _ = row.set_pointer_capture(event.pointer_id());
            self.press.set_value(Some(Press {
                started: true,
                ..press
            }));
        }
        scroll_near_edge(y);
        // Labels open above the row and the list scrolls: its own place is read each time.
        let own = row.get_bounding_client_rect().top() - by.unwrap_or(0.0);
        drag.set(Some(Drag {
            id: id.clone(),
            from: place,
            by: y - press.grip - own,
            over: target(self.app, id, place, y),
        }));
    }

    pub fn release(self, dropped: bool) {
        if self
            .press
            .try_update_value(Option::take)
            .flatten()
            .is_none()
        {
            return;
        }
        let drag = self.app.sidebar.drag.try_update(Option::take).flatten();
        if let Some(drag) = drag.filter(|_| dropped) {
            finish(self.app, drag);
        }
    }
}

/// Scrolls the list when the pointer is near one of its ends.
fn scroll_near_edge(y: f64) {
    let Some(list) = elements(".sidebar-list").into_iter().next() else {
        return;
    };
    let rect = list.get_bounding_client_rect();
    if y < rect.top() + EDGE {
        list.set_scroll_top(list.scroll_top() - SCROLL);
    } else if y > rect.bottom() - EDGE {
        list.set_scroll_top(list.scroll_top() + SCROLL);
    }
}

/// Escape gives a drag up.
pub fn cancel_on_escape(app: App) {
    crate::layout::on_escape(
        move || app.sidebar.drag.with_untracked(Option::is_some),
        move || app.sidebar.drag.set(None),
    );
}

/// Selects every row from the last one chosen to this one.
pub fn select_range(app: App, id: &ThreadId) {
    let anchor = app
        .sidebar
        .anchor
        .get_untracked()
        .or_else(|| app.router.thread_untracked());
    let rows = visible(app);
    let range = crate::state::sidebar::range(&rows, anchor.as_ref(), id);
    app.sidebar.selected.set(range.into_iter().collect());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_lands_above_the_first_middle_under_the_pointer() {
        let rows: Vec<(ThreadId, f64)> = vec![("a".into(), 10.0), ("b".into(), 30.0)];
        assert_eq!(row_under(&rows, 0.0), Some("a".into()));
        assert_eq!(row_under(&rows, 10.0), Some("b".into()));
        assert_eq!(row_under(&rows, 30.0), None);
        assert_eq!(row_under(&[], 5.0), None);
    }

    #[test]
    fn gaps_belong_to_the_part_above() {
        let zones = [
            (Some(Place::Pinned), 10.0),
            (Some(Place::Active), 50.0),
            (None, 90.0),
        ];
        assert_eq!(zone_at(&zones, 0.0), Some(Place::Pinned));
        assert_eq!(zone_at(&zones, 49.0), Some(Place::Pinned));
        assert_eq!(zone_at(&zones, 50.0), Some(Place::Active));
        assert_eq!(zone_at(&zones, 200.0), None);
        assert_eq!(zone_at(&[], 5.0), None);
    }

    #[test]
    fn the_badge_says_what_changes() {
        let verb = |from, over| {
            Drag {
                id: "t".into(),
                from,
                by: 0.0,
                over: Some(over),
            }
            .verb()
        };
        assert_eq!(verb(Place::Active, Drop::Pinned(None)), Some("Pin"));
        assert_eq!(verb(Place::Pinned, Drop::Pinned(None)), None);
        assert_eq!(verb(Place::Pinned, Drop::Active(None)), Some("Unpin"));
        assert_eq!(verb(Place::Settled, Drop::Active(None)), Some("Un-settle"));
        assert_eq!(verb(Place::Snoozed, Drop::Active(None)), Some("Wake"));
        assert_eq!(verb(Place::Working, Drop::Active(None)), None);
        assert_eq!(verb(Place::Working, Drop::Settled), Some("Settle"));
    }
}
