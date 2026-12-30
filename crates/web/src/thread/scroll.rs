//! Keeps the conversation where the reader is: at the end while they follow it, under the
//! top on the message they just sent, or on the same line when rows come, go or change size.
//!
//! The space under the last row, `room`, is as tall as needed for that place to exist. It
//! goes away as the conversation grows into it.

use crate::panel::lazy::{Lazy, MARGIN};
use crate::state::open::{Memory, Place};
use crate::ui::motion::{Along, FLIGHT, Places, after_layout, at_rest, matching, moves, unfold};
use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::{JsCast, closure::Closure};

/// Closer to the end than this counts as being there.
const AT_END: f64 = 40.0;
/// Closer to the top than this, older rows are shown. Farther than where they are drawn, so
/// that they are drawn one by one as the reader comes, and not all in the same frame.
const NEAR_TOP: f64 = MARGIN + 1500.0;
/// Between the top of the view and a message one goes to.
pub const UNDER_TOP: f64 = 24.0;
/// The part of the way left that following covers in a frame.
const GLIDE: f64 = 0.22;
/// A conversation that was just opened, or come back to, lands where it belongs instead of
/// gliding there, until nothing has changed size for `QUIET` milliseconds: at least for
/// `LANDING_LEAST`, and no longer than `LANDING_MOST` while an answer streams.
const QUIET: f64 = 600.0;
const LANDING_LEAST: f64 = 1500.0;
const LANDING_MOST: f64 = 5000.0;
/// What gives way when something opens, and what opens.
const MOVING: &str = "[data-part], .line, .line-details";
const FOLDING: &str = "[data-part], .line-details, .work-group";

/// What stays in place when the conversation changes size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    End,
    /// The message just sent, until what follows fills the view.
    Sent,
    /// The line being read.
    Line,
}

/// What to hold after the reader scrolled from `before` to `now`, with `left` pixels of
/// conversation under the view: less than none over the free space.
fn hold_after(hold: Hold, before: f64, now: f64, left: f64) -> Hold {
    if left.abs() <= AT_END {
        Hold::End
    } else if hold == Hold::End && now >= before - 1.0 && left > 0.0 {
        // Rows that grow move the end away without the reader doing anything.
        Hold::End
    } else {
        Hold::Line
    }
}

/// Whether the browser moved the view from `before` to `now` because something got shorter: it
/// can go down to `most`, is there, and `before` is out of reach. A reader who goes up leaves
/// the end, or starts from a place that is still there.
fn was_cut(before: f64, now: f64, most: f64) -> bool {
    now < before && now >= most - 1.0 && before > most + 0.5
}

/// Whether a landing that started at `start`, with a last change of size at `last`, still
/// goes on at `now`.
fn is_landing(start: f64, last: f64, now: f64) -> bool {
    now < (last + QUIET)
        .max(start + LANDING_LEAST)
        .min(start + LANDING_MOST)
}

/// Free space needed under `content` for the view to start at `top`.
fn room_for(top: f64, view: f64, content: f64) -> f64 {
    (top + view - content).max(0.0)
}

#[derive(Clone, Copy)]
pub struct Scroller {
    /// What scrolls.
    pub view: NodeRef<html::Div>,
    /// The column inside. Its children carry `data-part`.
    pub column: NodeRef<html::Div>,
    /// The free space after it.
    pub room: NodeRef<html::Div>,
    /// Tells the parts that they are near the visible ones.
    pub lazy: Lazy,
    /// The reader is at the end, or will be once the answer gets there.
    pub following: RwSignal<bool>,
    /// Notified when other rows may be in the view.
    pub moved: Trigger,
    hold: StoredValue<Hold>,
    last_top: StoredValue<f64>,
    /// The element that stays in place, and its distance from the top of the view.
    line: StoredValue<Option<(web_sys::Element, f64)>, LocalStorage>,
    gliding: StoredValue<bool>,
    /// A part above the view is about to get its real height.
    drawing: StoredValue<bool>,
    /// Height of the free space, once it has been set.
    space: StoredValue<Option<f64>>,
    memory: StoredValue<Memory>,
    /// Since when the view lands, and the last change of size meanwhile. The reader ends it.
    landing: StoredValue<Option<(f64, f64)>>,
}

