//! Two short sounds: a thread is done, or a thread needs the user. Both are made here with
//! the Web Audio API, so there is no file to ship.

use leptos::prelude::{set_timeout, window_event_listener};
use rustycrew_proto::News;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{AudioContext, OscillatorType};

/// In the order of their urgency.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cue {
    Done,
    NeedsYou,
}

impl Cue {
    /// A turn that was stopped, by the user or by a restart, is quiet.
    pub fn of(news: News, only_waiting: bool) -> Option<Self> {
        match news {
            News::Approval | News::Question | News::Failed => Some(Self::NeedsYou),
            News::Finished => (!only_waiting).then_some(Self::Done),
            News::Stopped | News::Unknown => None,
        }
    }

    fn wave(self) -> OscillatorType {
        match self {
            Self::Done => OscillatorType::Sine,
            Self::NeedsYou => OscillatorType::Triangle,
        }
    }

    /// Frequency, start and length of each note. Done rises; needs you knocks twice.
    fn notes(self) -> [(f32, f64, f64); 2] {
        match self {
            Self::Done => [(523.25, 0.0, 0.18), (783.99, 0.11, 0.32)],
            Self::NeedsYou => [(880.0, 0.0, 0.13), (880.0, 0.2, 0.22)],
        }
    }
}

/// How long one sound keeps others quiet, so that many threads do not ring in a row.
const GAP_MS: f64 = 3000.0;
/// A sound that the browser lets out later than this is no news any more.
const LATE_MS: f64 = 1500.0;
/// The sound card rests after a sound.
const REST: Duration = Duration::from_millis(1500);

/// Whether `cue` may ring at `now`, after `last`. A thread that needs the user is not
/// silenced by another one that was done.
fn may_ring(last: Option<(Cue, f64)>, cue: Cue, now: f64) -> bool {
    last.is_none_or(|(before, at)| cue > before || now - at >= GAP_MS || now < at)
}

thread_local! {
    static CONTEXT: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
    static LAST: Cell<Option<(Cue, f64)>> = const { Cell::new(None) };
    /// Counts the sounds, so that only the latest one puts the context to rest.
    static PLAYED: Cell<u32> = const { Cell::new(0) };
}

fn context() -> Option<AudioContext> {
    CONTEXT.with_borrow_mut(|context| {
        if context.is_none() {
            *context = AudioContext::new().ok();
        }
        context.clone()
    })
}

/// Browsers let a page make sounds only once the user has clicked or typed in it, so the
/// first click or key wakes the audio. The desktop window needs neither.
pub fn unlock() {
    // A key such as Ctrl is not enough for a browser: go on until the audio did wake.
    let awake = Rc::new(Cell::new(false));
    let wake = move || {
        if awake.get() {
            return;
        }
        let Some(context) = context() else { return };
        let Ok(resumed) = context.resume() else {
            return;
        };
        let (awake, played) = (awake.clone(), PLAYED.get());
        spawn_local(async move {
            if JsFuture::from(resumed).await.is_ok() && !awake.replace(true) {
                rest(context, played);
            }
        });
    };
    let typed = wake.clone();
    window_event_listener(leptos::ev::click, move |_| wake());
    window_event_listener(leptos::ev::keydown, move |_| typed());
}

fn rest(context: AudioContext, played: u32) {
    set_timeout(
        move || {
            if PLAYED.get() == played {
                let _ = context.suspend();
            }
        },
        REST,
    );
}

/// Rings for what just happened, unless another sound did a moment ago.
pub fn ring(cue: Cue) {
    let now = js_sys::Date::now();
    if may_ring(LAST.get(), cue, now) {
        LAST.set(Some((cue, now)));
        play(cue);
    }
}

/// Plays `cue` now.
pub fn play(cue: Cue) {
    let Some(context) = context() else { return };
    // Asked before anything is awaited: from a button, this is still the click.
    let Ok(resumed) = context.resume() else {
        return;
    };
    let asked = js_sys::Date::now();
    let played = PLAYED.get().wrapping_add(1);
    PLAYED.set(played);
    spawn_local(async move {
        if JsFuture::from(resumed).await.is_err() || js_sys::Date::now() - asked > LATE_MS {
            return;
        }
        if let Err(error) = schedule(&context, cue) {
            // not translated: for developers
            web_sys::console::warn_2(&"could not play a sound".into(), &error);
        }
        rest(context, played);
    });
}

/// Puts the notes on the clock of the audio, which goes on while the page is hidden.
fn schedule(context: &AudioContext, cue: Cue) -> Result<(), JsValue> {
    let start = context.current_time() + 0.05;
    for (frequency, after, length) in cue.notes() {
        let (from, to) = (start + after, start + after + length);
        let tone = context.create_oscillator()?;
        tone.set_type(cue.wave());
        tone.frequency().set_value(frequency);
        let volume = context.create_gain()?;
        let level = volume.gain();
        // A soft start and a fading end, without clicks.
        level.set_value_at_time(0.0, from)?;
        level.linear_ramp_to_value_at_time(0.14, from + 0.015)?;
        level.exponential_ramp_to_value_at_time(0.001, to)?;
        tone.connect_with_audio_node(&volume)?;
        volume.connect_with_audio_node(&context.destination())?;
        tone.start_with_when(from)?;
        tone.stop_with_when(to)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_news_has_its_sound() {
        for only_waiting in [false, true] {
            for news in [News::Approval, News::Question, News::Failed] {
                assert_eq!(Cue::of(news, only_waiting), Some(Cue::NeedsYou));
            }
            for news in [News::Stopped, News::Unknown] {
                assert_eq!(Cue::of(news, only_waiting), None);
            }
        }
        assert_eq!(Cue::of(News::Finished, false), Some(Cue::Done));
        assert_eq!(Cue::of(News::Finished, true), None);
        assert_ne!(Cue::Done.notes(), Cue::NeedsYou.notes());
    }

    #[test]
    fn many_threads_at_once_ring_once() {
        use Cue::*;
        assert!(may_ring(None, Done, 0.0));
        for (before, cue, later, rings) in [
            (Done, Done, 0.0, false),
            (Done, Done, GAP_MS - 1.0, false),
            (Done, Done, GAP_MS, true),
            (NeedsYou, NeedsYou, GAP_MS - 1.0, false),
            (NeedsYou, Done, GAP_MS - 1.0, false),
            (NeedsYou, Done, GAP_MS, true),
            (Done, NeedsYou, 0.0, true),
            // The clock of the computer was set back.
            (Done, Done, -1.0, true),
        ] {
            let last = Some((before, 10_000.0));
            assert_eq!(
                may_ring(last, cue, 10_000.0 + later),
                rings,
                "{before:?} then {cue:?} after {later}"
            );
        }
    }

    #[test]
    fn the_most_urgent_of_a_batch_wins() {
        let batch = [News::Finished, News::Question, News::Finished];
        let cue = batch.into_iter().filter_map(|news| Cue::of(news, false));
        assert_eq!(cue.max(), Some(Cue::NeedsYou));
    }
}
