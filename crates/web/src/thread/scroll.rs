//! Keeps the conversation where the reader is: at the end while they follow it, on the
//! same line when rows are added above or change size.

use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::{JsCast, closure::Closure};

/// Closer to the end than this counts as being there.
const AT_END: f64 = 32.0;
/// Closer to the top than this, older rows are shown.
const NEAR_TOP: f64 = 800.0;

/// Whether to keep following the end after the position moved from `before` to `now`.
/// Rows that grow move the end away without the reader doing anything: only going up
/// means that they stopped following.
fn follows(following: bool, before: f64, now: f64, left: f64) -> bool {
    if left <= AT_END {
        true
    } else {
        following && now >= before - 1.0
    }
}

/// The element at the top of the view, and how far from the top it is.
type Place = Option<(web_sys::Element, f64)>;

#[derive(Clone, Copy)]
pub struct Scroller {
    /// What scrolls.
    pub view: NodeRef<html::Div>,
    /// The column inside.
    pub column: NodeRef<html::Div>,
    pub following: RwSignal<bool>,
    last_top: StoredValue<f64>,
    place: StoredValue<Place, LocalStorage>,
}

impl Scroller {
    pub fn new() -> Self {
        Self {
            view: NodeRef::new(),
            column: NodeRef::new(),
            following: RwSignal::new(true),
            last_top: StoredValue::new(0.0),
            place: StoredValue::new_local(None),
        }
    }

    /// Follows size changes until the calling component is unmounted. `on_top` runs when
    /// there is room for older rows.
    pub fn watch(self, on_top: Callback<()>) {
        let observer = StoredValue::new_local(None::<web_sys::ResizeObserver>);
        Effect::new(move || {
            let (Some(view), Some(column)) = (self.view.get(), self.column.get()) else {
                return;
            };
            let resized = Closure::<dyn Fn()>::new(move || {
                self.settle();
                self.ask_for_more(on_top);
            })
            .into_js_value();
            if let Ok(created) = web_sys::ResizeObserver::new(resized.unchecked_ref()) {
                created.observe(&view);
                created.observe(&column);
                observer.set_value(Some(created));
            }
        });
        on_cleanup(move || {
            if let Some(Some(observer)) = observer.try_get_value() {
                observer.disconnect();
            }
        });
    }

    /// For the scroll event of the view.
    pub fn on_scroll(self, on_top: Callback<()>) {
        let Some(view) = self.view.get_untracked() else {
            return;
        };
        let top = f64::from(view.scroll_top());
        let left = left_below(&view, top);
        let before = self.last_top.get_value();
        let following = follows(self.following.get_untracked(), before, top, left);
        crate::state::put(&self.following, following);
        self.last_top.set_value(top);
        self.remember();
        self.ask_for_more(on_top);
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

    /// Called when the reader opens something: growing must not push it out of sight.
    pub fn hold(self) {
        self.remember();
        self.following.set(false);
    }

    pub fn to_end(self) {
        self.following.set(true);
        self.settle();
    }

    /// Puts the view back at the end, or on the line that was being read.
    fn settle(self) {
        let Some(view) = self.view.try_get_untracked().flatten() else {
            return;
        };
        if self.following.get_untracked() {
            view.set_scroll_top(view.scroll_height());
        } else if let Some((element, offset)) = self.place.get_value()
            && element.is_connected()
        {
            // Zero in browsers that keep the place by themselves.
            let moved = element.get_bounding_client_rect().top() - top_of(&view) - offset;
            if moved.abs() >= 1.0 {
                view.set_scroll_top(view.scroll_top() + moved.round() as i32);
            }
        }
        let top = f64::from(view.scroll_top());
        self.last_top.set_value(top);
        // What was opened fits: the reader is still at the end.
        if left_below(&view, top) <= AT_END {
            crate::state::put(&self.following, true);
        }
    }

    fn remember(self) {
        let (Some(view), Some(column)) = (self.view.get_untracked(), self.column.get_untracked())
        else {
            return;
        };
        let top = top_of(&view);
        let rows = column.children();
        // Rows are in order from top to bottom: look for the first one that is not above.
        let (mut low, mut high) = (0, rows.length());
        while low < high {
            let middle = low + (high - low) / 2;
            let above = rows
                .item(middle)
                .is_some_and(|row| row.get_bounding_client_rect().bottom() <= top);
            if above {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let place = rows.item(low).map(|row| {
            let offset = row.get_bounding_client_rect().top() - top;
            (row, offset)
        });
        self.place.set_value(place);
    }
}

/// How much is under the view.
fn left_below(view: &web_sys::HtmlDivElement, top: f64) -> f64 {
    f64::from(view.scroll_height() - view.client_height()) - top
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
        assert!(follows(true, 500.0, 500.0, 900.0));
        assert!(follows(true, 500.0, 499.5, 900.0));
        assert!(!follows(true, 500.0, 480.0, 60.0));
        // Going back down follows again at the end, not before.
        assert!(!follows(false, 480.0, 500.0, 33.0));
        assert!(follows(false, 480.0, 508.0, 32.0));
        // A shorter conversation, moved up by the browser.
        assert!(follows(true, 500.0, 100.0, 0.0));
        // Bouncing past the end on a phone.
        assert!(follows(true, 500.0, 520.0, -20.0));
    }
}