impl Scroller {
    /// Starts where the reader left the thread.
    pub fn new(memory: Memory) -> Self {
        let at_end = !matches!(memory.place(), Some(Place::At { .. }));
        let view = NodeRef::new();
        Self {
            view,
            lazy: Lazy::of(view),
            column: NodeRef::new(),
            room: NodeRef::new(),
            following: RwSignal::new(at_end),
            moved: Trigger::new(),
            hold: StoredValue::new(if at_end { Hold::End } else { Hold::Line }),
            last_top: StoredValue::new(0.0),
            line: StoredValue::new_local(None),
            gliding: StoredValue::new(false),
            drawing: StoredValue::new(false),
            space: StoredValue::new(None),
            memory: StoredValue::new(memory),
            landing: StoredValue::new(None),
        }
    }

    /// Follows size changes until the calling component is unmounted. `on_top` runs when
    /// there is room for older rows.
    pub fn watch(self, on_top: Callback<()>) {
        let observer = StoredValue::new_local(None::<web_sys::ResizeObserver>);
        let size = StoredValue::new((0, 0));
        Effect::new(move || {
            let (Some(view), Some(column)) = (self.view.get(), self.column.get()) else {
                return;
            };
            self.space.set_value(None);
            self.land();
            self.hear_reader(&view);
            if let Some(Place::At { part, offset }) = self.memory.with_value(Memory::place)
                && let Some(row) = self.part(&part)
            {
                self.line.set_value(Some((row, offset)));
            } else {
                self.set_hold(Hold::End);
            }
            self.settle(false);
            let resized = Closure::<dyn Fn()>::new(move || {
                let Some(view) = self.view.try_get_untracked().flatten() else {
                    return;
                };
                // A window that changes size and what is drawn above move everything at once,
                // new text glides.
                let drew = self.drawing.try_update_value(std::mem::take) == Some(true);
                let now = (view.client_width(), view.client_height());
                let same = size.get_value() == now && !drew;
                size.set_value(now);
                let landing = self.is_landing();
                if landing {
                    self.landing.update_value(|landing| {
                        if let Some((_, last)) = landing {
                            *last = js_sys::Date::now();
                        }
                    });
                }
                self.settle(same && !landing);
                self.ask_for_more(on_top);
                self.moved.notify();
            })
            .into_js_value();
            self.lazy.on_new_blocks(move || {
                if self.hold.try_get_value() == Some(Hold::Line) {
                    self.settle(false);
                }
            });
            if let Ok(created) = web_sys::ResizeObserver::new(resized.unchecked_ref()) {
                created.observe(&view);
                created.observe(&column);
                observer.set_value(Some(created));
            }
        });
        // Back from another window or tab: what came meanwhile is not scrolled through.
        let back = move || {
            if !document().hidden() {
                self.land();
                self.settle(false);
            }
        };
        let shown = window_event_listener(leptos::ev::visibilitychange, move |_| back());
        let focused = window_event_listener(leptos::ev::focus, move |_| back());
        on_cleanup(move || {
            shown.remove();
            focused.remove();
            if let Some(Some(observer)) = observer.try_get_value() {
                observer.disconnect();
            }
        });
    }

    fn land(self) {
        let now = js_sys::Date::now();
        self.landing.try_set_value(Some((now, now)));
    }

    fn is_landing(self) -> bool {
        let landing = self.landing.try_get_value().flatten();
        landing.is_some_and(|(start, last)| is_landing(start, last, js_sys::Date::now()))
    }

    /// Whatever the reader does with the conversation is theirs from then on.
    fn hear_reader(self, view: &web_sys::HtmlDivElement) {
        let heard = Closure::<dyn Fn()>::new(move || {
            self.landing.try_set_value(None);
        })
        .into_js_value();
        for kind in ["wheel", "touchstart", "pointerdown", "keydown"] {
            let _ = view.add_event_listener_with_callback(kind, heard.unchecked_ref());
        }
    }

    /// For the scroll event of the view.
    pub fn on_scroll(self, on_top: Callback<()>) {
        let Some(view) = self.view.get_untracked() else {
            return;
        };
        let top = f64::from(view.scroll_top());
        let before = self.last_top.get_value();
        let most = f64::from(view.scroll_height() - view.client_height());
        // A row that got shorter under the view is not the reader reaching the end. Nor is
        // the reader the one who moved a view that is landing at its end.
        let hold = self.hold.get_value();
        if (hold != Hold::End && was_cut(before, top, most))
            || (hold == Hold::End && top < before && self.is_landing())
        {
            self.settle(false);
        } else if (top - before).abs() >= 1.0 {
            // Not our own doing.
            let left = self.content() - top - f64::from(view.client_height());
            self.set_hold(hold_after(self.hold.get_value(), before, top, left));
            self.see_end(left);
            self.last_top.set_value(top);
            self.remember();
            self.fit(&view, top);
        }
        self.ask_for_more(on_top);
        self.moved.notify();
    }

