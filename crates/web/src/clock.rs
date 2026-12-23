//! The current time as a signal, and short ways to write times.

use leptos::prelude::*;
use rustycrew_proto::Millis;
use std::time::Duration;

const SECOND: i64 = 1000;
const MINUTE: i64 = 60 * SECOND;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// `now`, `5 min`, `3 h`, `2 d`, `3 wk`, `4 mo`, `2 y`. Times ahead of this
/// device's clock read as `now`.
pub fn ago(now: Millis, at: Millis) -> String {
    let age = now.saturating_sub(at);
    let days = age / DAY;
    if age < MINUTE {
        "now".into()
    } else if age < HOUR {
        format!("{} min", age / MINUTE)
    } else if age < DAY {
        format!("{} h", age / HOUR)
    } else if days < 14 {
        format!("{days} d")
    } else if days < 61 {
        format!("{} wk", days / 7)
    } else if days < 730 {
        format!("{} mo", days / 30)
    } else {
        format!("{} y", days / 365)
    }
}

/// `in 5 min`, `in 3 h`, `in 2 d`, or `now` once the time has come.
pub fn until(now: Millis, at: Millis) -> String {
    match ago(at, now) {
        soon if soon == "now" => soon,
        rest => format!("in {rest}"),
    }
}

/// `0 s`, `42 s`, `3 min 05 s`, `1 h 12 min`.
pub fn duration(millis: i64) -> String {
    let seconds = millis.max(0) / SECOND;
    let (minutes, hours) = (seconds / 60, seconds / 3600);
    if hours > 0 {
        format!("{hours} h {:02} min", minutes % 60)
    } else if minutes > 0 {
        format!("{minutes} min {:02} s", seconds % 60)
    } else {
        format!("{seconds} s")
    }
}

pub fn now() -> Millis {
    js_sys::Date::now() as Millis
}

/// `23 Dec 2026, 18:48` in the browser's language and time zone.
pub fn full_date(at: Millis) -> String {
    js_sys::Date::new(&(at as f64).into())
        .to_locale_string("default", &wasm_bindgen::JsValue::UNDEFINED)
        .into()
}

/// Ticks often enough for [`ago`], and at once when the page becomes visible again.
#[derive(Clone, Copy)]
pub struct Clock {
    pub now: RwSignal<Millis>,
}

impl Clock {
    pub fn start() -> Self {
        let clock = RwSignal::new(now());
        set_interval(move || clock.set(now()), Duration::from_secs(20));
        document_visible(move || clock.set(now()));
        Self { now: clock }
    }
}

/// Runs `f` each time the page becomes visible.
pub fn document_visible(f: impl Fn() + 'static) {
    window_event_listener(leptos::ev::visibilitychange, move |_| {
        if !document().hidden() {
            f();
        }
    });
}

/// How long ago something happened, kept up to date, with the full date as a tooltip.
#[component]
pub fn Ago(#[prop(into)] at: Signal<Millis>) -> impl IntoView {
    let clock = crate::app::use_app().clock;
    view! {
        <time class="ago" data-tip=move || full_date(at.get())>
            {move || ago(clock.now.get(), at.get())}
        </time>
    }
}

/// A duration that counts every second until `end` is known.
#[component]
pub fn Elapsed(
    #[prop(into)] start: Signal<Millis>,
    #[prop(into)] end: Signal<Option<Millis>>,
) -> impl IntoView {
    let tick = RwSignal::new(now());
    Effect::new(move || {
        if end.get().is_some() {
            return;
        }
        tick.set(now());
        if let Ok(timer) = set_interval_with_handle(move || tick.set(now()), Duration::from_secs(1))
        {
            on_cleanup(move || timer.clear());
        }
    });
    move || duration(end.get().unwrap_or_else(|| tick.get()) - start.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_change_unit_exactly_at_the_boundary() {
        let at = 1_000_000_000_000;
        for (age, expected) in [
            (-5 * DAY, "now"),
            (0, "now"),
            (MINUTE - 1, "now"),
            (MINUTE, "1 min"),
            (HOUR - 1, "59 min"),
            (HOUR, "1 h"),
            (DAY - 1, "23 h"),
            (DAY, "1 d"),
            (14 * DAY - 1, "13 d"),
            (14 * DAY, "2 wk"),
            (61 * DAY, "2 mo"),
            (729 * DAY, "24 mo"),
            (730 * DAY, "2 y"),
        ] {
            assert_eq!(ago(at + age, at), expected, "{age}");
        }
        assert_eq!(
            ago(i64::MAX, i64::MIN),
            format!("{} y", i64::MAX / DAY / 365)
        );
    }

    #[test]
    fn upcoming_times_read_forwards() {
        assert_eq!(until(0, 5 * MINUTE), "in 5 min");
        assert_eq!(until(5 * MINUTE, 0), "now");
    }

    #[test]
    fn durations_keep_two_units() {
        for (millis, expected) in [
            (-1, "0 s"),
            (999, "0 s"),
            (59_999, "59 s"),
            (60_000, "1 min 00 s"),
            (185_000, "3 min 05 s"),
            (3_599_999, "59 min 59 s"),
            (3_600_000, "1 h 00 min"),
            (90_000_000, "25 h 00 min"),
        ] {
            assert_eq!(duration(millis), expected);
        }
    }
}
