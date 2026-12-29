//! One mark per message of the user, at the left of the conversation: it shows where the
//! reader is and goes elsewhere. Styles: `styles/thread.css`.

use super::chat::{Chat, row_key};
use super::markdown::words;
use super::timeline::Window;
use crate::ui::{Icon, IconButton, Kind, Size};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::ItemBody;

/// From one mark to the next, when there is room.
const SPACING: usize = 8;
/// Marks closer than this are one.
const CLOSEST: f64 = 5.0;
/// Where the marks start.
const LEFT: f64 = 32.0;
const WIDTH: f64 = 40.0;
/// Room for the arrows.
const REACH: f64 = 14.0;
/// A margin this wide is not needed by the text: the marks stay.
const LASTING: f64 = 48.0;

/// A message of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stop {
    key: String,
    ordinal: i64,
    text: String,
}

/// How many marks fit.
fn marks(stops: usize, height: f64) -> usize {
    if height <= 0.0 {
        return stops;
    }
    stops.min(((height / CLOSEST) as usize + 1).max(2))
}

/// The mark of a message.
fn mark_of(stop: usize, stops: usize, marks: usize) -> usize {
    if marks >= stops {
        return stop;
    }
    (stop as f64 / (stops - 1) as f64 * (marks - 1) as f64).round() as usize
}

/// The message at a height, from 0 to 1.
fn stop_at(place: f64, stops: usize) -> usize {
    let last = stops.saturating_sub(1);
    ((place.clamp(0.0, 1.0) * last as f64).round() as usize).min(last)
}

fn percent(at: usize, count: usize) -> f64 {
    match count {
        0 | 1 => 0.0,
        _ => at.min(count - 1) as f64 / (count - 1) as f64 * 100.0,
    }
}

/// The messages whose turn is in the view, which goes from one ordinal to another.
fn in_view(ordinals: &[i64], first: i64, last: i64) -> Option<(usize, usize)> {
    let end = ordinals.partition_point(|ordinal| *ordinal <= last);
    let start = ordinals.partition_point(|ordinal| *ordinal <= first);
    let end = end.checked_sub(1)?;
    Some((start.saturating_sub(1).min(end), end))
}

/// The message being read: the first one in the view, or that of the turn which fills it.
fn current(ordinals: &[i64], first: i64, last: i64) -> Option<usize> {
    let next = ordinals.partition_point(|ordinal| *ordinal < first);
    match ordinals.get(next) {
        Some(ordinal) if *ordinal <= last => Some(next),
        _ => next.checked_sub(1),
    }
}

/// Where the part that takes the pointer starts, and its width.
fn strip(gutter: f64) -> (f64, f64) {
    if gutter < LEFT + REACH {
        (0.0, gutter.clamp(0.0, 8.0))
    } else {
        (LEFT, WIDTH.min(gutter.floor() - LEFT))
    }
}

/// What the reader sees of the conversation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    seen: Option<(usize, usize)>,
    current: Option<usize>,
    gutter: f64,
    height: f64,
}

#[component]
pub fn Minimap() -> impl IntoView {
    let chat = Chat::expect();
    let window = expect_context::<Window>();
    let rows = RwSignal::from(chat.state().rows);
    let stops = Memo::new(move |_| {
        rows.with(|rows| {
            let mine = rows.iter().filter(|row| row.parent_id.is_none());
            mine.filter_map(|row| {
                let text = row.body.with_untracked(|body| match body {
                    ItemBody::User { text, .. } => Some(text.trim().to_owned()),
                    _ => None,
                })?;
                Some(Stop {
                    key: row_key(row),
                    ordinal: row.ordinal,
                    text,
                })
            })
            .collect::<Vec<_>>()
        })
    });
    let count = Memo::new(move |_| stops.with(Vec::len));
    let look = RwSignal::new(Look::default());
    let rail = NodeRef::<html::Div>::new();
    let waiting = StoredValue::new(false);
    Effect::new(move || {
        chat.scroller.moved.track();
        stops.track();
        window.all.track();
        if waiting.get_value() {
            return;
        }
        waiting.set_value(true);
        request_animation_frame(move || {
            waiting.try_set_value(false);
            let Some((first, last)) = chat.scroller.span().and_then(|(first, last)| {
                let ordinal = |key: &str| {
                    let all = window.all.try_get_untracked()?;
                    Some(all.iter().find(|block| block.key == key)?.ordinal)
                };
                Some((ordinal(&first)?, ordinal(&last)?))
            }) else {
                return;
            };
            let ordinals: Vec<i64> = stops
                .try_with_untracked(|stops| stops.iter().map(|stop| stop.ordinal).collect())
                .unwrap_or_default();
            let height = rail.try_get_untracked().flatten();
            let next = Look {
                seen: in_view(&ordinals, first, last),
                current: current(&ordinals, first, last),
                gutter: chat.scroller.gutter(),
                height: height.map_or(0.0, |rail| rail.offset_height().into()),
            };
            if look.try_get_untracked().is_some_and(|known| known != next) {
                look.set(next);
            }
        });
    });
    view! {
        <Show when={move || count.get() >= 2}>
            <Rail stops look rail/>
        </Show>
    }
}