    pub fn ask_for_more(self, on_top: Callback<()>) {
        let near = self
            .view
            .try_get_untracked()
            .flatten()
            .is_some_and(|view| f64::from(view.scroll_top()) < NEAR_TOP);
        if near {
            on_top.run(());
        }
    }

    /// Called when the reader opens or closes something: what they pressed must not move.
    /// What is under it slides to its new place, and what was added unfolds.
    pub fn hold(self) {
        let places = Places::of(self.near(MOVING), Along::Y);
        // All of it: what was out of sight and comes closer is not new.
        let known = self.column.get_untracked();
        let known = known.map_or_else(Vec::new, |column| matching(&column, FOLDING));
        after_layout(move || {
            places.play();
            if moves() {
                let mut added = self.near(FOLDING);
                added.retain(|now| !known.contains(now));
                unfold(&added);
            }
        });
        self.set_hold(Hold::Line);
        let pressed = crate::ui::focused().and_then(|element| self.part_of(&element));
        match pressed {
            Some(row) => self.keep(row),
            None => self.remember(),
        }
    }

    /// A part gets its real height instead of a guess: what is under it must not glide.
    pub fn will_draw(self, part: &web_sys::Element) {
        let is_above = self
            .view
            .get_untracked()
            .is_some_and(|view| at_rest(part).0 < top_of(&view));
        if is_above {
            self.drawing.set_value(true);
        }
    }

    pub fn to_end(self) {
        self.set_hold(Hold::End);
        self.settle(false);
        self.lazy.catch_up();
    }

    /// Puts the last row the user wrote under the top, with room for the answer. It leaves
    /// the message field for there, and what was on screen goes up with it.
    /// Returns whether the row was there.
    pub fn to_sent(self, part: &str) -> bool {
        let mut places = Places::of(self.near("[data-part]"), Along::Y);
        if !self.go(part) {
            return false;
        }
        self.set_hold(Hold::Sent);
        if let (Some(row), Some(field)) = (self.part(part), self.field()) {
            places.start(&row, field);
            land(row);
        }
        after_layout(move || places.play());
        true
    }

    /// The top of the message field on the screen.
    fn field(self) -> Option<f64> {
        let foot = self.view.get_untracked()?.parent_element()?;
        let card = foot.query_selector(".composer-card").ok()??;
        Some(card.get_bounding_client_rect().top())
    }

    /// What matches in the view or in the screen after it.
    fn near(self, selector: &str) -> Vec<web_sys::HtmlElement> {
        let Some((view, column)) = self.view.get_untracked().zip(self.column.get_untracked())
        else {
            return Vec::new();
        };
        let view = view.get_bounding_client_rect();
        let end = view.bottom() + view.height();
        let mut found = matching(&column, selector);
        found.retain(|element| {
            let rect = element.get_bounding_client_rect();
            rect.bottom() > view.top() && rect.top() < end
        });
        found
    }

    /// Shows a part of the conversation near the top. Returns whether it is on screen.
    pub fn go(self, part: &str) -> bool {
        let Some(row) = self.part(part) else {
            return false;
        };
        self.line.set_value(Some((row, UNDER_TOP)));
        self.set_hold(Hold::Line);
        self.settle(false);
        // The rows above may get their real height now. This one stays the one that is held,
        // where it should be and not where they have pushed it meanwhile.
        self.lazy.catch_up();
        self.save();
        true
    }

    /// Shows a line, `within` pixels under the top of the part it is in, unless it is on
    /// screen already.
    pub fn show(self, part: web_sys::Element, within: f64) {
        let Some(view) = self.view.get_untracked() else {
            return;
        };
        let open = f64::from(view.client_height() - self.covered());
        let from_top = at_rest(&part).0 - top_of(&view) + within;
        if (UNDER_TOP * 2.0..open - UNDER_TOP * 2.0).contains(&from_top) {
            return;
        }
        let top = f64::from(view.scroll_top()) + from_top - open / 3.0;
        if top + f64::from(view.client_height()) >= self.content() {
            return self.to_end();
        }
        self.line.set_value(Some((part, open / 3.0 - within)));
        self.set_hold(Hold::Line);
        self.settle(false);
        self.lazy.catch_up();
        self.remember();
    }

