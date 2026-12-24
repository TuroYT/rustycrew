//! Selecting lines of a diff or a file and commenting on them.

use crate::app::App;
use crate::ui::{Button, Kind};
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::{ReviewComment, ThreadId};
use std::ops::RangeInclusive;
use wasm_bindgen::JsCast;

/// The attribute that carries the index of a line. Put it on the numbers to press.
const LINE: &str = "data-line";
const SIDE: &str = "data-side";

/// A column of a side by side diff. Lines picked there leave out the other column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Self::Old => "old",
            Self::New => "new",
        }
    }
}

/// Lines of one file, by index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
    pub path: String,
    /// `None` when old and new lines are in one column.
    pub side: Option<Side>,
    /// Where the selection began.
    from: usize,
    to: usize,
}

impl Picked {
    pub fn lines(&self) -> RangeInclusive<usize> {
        self.from.min(self.to)..=self.from.max(self.to)
    }

    pub fn last(&self) -> usize {
        self.from.max(self.to)
    }
}

/// The selection after a press on a line: a new one, or the current one stretched.
fn press(
    now: Option<Picked>,
    path: &str,
    side: Option<Side>,
    line: usize,
    stretch: bool,
) -> Picked {
    match now {
        Some(picked) if stretch && picked.path == path && picked.side == side => {
            Picked { to: line, ..picked }
        }
        _ => Picked {
            path: path.to_owned(),
            side,
            from: line,
            to: line,
        },
    }
}

#[derive(Clone, Copy)]
pub struct Notes {
    app: App,
    thread_id: StoredValue<ThreadId>,
    pub picked: RwSignal<Option<Picked>>,
    /// The lines are chosen and the comment is being written.
    pub writing: RwSignal<bool>,
    dragging: RwSignal<bool>,
    text: RwSignal<String>,
}

impl Notes {
    pub fn new(app: App, thread_id: &ThreadId) -> Self {
        let notes = Self {
            app,
            thread_id: StoredValue::new(thread_id.clone()),
            picked: RwSignal::new(None),
            writing: RwSignal::new(false),
            dragging: RwSignal::new(false),
            text: RwSignal::new(String::new()),
        };
        let released = window_event_listener(leptos::ev::pointerup, move |_| {
            if notes.dragging.get_untracked() {
                notes.dragging.set(false);
                notes.writing.set(true);
            }
        });
        let cancelled = window_event_listener(leptos::ev::pointercancel, move |_| {
            if notes.dragging.get_untracked() {
                notes.cancel();
            }
        });
        on_cleanup(move || {
            released.remove();
            cancelled.remove();
        });
        notes
    }

    /// Read-only devices send no messages, so they have nothing to comment.
    pub fn allowed(&self) -> bool {
        untrack(|| self.app.shell.full_access())
    }

    /// Opens the comment box for lines chosen without a pointer.
    pub fn pick(&self, path: &str, side: Option<Side>, lines: RangeInclusive<usize>) {
        self.picked.set(Some(Picked {
            path: path.to_owned(),
            side,
            from: *lines.start(),
            to: *lines.end(),
        }));
        self.writing.set(true);
    }

    pub fn cancel(&self) {
        self.picked.set(None);
        self.writing.set(false);
        self.dragging.set(false);
    }

    /// Whether the box belongs under this line. Tracked.
    pub fn is_written_under(&self, path: &str, line: usize) -> bool {
        self.writing.get()
            && self.picked.with(|picked| {
                picked
                    .as_ref()
                    .is_some_and(|picked| picked.last() == line && picked.path == path)
            })
    }

    /// Whether a line is selected. Tracked.
    pub fn has(&self, path: &str, side: Option<Side>, line: usize) -> bool {
        self.picked.with(|picked| {
            picked.as_ref().is_some_and(|picked| {
                picked.lines().contains(&line)
                    && picked.path == path
                    && (picked.side.is_none() || picked.side == side)
            })
        })
    }

    /// For `pointerdown` on the element holding the lines of `path`.
    pub fn on_press(&self, event: &web_sys::PointerEvent, path: &str) {
        if event.button() != 0 || !self.allowed() {
            return;
        }
        let Some((side, line)) = line_of(event) else {
            return;
        };
        event.prevent_default();
        // Fingers cannot drag here, that scrolls. A second tap stretches instead.
        let tapped = event.pointer_type() == "touch" && self.writing.get_untracked();
        let stretch = event.shift_key() || tapped;
        self.picked
            .update(|picked| *picked = Some(press(picked.take(), path, side, line, stretch)));
        self.writing.set(false);
        self.dragging.set(true);
    }