#[component]
fn Rail(stops: Memo<Vec<Stop>>, look: RwSignal<Look>, rail: NodeRef<html::Div>) -> impl IntoView {
    let chat = Chat::expect();
    let window = expect_context::<Window>();
    let count = Memo::new(move |_| stops.with(Vec::len));
    let drawn = Memo::new(move |_| marks(count.get(), look.with(|look| look.height)));
    // The message whose words are shown.
    let shown = RwSignal::new(None::<usize>);
    let at = Memo::new(move |_| shown.get().filter(|at| *at < count.get()));
    let current = Memo::new(move |_| {
        look.with(|look| look.current)
            .filter(|at| *at < count.get())
    });
    let go = move |at: usize| {
        let Some(key) = stops.with_untracked(|stops| stops.get(at).map(|stop| stop.key.clone()))
        else {
            return;
        };
        window.reveal(&key);
        // Once it is drawn.
        request_animation_frame(move || {
            chat.scroller.go(&key);
        });
    };
    let previous = Signal::derive(move || current.get().and_then(|at| at.checked_sub(1)));
    let next = Signal::derive(move || {
        let next = current.get()? + 1;
        (next < count.get() && !chat.scroller.following.get()).then_some(next)
    });
    let step = move |to: Option<usize>| {
        if let Some(to) = to {
            go(to);
        }
    };
    let pointed = move |event: &web_sys::MouseEvent| {
        let rail = rail.get_untracked()?.get_bounding_client_rect();
        let place = (f64::from(event.client_y()) - rail.top()) / rail.height().max(1.0);
        Some(stop_at(place, count.get_untracked()))
    };
    let on_click = move |event: web_sys::MouseEvent| {
        // From the keyboard.
        if event.detail() == 0 {
            return step(at.get_untracked().or(current.get_untracked()));
        }
        step(pointed(&event));
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        let last = count.get_untracked().saturating_sub(1);
        let from = at.get_untracked().or(current.get_untracked()).unwrap_or(0);
        let to = match event.key().as_str() {
            "ArrowDown" => (from + 1).min(last),
            "ArrowUp" => from.saturating_sub(1),
            "Home" => 0,
            "End" => last,
            "Escape" if at.get_untracked().is_some() => {
                event.prevent_default();
                event.stop_propagation();
                return shown.set(None);
            }
            _ => return,
        };
        event.prevent_default();
        shown.set(Some(to));
    };
    let mark = move |index: usize| {
        let seen = Memo::new(move |_| {
            let (stops, marks) = (count.get(), drawn.get());
            look.with(|look| look.seen).is_some_and(|(first, last)| {
                let of = |stop: usize| mark_of(stop.min(stops.saturating_sub(1)), stops, marks);
                (of(first)..=of(last)).contains(&index)
            })
        });
        let near = Memo::new(move |_| {
            let here = mark_of(at.get()?, count.get(), drawn.get());
            Some(here.abs_diff(index)).filter(|away| *away <= 2)
        });
        view! {
            <span
                class="minimap-mark" class:seen=seen data-near=move || near.get().map(|n| n.to_string())
                style=move || format!("top: {}%", percent(index, drawn.get()))
            ></span>
        }
    };
    let left = move || strip(look.with(|look| look.gutter));
    let text = move || {
        at.get().or(current.get()).and_then(|at| {
            stops.with(|stops| stops.get(at).map(|stop| label(&stop.text).to_owned()))
        })
    };
    let height = move || (count.get().saturating_sub(1) * SPACING).max(1);
    view! {
        <nav
            class="minimap" class:lasting=move || look.with(|look| look.gutter >= LASTING)
            aria-label=t!("Messages", "Messages")
        >
            <div
                class="minimap-rail" node_ref=rail
                // A style, not translated.
                style=move || format!("--natural: {}px; left: {}px; width: {}px", height(), left().0, left().1)
            >
                <span class="minimap-step">
                    <IconButton
                        icon=Icon::ChevronUp label=t!("Previous turn", "Tour précédent") kind=Kind::GhostMuted size=Size::Micro
                        disabled=Signal::derive(move || previous.get().is_none())
                        on:click=move |_| step(previous.get_untracked())
                    />
                </span>
                <button
                    type="button" class="minimap-strip"
                    data-takes-escape=move || at.get().is_some().then_some("")
                    aria-label=move || t!(format!("Jump to message: {}", text().unwrap_or_default()), format!("Aller au message : {}", text().unwrap_or_default()))
                    on:pointerdown=move |event| event.prevent_default()
                    on:mousemove=move |event| shown.set(pointed(&event))
                    on:mouseleave=move |_| shown.set(None)
                    on:focus=move |_| shown.set(at.get_untracked().or(current.get_untracked()).or(Some(0)))
                    on:blur=move |_| { shown.try_set(None); }
                    on:keydown=on_key on:click=on_click
                >
                    <For each=move || 0..drawn.get() key=|at| *at children=mark/>
                </button>
                <span class="minimap-step minimap-next">
                    <IconButton
                        icon=Icon::ChevronDown label=t!("Next turn", "Tour suivant") kind=Kind::GhostMuted size=Size::Micro
                        disabled=Signal::derive(move || next.get().is_none())
                        on:click=move |_| step(next.get_untracked())
                    />
                </span>
                {move || at.get().map(|at| view! { <Preview stops at/> })}
            </div>
        </nav>
    }
}