    /// How much of the view is under the message field: the last thing in the column.
    fn covered(self) -> i32 {
        let foot = self
            .column
            .try_get_untracked()
            .flatten()
            .and_then(|column| column.last_element_child());
        foot.map_or(0, |foot| foot.client_height())
    }

    /// Moves by a part of the view, for the keys that do so from the message field.
    pub fn page(self, down: bool) {
        self.landing.set_value(None);
        if let Some(view) = self.view.get_untracked() {
            let step = (view.client_height() - self.covered()) * 85 / 100;
            view.scroll_by_with_x_and_y(0.0, f64::from(if down { step } else { -step }));
        }
    }

    fn set_hold(self, hold: Hold) {
        self.hold.set_value(hold);
        crate::state::put(&self.following, hold != Hold::Line);
    }

    /// Height of the conversation without the free space.
    fn content(self) -> f64 {
        self.column
            .try_get_untracked()
            .flatten()
            .map_or(0.0, |column| f64::from(column.offset_height()))
    }

    /// Makes the free space just enough for the view to be at `top`.
    fn fit(self, view: &web_sys::HtmlDivElement, top: f64) {
        let height = room_for(top, view.client_height().into(), self.content()).ceil();
        // Writing the same height again would cost a layout on every frame of a scroll.
        if self.space.get_value() == Some(height) {
            return;
        }
        if let Some(room) = self.room.try_get_untracked().flatten() {
            let _ =
                web_sys::HtmlElement::style(&room).set_property("height", &format!("{height}px"));
            self.space.set_value(Some(height));
        }
    }

    fn move_to(self, view: &web_sys::HtmlDivElement, top: f64) {
        let top = top.max(0.0);
        self.fit(view, top);
        view.set_scroll_top(top.round() as i32);
        self.last_top.set_value(view.scroll_top().into());
    }

    /// Puts the view back at the end, or on what stays in place.
    fn settle(self, smooth: bool) {
        let Some(view) = self.view.try_get_untracked().flatten() else {
            return;
        };
        if self.hold.get_value() == Hold::Sent && self.line_top(&view).is_some() {
            let line = self.line_top(&view).unwrap_or_default();
            if room_for(line, view.client_height().into(), self.content()) > 0.0 {
                self.move_to(&view, line);
                return;
            }
            self.set_hold(Hold::End);
        }
        match self.hold.get_value() {
            Hold::End | Hold::Sent => self.follow(&view, smooth),
            Hold::Line => match self.line_top(&view) {
                Some(top) => {
                    self.move_to(&view, top);
                    self.come_back(&view);
                }
                None => self.lose_line(&view),
            },
        }
        self.save();
    }

    /// Where the view starts when the held element is at its place.
    fn line_top(self, view: &web_sys::HtmlDivElement) -> Option<f64> {
        let (element, offset) = self.line.get_value()?;
        if !element.is_connected() {
            return None;
        }
        let from_top = at_rest(&element).0 - top_of(view);
        Some(f64::from(view.scroll_top()) + from_top - offset)
    }

    /// The line that was read went away with its turn: what is left shows from its end, or
    /// the line now at the same height is held.
    fn lose_line(self, view: &web_sys::HtmlDivElement) {
        let end = self.content() - f64::from(view.client_height());
        if f64::from(view.scroll_top()) >= end - AT_END {
            self.set_hold(Hold::End);
            self.follow(view, false);
        } else {
            self.remember();
            self.come_back(view);
        }
    }

    /// What was opened fits: the reader is still at the end.
    fn come_back(self, view: &web_sys::HtmlDivElement) {
        let bottom = f64::from(view.scroll_top() + view.client_height());
        let left = self.content() - bottom;
        if (0.0..=AT_END).contains(&left) {
            self.set_hold(Hold::End);
        }
        self.see_end(left);
    }

    /// Nothing is left to go to when the end shows, with free space under it or not.
    fn see_end(self, left: f64) {
        let following = self.hold.get_value() != Hold::Line || left <= AT_END;
        crate::state::put(&self.following, following);
    }

