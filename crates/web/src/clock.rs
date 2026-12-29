//! The current time as a signal, and the ways to write times and durations.

use crate::prefs::TimeFormat;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::Millis;
use std::cell::RefCell;
use std::time::Duration;
use wasm_bindgen::JsValue;

const SECOND: i64 = 1000;
const MINUTE: i64 = 60 * SECOND;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// `now`, `5m`, `3h`, `2d`: never weeks or months. Times ahead of this device's clock
/// read as `now`.
pub fn ago(now: Millis, at: Millis) -> String {
    let age = now.saturating_sub(at);
    if age < MINUTE {
        t!("now", "à l’instant").into()
    } else if age < HOUR {
        t!(
            format!("{}m", age / MINUTE),
            format!("{} min", age / MINUTE)
        )
    } else if age < DAY {
        t!(format!("{}h", age / HOUR), format!("{} h", age / HOUR))
    } else {
        t!(format!("{}d", age / DAY), format!("{} j", age / DAY))
    }
}

/// Whether [`ago`] said that no time has passed.
pub fn is_now(ago: &str) -> bool {
    ago == t!("now", "à l’instant")
}

/// `just now`, `42s ago`, `5m ago`, `2d ago`: [`ago`] for the middle of a sentence.
pub fn ago_long(now: Millis, at: Millis) -> String {
    let age = now.saturating_sub(at);
    if age < 5 * SECOND {
        t!("just now", "à l’instant").into()
    } else if age < MINUTE {
        t!(
            format!("{}s ago", age / SECOND),
            format!("il y a {} s", age / SECOND)
        )
    } else {
        t!(
            format!("{} ago", ago(now, at)),
            format!("il y a {}", ago(now, at))
        )
    }
}

/// `in 5m`, `in 3h`, `in 2d`, or `now` once the time has come.
pub fn until(now: Millis, at: Millis) -> String {
    match ago(at, now) {
        soon if is_now(&soon) => soon,
        rest => t!(format!("in {rest}"), format!("dans {rest}")),
    }
}

/// `42s`, `5m`, `1h 5m`: how long a thread has been at it, in the sidebar.
pub fn short_duration(millis: i64) -> String {
    let millis = millis.max(0);
    let (minutes, hours) = (millis / MINUTE, millis / HOUR);
    match (hours, minutes) {
        (0, 0) => t!(
            format!("{}s", millis / SECOND),
            format!("{} s", millis / SECOND)
        ),
        (0, _) => t!(format!("{minutes}m"), format!("{minutes} min")),
        _ => t!(
            format!("{hours}h {}m", minutes % 60),
            format!("{hours} h {} min", minutes % 60)
        ),
    }
}

/// `42s`, `3m 5s`, `1h 12m 9s`, `2h`: a duration that is still growing.
pub fn live_duration(millis: i64) -> String {
    let seconds = millis.max(0) / SECOND;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match (hours, minutes, seconds) {
        (0, 0, _) => t!(format!("{seconds}s"), format!("{seconds} s")),
        (0, _, _) => t!(
            format!("{minutes}m {seconds}s"),
            format!("{minutes} min {seconds} s")
        ),
        (_, 0, 0) => t!(format!("{hours}h"), format!("{hours} h")),
        _ => t!(
            format!("{hours}h {minutes}m {seconds}s"),
            format!("{hours} h {minutes} min {seconds} s")
        ),
    }
}

/// `350ms`, `4.2s`, `42s`, `3m 5s`: a duration that is known.
pub fn duration(millis: i64) -> String {
    let millis = millis.max(0);
    if millis < SECOND {
        t!(format!("{millis}ms"), format!("{millis} ms"))
    } else if millis < 10 * SECOND {
        let (seconds, tenths) = (millis / SECOND, millis % SECOND / 100);
        t!(
            format!("{seconds}.{tenths}s"),
            format!("{seconds},{tenths} s")
        )
    } else {
        live_duration(millis)
    }
}

pub fn now() -> Millis {
    js_sys::Date::now() as Millis
}

fn date(at: Millis) -> js_sys::Date {
    js_sys::Date::new(&(at as f64).into())
}

/// An option of `Intl.DateTimeFormat`.
#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Text(&'static str),
    Flag(bool),
}