fn label(text: &str) -> &str {
    let line = text.lines().find(|line| !line.trim().is_empty());
    line.map_or(t!("Your message", "Votre message"), str::trim)
}

/// What was asked, and how it ended.
#[component]
fn Preview(stops: Memo<Vec<Stop>>, at: usize) -> impl IntoView {
    let chat = Chat::expect();
    let rows = chat.state().rows;
    let (asked, from, to, count) = stops.with_untracked(|stops| {
        let ordinal = |at: usize| stops.get(at).map(|stop| stop.ordinal);
        let text = stops
            .get(at)
            .map_or("", |stop| label(&stop.text))
            .to_owned();
        (
            text,
            ordinal(at).unwrap_or(i64::MAX),
            ordinal(at + 1).unwrap_or(i64::MAX),
            stops.len(),
        )
    });
    let answer = rows.with_untracked(|rows| {
        rows.iter()
            .rev()
            .filter(|row| row.parent_id.is_none() && row.ordinal > from && row.ordinal < to)
            .filter(|row| {
                row.body
                    .with_untracked(|body| matches!(body, ItemBody::Assistant { .. }))
            })
            .map(|row| row.text.with_untracked(|text| words(text)))
            .find(|text| !text.trim().is_empty())
    });
    view! {
        <div
            class="minimap-preview floating" aria-hidden="true"
            style=format!("top: {}%", percent(at, count))
        >
            <strong class="truncate" dir="auto">{asked}</strong>
            {answer.map(|answer| {
                // Three lines show.
                let start: String = answer.chars().take(400).collect();
                view! { <p dir="auto">{start}</p> }
            })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_marks_are_one() {
        assert_eq!(marks(3, 0.0), 3);
        assert_eq!(marks(3, 16.0), 3);
        assert_eq!(marks(3, 1.0), 2);
        assert_eq!(marks(200, 500.0), 101);
        assert_eq!(mark_of(1, 3, 3), 1);
        assert_eq!(mark_of(0, 200, 101), 0);
        assert_eq!(mark_of(199, 200, 101), 100);
        assert_eq!(mark_of(1, 3, 2), 1);
    }

    #[test]
    fn a_height_is_a_message() {
        assert_eq!(stop_at(0.5, 0), 0);
        assert_eq!(stop_at(-1.0, 5), 0);
        assert_eq!(stop_at(0.5, 5), 2);
        assert_eq!(stop_at(2.0, 5), 4);
        assert_eq!(percent(0, 1), 0.0);
        assert_eq!(percent(9, 3), 100.0);
        assert_eq!(percent(1, 3), 50.0);
    }

    #[test]
    fn a_long_answer_keeps_its_mark() {
        let ordinals = [1, 10, 20];
        assert_eq!(in_view(&ordinals, 3, 8), Some((0, 0)));
        assert_eq!(in_view(&ordinals, 3, 10), Some((0, 1)));
        assert_eq!(in_view(&ordinals, 10, 30), Some((1, 2)));
        assert_eq!(in_view(&ordinals, 0, 0), None);
        assert_eq!(in_view(&[], 0, 9), None);
        assert_eq!(current(&ordinals, 3, 8), Some(0));
        assert_eq!(current(&ordinals, 3, 10), Some(1));
        assert_eq!(current(&ordinals, 0, 0), None);
        assert_eq!(current(&ordinals, 25, 30), Some(2));
        assert_eq!(current(&[], 0, 9), None);
    }

    #[test]
    fn the_marks_stay_out_of_the_text() {
        assert_eq!(strip(0.0), (0.0, 0.0));
        assert_eq!(strip(45.9), (0.0, 8.0));
        assert_eq!(strip(46.0), (32.0, 14.0));
        assert_eq!(strip(300.0), (32.0, 40.0));
    }

    #[test]
    fn a_message_without_words_has_a_name() {
        assert_eq!(label(""), "Your message");
        assert_eq!(label("\n  é \nb"), "é");
    }
}