    fn follow(self, view: &web_sys::HtmlDivElement, smooth: bool) {
        let end = (self.content() - f64::from(view.client_height())).max(0.0);
        let top = f64::from(view.scroll_top());
        let near = end > top && end - top < f64::from(view.client_height());
        if !(smooth && near) || !moves() || self.is_landing() {
            self.move_to(view, end);
        } else if !self.gliding.get_value() {
            self.gliding.set_value(true);
            self.fit(view, top);
            request_animation_frame(move || self.glide());
        }
    }

    fn glide(self) {
        let going = self
            .hold
            .try_get_value()
            .is_some_and(|hold| hold == Hold::End);
        let view = self.view.try_get_untracked().flatten().filter(|_| going);
        let Some(view) = view else {
            self.gliding.try_set_value(false);
            return;
        };
        let end = (self.content() - f64::from(view.client_height())).max(0.0);
        let top = f64::from(view.scroll_top());
        let step = ((end - top) * GLIDE).max(1.0);
        if end - top <= 1.0 || self.is_landing() {
            self.move_to(&view, end);
            self.gliding.set_value(false);
        } else {
            self.move_to(&view, (top + step).min(end));
            request_animation_frame(move || self.glide());
        }
    }

    /// What is drawn, by name, from top to bottom.
    pub fn parts(self) -> Vec<(String, web_sys::Element)> {
        let Some(column) = self.column.try_get_untracked().flatten() else {
            return Vec::new();
        };
        let rows = column.children();
        (0..rows.length())
            .filter_map(|at| rows.item(at))
            .filter_map(|row| Some((row.get_attribute("data-part")?, row)))
            .collect()
    }

    /// The names of the first and last parts in the view.
    pub fn span(self) -> Option<(String, String)> {
        let first = self.first_row()?;
        let view = self.view.try_get_untracked().flatten()?;
        let bottom = view.get_bounding_client_rect().bottom() - f64::from(self.covered());
        let mut last = first.clone();
        while let Some(next) = last.next_element_sibling() {
            if at_rest(&next).0 >= bottom {
                break;
            }
            last = next;
        }
        // Not everything in the column is a part.
        let first = named(first, |row| row.next_element_sibling());
        let last = named(last, |row| row.previous_element_sibling())?;
        Some((first.unwrap_or_else(|| last.clone()), last))
    }

    /// Free space at the left of the text.
    pub fn gutter(self) -> f64 {
        let text = || {
            let column = self.column.try_get_untracked().flatten()?;
            let style = window().get_computed_style(&column).ok()??;
            let padding = style.get_property_value("padding-left").ok()?;
            padding.strip_suffix("px")?.parse().ok()
        };
        text().unwrap_or(0.0)
    }

    /// The child of the column that carries this name.
    fn part(self, name: &str) -> Option<web_sys::Element> {
        let rows = self.column.get_untracked()?.children();
        (0..rows.length())
            .rev()
            .filter_map(|at| rows.item(at))
            .find(|row| row.get_attribute("data-part").as_deref() == Some(name))
    }

    /// The child of the column that holds an element.
    fn part_of(self, element: &web_sys::Element) -> Option<web_sys::Element> {
        let column: web_sys::Element = self.column.get_untracked()?.into();
        let mut row = element.closest("[data-part]").ok()??;
        // The parts of a subagent are inside those of the conversation.
        while row.parent_element()? != column {
            row = row.parent_element()?.closest("[data-part]").ok()??;
        }
        Some(row)
    }

    fn keep(self, row: web_sys::Element) {
        if let Some(view) = self.view.get_untracked() {
            let offset = at_rest(&row).0 - top_of(&view);
            self.line.set_value(Some((row, offset)));
            self.save();
        }
    }

    /// Holds the first row in the view.
    fn remember(self) {
        if let Some(row) = self.first_row() {
            self.keep(row);
        }
    }