type Options = Vec<(&'static str, Choice)>;

thread_local! {
    /// Making one takes about a tenth of a millisecond, and a conversation writes hundreds of
    /// dates. There are as many as there are ways to write a date here.
    static FORMATS: RefCell<Vec<(Options, js_sys::Function)>> = const { RefCell::new(Vec::new()) };
}

fn formatter(options: &[(&'static str, Choice)]) -> js_sys::Function {
    let all = js_sys::Object::new();
    for (name, value) in options {
        let value = match value {
            Choice::Text(text) => JsValue::from(*text),
            Choice::Flag(flag) => JsValue::from(*flag),
        };
        let _ = js_sys::Reflect::set(&all, &(*name).into(), &value);
    }
    // The browser's own, unless the interface is in a language it may not be.
    let language = js_sys::Array::of1(&t!("default", "fr").into());
    js_sys::Intl::DateTimeFormat::new(&language, &all).format()
}

/// Writes a date in the browser's language and time zone.
fn localized(at: Millis, options: &[(&'static str, Choice)]) -> String {
    let format = FORMATS.with_borrow_mut(|known| {
        if let Some((_, format)) = known.iter().find(|(known, _)| known == options) {
            return format.clone();
        }
        let format = formatter(options);
        known.push((options.to_vec(), format.clone()));
        format
    });
    let text = format.call1(&JsValue::UNDEFINED, &(at as f64).into());
    text.ok()
        .and_then(|text| text.as_string())
        .unwrap_or_default()
}

/// `14:05`, or `2:05 PM`.
pub fn time_of_day(at: Millis, format: TimeFormat) -> String {
    let (hour, hour12) = match format {
        TimeFormat::System => ("numeric", None),
        TimeFormat::Twelve => ("numeric", Some(true)),
        TimeFormat::TwentyFour => ("2-digit", Some(false)),
    };
    let mut options = vec![
        ("hour", Choice::Text(hour)),
        ("minute", Choice::Text("2-digit")),
    ];
    options.extend(hour12.map(|on| ("hour12", Choice::Flag(on))));
    localized(at, &options)
}

/// `14:05, 24 December 2026`: the whole date, for a tooltip.
pub fn full_date(at: Millis, format: TimeFormat) -> String {
    let day = localized(
        at,
        &[
            ("day", Choice::Text("numeric")),
            ("month", Choice::Text("long")),
            ("year", Choice::Text("numeric")),
        ],
    );
    format!("{}, {day}", time_of_day(at, format))
}

/// How a day is named from another one.
#[derive(Debug, PartialEq, Eq)]
enum Day {
    Today,
    Yesterday,
    Tomorrow,
    /// Whether the year is another one.
    Other {
        year: bool,
    },
}

/// Days are `(year, number of the day since a fixed date)` in local time.
fn day_from(today: (u32, i64), day: (u32, i64)) -> Day {
    match day.1 - today.1 {
        0 => Day::Today,
        -1 => Day::Yesterday,
        1 => Day::Tomorrow,
        _ => Day::Other {
            year: today.0 != day.0,
        },
    }
}

/// How far the local time is ahead of UTC.
pub fn local_offset(at: Millis) -> Millis {
    -(date(at).get_timezone_offset() as i64) * MINUTE
}

fn local_day(at: Millis) -> (u32, i64) {
    let shifted = at + local_offset(at);
    (date(at).get_full_year(), shifted.div_euclid(DAY))
}

/// `14:05`, `yesterday at 14:05`, `12/24 14:05`, with the year when it is another one.
pub fn timestamp(now: Millis, at: Millis, format: TimeFormat) -> String {
    let time = time_of_day(at, format);
    match day_from(local_day(now), local_day(at)) {
        Day::Today => time,
        Day::Yesterday => t!(format!("yesterday at {time}"), format!("hier à {time}")),
        Day::Tomorrow => t!(format!("tomorrow at {time}"), format!("demain à {time}")),
        Day::Other { year } => {
            let mut parts: Options = vec![
                ("day", Choice::Text("2-digit")),
                ("month", Choice::Text("2-digit")),
            ];
            if year {
                parts.push(("year", Choice::Text("numeric")));
            }
            format!("{} {time}", localized(at, &parts))
        }
    }
}

/// `18:00` later today, `Mon 9:00 AM` within a week, `Jan 5 9:00 AM` after: when a snooze ends.
pub fn upcoming(now: Millis, at: Millis, format: TimeFormat) -> String {
    let time = time_of_day(at, format);
    let day: &[(&'static str, Choice)] = match local_day(at).1 - local_day(now).1 {
        0 => return time,
        1..7 => &[("weekday", Choice::Text("short"))],
        _ => &[
            ("month", Choice::Text("short")),
            ("day", Choice::Text("numeric")),
        ],
    };
    format!("{} {time}", localized(at, day))
}

/// Ticks often enough for [`ago`], and at once when the page becomes visible again.
#[derive(Clone, Copy)]
pub struct Clock {
    pub now: RwSignal<Millis>,
    second: RwSignal<Millis>,
    /// How many count the seconds, and the timer they share.
    counting: StoredValue<(usize, Option<IntervalHandle>)>,
}

impl Clock {
    pub fn start() -> Self {
        let clock = RwSignal::new(now());
        set_interval(move || clock.set(now()), Duration::from_secs(20));
        document_visible(move || {
            // This device may have changed its time zone.
            FORMATS.with_borrow_mut(Vec::clear);
            clock.set(now());
        });
        Self {
            now: clock,
            second: RwSignal::new(now()),
            counting: StoredValue::default(),
        }
    }

    /// The time by the second, until the calling component is unmounted. All that count share one
    /// timer, which rests while the page is hidden.
    pub fn each_second(self) -> ReadSignal<Millis> {
        let second = self.second;
        self.counting.update_value(|(users, timer)| {
            *users += 1;
            if timer.is_none() {
                second.set(now());
                let tick = move || {
                    if !document().hidden() {
                        second.set(now());
                    }
                };
                *timer = set_interval_with_handle(tick, Duration::from_secs(1)).ok();
            }
        });
        on_cleanup(move || {
            self.counting.try_update_value(|(users, timer)| {
                *users -= 1;
                if *users == 0
                    && let Some(timer) = timer.take()
                {
                    timer.clear();
                }
            });
        });
        second.read_only()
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
    let app = crate::app::use_app();
    let text = Memo::new(move |_| ago(app.clock.now.get(), at.get()));
    view! {
        <time class="ago" data-tip=move || full_date(at.get(), app.prefs.with(|p| p.time_format))>
            {text}
        </time>
    }
}

/// [`Ago`] for the middle of a sentence: `5m ago`.
#[component]
pub fn AgoLong(#[prop(into)] at: Signal<Millis>) -> impl IntoView {
    let app = crate::app::use_app();
    let text = Memo::new(move |_| ago_long(app.clock.now.get(), at.get()));
    view! {
        <time class="ago" data-tip=move || full_date(at.get(), app.prefs.with(|p| p.time_format))>
            {text}
        </time>
    }
}

/// The time something happened, as [`timestamp`] writes it, with the full date as a tooltip.
#[component]
pub fn Timestamp(#[prop(into)] at: Signal<Millis>) -> impl IntoView {
    let app = crate::app::use_app();
    let format = app.prefs.memo(|p| p.time_format);
    let text = Memo::new(move |_| timestamp(app.clock.now.get(), at.get(), format.get()));
    view! {
        <time class="ago" data-tip=move || full_date(at.get(), format.get())>{text}</time>
    }
}

/// A duration that counts every second until `end` is known.
#[component]
pub fn Elapsed(
    #[prop(into)] start: Signal<Millis>,
    #[prop(optional, into)] end: Signal<Option<Millis>>,
    /// As [`short_duration`] writes it.
    #[prop(optional)]
    short: bool,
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
    // A memo, so that the page is only touched when the text changes.
    let text = Memo::new(move |_| {
        let ended = end.get();
        let took = ended.unwrap_or_else(|| tick.get()) - start.get();
        match (short, ended) {
            (true, _) => short_duration(took),
            (false, None) => live_duration(took),
            (false, Some(_)) => duration(took),
        }
    });
    view! { <span class="tabular">{text}</span> }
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
            (MINUTE, "1m"),
            (HOUR - 1, "59m"),
            (HOUR, "1h"),
            (DAY - 1, "23h"),
            (DAY, "1d"),
            (45 * DAY, "45d"),
            (800 * DAY, "800d"),
        ] {
            assert_eq!(ago(at + age, at), expected, "{age}");
        }
        assert_eq!(ago(i64::MAX, i64::MIN), format!("{}d", i64::MAX / DAY));
    }

    #[test]
    fn long_ages_count_seconds() {
        for (age, expected) in [
            (-1, "just now"),
            (4_999, "just now"),
            (5_000, "5s ago"),
            (59_999, "59s ago"),
            (60_000, "1m ago"),
            (3 * DAY, "3d ago"),
        ] {
            assert_eq!(ago_long(age, 0), expected);
        }
    }

    #[test]
    fn upcoming_times_read_forwards() {
        assert_eq!(until(0, 5 * MINUTE), "in 5m");
        assert_eq!(until(5 * MINUTE, 0), "now");
    }

    #[test]
    fn durations_of_each_kind() {
        for (millis, short, live, known) in [
            (-1, "0s", "0s", "0ms"),
            (999, "0s", "0s", "999ms"),
            (1_000, "1s", "1s", "1.0s"),
            (9_999, "9s", "9s", "9.9s"),
            (10_000, "10s", "10s", "10s"),
            (59_999, "59s", "59s", "59s"),
            (60_000, "1m", "1m 0s", "1m 0s"),
            (185_000, "3m", "3m 5s", "3m 5s"),
            (3_599_999, "59m", "59m 59s", "59m 59s"),
            (3_600_000, "1h 0m", "1h", "1h"),
            (3_905_000, "1h 5m", "1h 5m 5s", "1h 5m 5s"),
            (90_000_000, "25h 0m", "25h", "25h"),
        ] {
            assert_eq!(short_duration(millis), short, "{millis}");
            assert_eq!(live_duration(millis), live, "{millis}");
            assert_eq!(duration(millis), known, "{millis}");
        }
    }

    #[test]
    fn days_are_named_from_today() {
        let today = (2026, 100);
        assert_eq!(day_from(today, (2026, 100)), Day::Today);
        assert_eq!(day_from(today, (2026, 99)), Day::Yesterday);
        assert_eq!(day_from(today, (2026, 101)), Day::Tomorrow);
        assert_eq!(day_from(today, (2026, 98)), Day::Other { year: false });
        assert_eq!(day_from((2027, 1), (2026, 0)), Day::Yesterday);
        assert_eq!(day_from((2027, 1), (2026, -1)), Day::Other { year: true });
    }
}