    /// For `pointerover` on the same element.
    pub fn on_hover(&self, event: &web_sys::PointerEvent, path: &str) {
        if !self.dragging.get_untracked() {
            return;
        }
        let Some((side, line)) = line_of(event) else {
            return;
        };
        let same = self.picked.with_untracked(|picked| {
            picked
                .as_ref()
                .is_some_and(|p| p.path == path && p.side == side && p.to != line)
        });
        if same {
            self.picked.update(|picked| {
                if let Some(picked) = picked {
                    picked.to = line;
                }
            });
        }
    }
}

/// The line whose row the pointer is on, and its column.
fn line_of(event: &web_sys::PointerEvent) -> Option<(Option<Side>, usize)> {
    let target = event.target()?.dyn_into::<web_sys::Element>().ok()?;
    let row = target.closest(&format!("[{LINE}]")).ok()??;
    // Pressing the code selects its text as usual.
    if event.type_() == "pointerdown" && target.closest(".ln").ok()?.is_none() {
        return None;
    }
    let side = match row.get_attribute(SIDE).as_deref() {
        Some("old") => Some(Side::Old),
        Some("new") => Some(Side::New),
        _ => None,
    };
    Some((side, row.get_attribute(LINE)?.parse().ok()?))
}

/// Where a comment on the selected lines is written.
#[component]
pub fn CommentBox(
    notes: Notes,
    /// Turns the text into the comment for the selected lines.
    #[prop(into)]
    make: Callback<String, Option<ReviewComment>>,
) -> impl IntoView {
    let field = NodeRef::<html::Textarea>::new();
    Effect::new(move || {
        if let Some(field) = field.get() {
            let options = web_sys::FocusOptions::new();
            options.set_prevent_scroll(true);
            let _ = field.focus_with_options(&options);
        }
    });
    let add = move || {
        let text = notes.text.get_untracked();
        if text.trim().is_empty() {
            return;
        }
        if let Some(comment) = make.run(text) {
            let app = notes.app;
            notes.thread_id.with_value(|id| app.review.add(id, comment));
            notes.text.set(String::new());
            notes.cancel();
            app.ui.toasts.info("Comment added to your next message");
        }
    };
    view! {
        <div class="comment-box">
            <textarea
                class="input" rows="3" dir="auto" node_ref=field
                aria-label="Comment on the selected lines"
                placeholder="What should change here?"
                bind:value=notes.text
                on:keydown=move |event| match event.key().as_str() {
                    "Escape" => {
                        event.stop_propagation();
                        notes.cancel();
                    }
                    "Enter" if event.ctrl_key() || event.meta_key() => {
                        event.prevent_default();
                        add();
                    }
                    _ => {}
                }
            ></textarea>
            <div class="comment-actions">
                <Button kind=Kind::Ghost on:click=move |_| notes.cancel()>"Cancel"</Button>
                <Button
                    kind=Kind::Primary on:click=move |_| add()
                    disabled=Signal::derive(move || notes.text.with(|text| text.trim().is_empty()))
                >"Add to message"</Button>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressing_starts_and_stretching_extends_both_ways() {
        let start = press(None, "a", None, 5, true);
        assert_eq!(start.lines(), 5..=5);
        let up = press(Some(start.clone()), "a", None, 2, true);
        assert_eq!((up.lines(), up.last()), (2..=5, 5));
        let down = press(Some(up), "a", None, 9, true);
        assert_eq!(down.lines(), 5..=9);
        assert_eq!(press(Some(down), "a", None, 1, false).lines(), 1..=1);
    }

    #[test]
    fn another_file_or_column_starts_over() {
        let start = press(None, "a", Some(Side::Old), 5, false);
        assert_eq!(
            press(Some(start.clone()), "b", Some(Side::Old), 7, true).lines(),
            7..=7
        );
        assert_eq!(
            press(Some(start), "a", Some(Side::New), 7, true).lines(),
            7..=7
        );
    }
}