    fn first_row(self) -> Option<web_sys::Element> {
        let view = self.view.try_get_untracked().flatten()?;
        let column = self.column.try_get_untracked().flatten()?;
        let top = top_of(&view);
        let rows = column.children();
        // Rows are in order from top to bottom: look for the first one that is not above.
        let (mut low, mut high) = (0, rows.length());
        while low < high {
            let middle = low + (high - low) / 2;
            let above = rows.item(middle).is_some_and(|row| at_rest(&row).1 <= top);
            if above {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        rows.item(low)
    }

    /// For the next time this thread is opened.
    fn save(self) {
        let place = match self.hold.get_value() {
            Hold::End | Hold::Sent => Some(Place::End),
            Hold::Line => self.line.with_value(|line| {
                let (row, offset) = line.as_ref()?;
                let part = row.get_attribute("data-part")?;
                Some(Place::At {
                    part,
                    offset: *offset,
                })
            }),
        };
        if let Some(place) = place {
            self.memory.with_value(|memory| memory.set_place(place));
        }
    }
}

/// What comes under a message on its way up shows once it has made room: `[data-landing]` in
/// `styles/motion.css`.
fn land(row: web_sys::Element) {
    if moves() && row.set_attribute("data-landing", "").is_ok() {
        set_timeout(
            move || {
                let _ = row.remove_attribute("data-landing");
            },
            FLIGHT,
        );
    }
}

/// The name of a row, or of the closest one in a direction that has a name.
fn named(
    row: web_sys::Element,
    next: impl Fn(&web_sys::Element) -> Option<web_sys::Element>,
) -> Option<String> {
    let mut row = Some(row);
    while let Some(at) = row {
        if let Some(name) = at.get_attribute("data-part") {
            return Some(name);
        }
        row = next(&at);
    }
    None
}

fn top_of(view: &web_sys::HtmlDivElement) -> f64 {
    view.get_bounding_client_rect().top()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_going_up_stops_following() {
        // The end moved away because rows grew.
        assert_eq!(hold_after(Hold::End, 500.0, 500.0, 900.0), Hold::End);
        assert_eq!(hold_after(Hold::End, 500.0, 499.5, 900.0), Hold::End);
        assert_eq!(hold_after(Hold::End, 500.0, 480.0, 60.0), Hold::Line);
        // Going back down follows again at the end, not before.
        assert_eq!(hold_after(Hold::Line, 480.0, 500.0, 41.0), Hold::Line);
        assert_eq!(hold_after(Hold::Line, 480.0, 508.0, 40.0), Hold::End);
        // A shorter conversation, moved up by the browser.
        assert_eq!(hold_after(Hold::End, 500.0, 100.0, 0.0), Hold::End);
        // Bouncing past the end on a phone.
        assert_eq!(hold_after(Hold::End, 500.0, 520.0, -20.0), Hold::End);
    }

    #[test]
    fn scrolling_over_the_free_space_holds_the_line() {
        assert_eq!(hold_after(Hold::Sent, 500.0, 450.0, -300.0), Hold::Line);
        assert_eq!(hold_after(Hold::End, 500.0, 520.0, -41.0), Hold::Line);
    }

    #[test]
    fn a_view_that_the_browser_moved_is_at_the_very_end() {
        assert!(was_cut(204.0, 201.0, 201.0));
        assert!(was_cut(204.0, 201.0, 201.9));
        // The reader went up, by a little or by a lot.
        assert!(!was_cut(204.0, 201.0, 204.0));
        assert!(!was_cut(204.0, 0.0, 204.0));
        // By the smallest step, with free space that keeps the start within reach.
        assert!(!was_cut(204.0, 203.0, 204.0));
        // Down, or nowhere.
        assert!(!was_cut(201.0, 204.0, 204.0));
        assert!(!was_cut(204.0, 204.0, 204.0));
    }

    #[test]
    fn a_landing_ends_once_all_is_still_or_after_a_while() {
        assert!(is_landing(0.0, 0.0, LANDING_LEAST - 1.0));
        assert!(!is_landing(0.0, 0.0, LANDING_LEAST));
        // Still changing size.
        assert!(is_landing(0.0, 2000.0, 2000.0 + QUIET - 1.0));
        assert!(!is_landing(0.0, 2000.0, 2000.0 + QUIET));
        // An answer that streams does not keep it for ever.
        assert!(!is_landing(0.0, LANDING_MOST - 1.0, LANDING_MOST));
    }

    #[test]
    fn the_free_space_shrinks_as_the_answer_grows() {
        assert_eq!(room_for(900.0, 600.0, 1000.0), 500.0);
        assert_eq!(room_for(900.0, 600.0, 1499.0), 1.0);
        assert_eq!(room_for(900.0, 600.0, 1500.0), 0.0);
        assert_eq!(room_for(900.0, 600.0, 9000.0), 0.0);
        assert_eq!(room_for(0.0, 600.0, 0.0), 600.0);
    }
}
