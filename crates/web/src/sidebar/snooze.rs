//! Putting threads aside until a time: the choices of the menu, and the dialog for another one.

use crate::app::{App, use_app};
use crate::clock;
use crate::prefs::TimeFormat;
use crate::router::{Route, Section};
use crate::thread_actions;
use crate::ui::menu::MenuItem;
use crate::ui::{
    Button, Dialog, Icon, IconButton, Kind, MenuEntry, Segmented, Select, SelectOption, Size,
};
use leptos::prelude::*;
use rustycrew_i18n::{Text, t, text};
use rustycrew_proto::{Millis, SNOOZE_FOREVER, ThreadId};

const MINUTE: Millis = 60_000;
const HOUR: Millis = 60 * MINUTE;
const DAY: Millis = 24 * HOUR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Preset {
    label: &'static str,
    until: Millis,
}

/// The day and hour of this device's clock.
#[derive(Clone, Copy, Debug)]
struct Local {
    hour: u32,
    /// 0 is Sunday.
    weekday: u32,
}

/// The choices, soonest first. `at` gives the time of an hour, some days from today.
fn presets(now: Millis, local: Local, at: impl Fn(u32, u32) -> Millis) -> Vec<Preset> {
    let to_monday = match (8 - local.weekday) % 7 {
        0 => 7,
        days => days,
    };
    let mut found = vec![
        Preset {
            label: t!("In 1 hour", "Dans 1 heure"),
            until: now + HOUR,
        },
        Preset {
            label: t!("In 3 hours", "Dans 3 heures"),
            until: now + 3 * HOUR,
        },
        Preset {
            label: t!("Tomorrow", "Demain"),
            until: at(1, 9),
        },
        Preset {
            label: t!("Next week", "La semaine prochaine"),
            until: at(to_monday, 9),
        },
    ];
    if local.hour < 18 {
        found.push(Preset {
            label: t!("This evening", "Ce soir"),
            until: at(0, 18),
        });
    }
    found.retain(|preset| preset.until > now);
    // The sort is stable: of two at the same minute, the first one written stays.
    found.sort_by_key(|preset| preset.until / MINUTE);
    found.dedup_by_key(|preset| preset.until / MINUTE);
    found.push(Preset {
        label: t!("Indefinitely", "Sans limite"),
        until: SNOOZE_FOREVER,
    });
    found
}

/// `5m`, `3h`, `2d`, rounded up, until a snooze is over.
pub fn wake_label(now: Millis, until: Millis) -> String {
    if until >= SNOOZE_FOREVER {
        return "∞".into();
    }
    let left = until - now;
    if left <= 0 {
        return t!("now", "à l’instant").into();
    }
    let minutes = (until.div_euclid(MINUTE) - now.div_euclid(MINUTE)).max(1);
    let up = |unit: Millis| (left + unit - 1) / unit;
    if minutes < 60 {
        t!(format!("{minutes}m"), format!("{minutes} min"))
    } else if up(HOUR) < 24 {
        t!(format!("{}h", up(HOUR)), format!("{} h", up(HOUR)))
    } else {
        t!(format!("{}d", up(DAY)), format!("{} j", up(DAY)))
    }
}

fn js_date(at: Millis) -> js_sys::Date {
    js_sys::Date::new(&(at as f64).into())
}

/// An hour of this device's clock, some days from today.
fn local_hour(now: Millis, days: u32, hour: u32) -> Millis {
    let date = js_date(now);
    date.set_date(date.get_date() + days);
    date.set_hours(hour);
    date.set_minutes(0);
    date.set_seconds(0);
    date.set_milliseconds(0);
    date.get_time() as Millis
}

fn menu_item(preset: Preset, now: Millis, format: TimeFormat, run: Callback<Millis>) -> MenuItem {
    let item = MenuEntry::item(preset.label, move || run.run(preset.until));
    if preset.until >= SNOOZE_FOREVER {
        return item;
    }
    item.detail(clock::upcoming(now, preset.until, format))
}

/// The entries of the snooze menu, for one thread or several.
pub fn entries(app: App, ids: Vec<ThreadId>) -> Vec<MenuEntry> {
    let now = clock::now();
    let date = js_date(now);
    let local = Local {
        hour: date.get_hours(),
        weekday: date.get_day(),
    };
    let format = app.prefs.with_untracked(|prefs| prefs.time_format);
    let targets = ids.clone();
    let run = Callback::new(move |until| thread_actions::snooze(app, &targets, until));
    let mut entries: Vec<MenuEntry> = presets(now, local, |days, hour| local_hour(now, days, hour))
        .into_iter()
        .map(|preset| menu_item(preset, now, format, run).into())
        .collect();
    entries.push(MenuEntry::Separator);
    let custom = move || app.sidebar.snoozing.set(Some(ids.clone()));
    entries.push(MenuEntry::item(t!("Custom…", "Personnalisé…"), custom).into());
    entries
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Schedule {
    Date,
    Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Minutes,
    Hours,
    Days,
}

impl Unit {
    const ALL: [Self; 3] = [Self::Minutes, Self::Hours, Self::Days];

    /// The value of the option, not translated.
    fn name(self) -> &'static str {
        match self {
            Self::Minutes => "Minutes", // not translated
            Self::Hours => "Hours",     // not translated
            Self::Days => "Days",       // not translated
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Minutes => t!("Minutes", "Minutes"),
            Self::Hours => t!("Hours", "Heures"),
            Self::Days => t!("Days", "Jours"),
        }
    }

    fn millis(self) -> Millis {
        match self {
            Self::Minutes => MINUTE,
            Self::Hours => HOUR,
            Self::Days => DAY,
        }
    }
}

const BAD_DATE: Text = text!(
    "Choose a valid date and time in the future.",
    "Choisissez une date et une heure à venir."
);
const BAD_DURATION: Text = text!(
    "Enter a positive duration.",
    "Saisissez une durée positive."
);

/// `2`, `1.5` and `1,5` of a unit. The longest is a century, far from any overflow.
fn parse_duration(amount: &str, unit: Unit) -> Option<Millis> {
    let amount: f64 = amount.trim().replace(',', ".").parse().ok()?;
    let millis = amount * unit.millis() as f64;
    let allowed = 1.0..=(36_525 * DAY) as f64;
    allowed.contains(&millis).then_some(millis as Millis)
}

/// The numbers of `2026-12-24` and `09:30`, checked one by one but not against the calendar.
fn parse_moment(date: &str, time: &str) -> Option<[u32; 5]> {
    let numbers = |text: &str, sizes: &[usize], separator: char| {
        let parts: Vec<&str> = text.split(separator).collect();
        let right = parts.len() == sizes.len()
            && parts.iter().zip(sizes).all(|(part, size)| {
                part.len() == *size && part.bytes().all(|byte| byte.is_ascii_digit())
            });
        right.then(|| {
            parts
                .iter()
                .filter_map(|part| part.parse().ok())
                .collect::<Vec<u32>>()
        })
    };
    let date = numbers(date.trim(), &[4, 2, 2], '-')?;
    let time = numbers(time.trim(), &[2, 2], ':')?;
    Some([date[0], date[1], date[2], time[0], time[1]])
}

/// The time of a date field and a time field. `None` for a day or an hour that does not
/// exist, which the calendar would silently move.
fn moment(date: &str, time: &str) -> Option<Millis> {
    let [year, month, day, hour, minute] = parse_moment(date, time)?;
    let at = js_sys::Date::new_with_year_month_day_hr_min(
        year,
        month.checked_sub(1)? as i32,
        day as i32,
        hour as i32,
        minute as i32,
    );
    let read = [
        at.get_full_year(),
        at.get_month() + 1,
        at.get_date(),
        at.get_hours(),
        at.get_minutes(),
    ];
    (read == [year, month, day, hour, minute]).then(|| at.get_time() as Millis)
}

/// What the date and time fields hold for a time.
fn fields_of(at: Millis) -> (String, String) {
    let date = js_date(at);
    (
        format!(
            "{:04}-{:02}-{:02}",
            date.get_full_year(),
            date.get_month() + 1,
            date.get_date()
        ),
        format!("{:02}:{:02}", date.get_hours(), date.get_minutes()),
    )
}

/// The next whole number up or down, never under 1.
fn stepped(amount: &str, by: f64) -> String {
    let amount: f64 = amount.trim().replace(',', ".").parse().unwrap_or(0.0);
    let next = if by > 0.0 {
        amount.floor() + by
    } else {
        amount.ceil() + by
    };
    format!("{}", next.clamp(1.0, 9_999.0))
}

/// Asks for another time. Shown while `SidebarState::snoozing` holds threads.
/// Shows the dialog while threads wait for it. Mounted once, with the other dialogs.
#[component]
pub fn SnoozeHost() -> impl IntoView {
    let app = use_app();
    move || {
        app.sidebar
            .snoozing
            .get()
            .map(|ids| view! { <SnoozeDialog ids/> })
    }
}

#[component]
fn SnoozeDialog(ids: Vec<ThreadId>) -> impl IntoView {
    let app = use_app();
    let ids = StoredValue::new(ids);
    let schedule = RwSignal::new(Schedule::Date);
    let (today, _) = fields_of(clock::now());
    let (day, hour) = fields_of(clock::now() + HOUR);
    let (date, time) = (RwSignal::new(day), RwSignal::new(hour));
    let (amount, unit) = (RwSignal::new("2".to_owned()), RwSignal::new(Unit::Hours));
    let error = RwSignal::new(None::<String>);
    let close = move || app.sidebar.snoozing.set(None);
    let submit = move || {
        let now = clock::now();
        let until = match schedule.get_untracked() {
            Schedule::Date => moment(&date.get_untracked(), &time.get_untracked())
                .filter(|until| *until > now)
                .ok_or(BAD_DATE),
            Schedule::Duration => parse_duration(&amount.get_untracked(), unit.get_untracked())
                .map(|length| now + length)
                .ok_or(BAD_DURATION),
        };
        match until {
            Ok(until) => {
                close();
                thread_actions::snooze(app, &ids.get_value(), until);
            }
            Err(message) => error.set(Some(message.get().into())),
        }
    };
    Effect::new(move || {
        schedule.track();
        date.track();
        time.track();
        amount.track();
        unit.track();
        error.set(None);
    });
    let settings = move |_| {
        close();
        app.router.go(Route::Settings(Section::Threads));
    };
    let on_enter = move |event: web_sys::KeyboardEvent| {
        if event.key() == "Enter" && !event.is_composing() {
            let on_button = crate::ui::focused().is_some_and(|e| e.tag_name() == "BUTTON");
            if !on_button {
                event.prevent_default();
                submit();
            }
        }
    };
    view! {
        <Dialog
            title=t!("Custom snooze", "Pause personnalisée") size="small"
            description=t!("Choose when snoozed threads return to your inbox.", "Choisissez quand les fils en pause reviennent dans la liste.")
            on_close=move |()| close()
            footer=Box::new(move || view! {
                <span class="dialog-foot-start">
                    <Button kind=Kind::GhostMuted icon=Icon::Settings2 on:click=settings>{t!("Edit snooze options", "Options de pause")}</Button>
                </span>
                <Button on:click=move |_| close()>{t!("Cancel", "Annuler")}</Button>
                <Button kind=Kind::Primary on:click=move |_| submit()>{t!("Snooze", "Mettre en pause")}</Button>
            }.into_any())
        >
            <div class="snooze-form" on:keydown=on_enter>
                <Segmented
                    label=t!("Schedule type", "Type d’échéance")
                    options=vec![
                        (Schedule::Date, t!("Date and time", "Date et heure")),
                        (Schedule::Duration, t!("Duration", "Durée")),
                    ]
                    value=schedule on_change=move |chosen| schedule.set(chosen)
                />
                {move || match schedule.get() {
                    Schedule::Date => view! {
                        <div class="snooze-fields">
                            <div class="field">
                                <label for="snooze-date">{t!("Date", "Date")}</label>
                                <input
                                    type="date" class="input" id="snooze-date" required=true min=today.clone()
                                    aria-invalid=move || error.with(Option::is_some).then_some("true")
                                    aria-describedby="snooze-error" bind:value=date
                                />
                            </div>
                            <div class="field">
                                <label for="snooze-time">{t!("Time", "Heure")}</label>
                                <input
                                    type="time" class="input" id="snooze-time" required=true
                                    aria-invalid=move || error.with(Option::is_some).then_some("true")
                                    aria-describedby="snooze-error" bind:value=time
                                />
                            </div>
                        </div>
                    }.into_any(),
                    Schedule::Duration => view! {
                        <div class="snooze-fields">
                            <div class="snooze-amount">
                                <IconButton
                                    icon=Icon::Minus label=t!("Decrease duration", "Réduire la durée") kind=Kind::Outline size=Size::Normal
                                    on:click=move |_| amount.update(|amount| *amount = stepped(amount, -1.0))
                                />
                                <div class="field">
                                    <label for="snooze-amount">{t!("Snooze for", "Durée de la pause")}</label>
                                    <input
                                        type="text" inputmode="decimal" class="input" id="snooze-amount"
                                        autocomplete="off"
                                        aria-invalid=move || error.with(Option::is_some).then_some("true")
                                        aria-describedby="snooze-error" bind:value=amount
                                    />
                                </div>
                                <IconButton
                                    icon=Icon::Plus label=t!("Increase duration", "Augmenter la durée") kind=Kind::Outline size=Size::Normal
                                    on:click=move |_| amount.update(|amount| *amount = stepped(amount, 1.0))
                                />
                            </div>
                            <div class="field">
                            <span class="field-label">{t!("Unit", "Unité")}</span>
                            <Select
                                label=t!("Unit", "Unité")
                                options=Unit::ALL.map(|unit| SelectOption::new(unit.name(), unit.label())).to_vec()
                                value=Signal::derive(move || unit.get().name().to_owned())
                                on_change=move |chosen: String| {
                                    let chosen = Unit::ALL.into_iter().find(|unit| unit.name() == chosen);
                                    unit.set(chosen.unwrap_or(Unit::Hours));
                                }
                            />
                            </div>
                        </div>
                    }.into_any(),
                }}
                <p class="field-error" id="snooze-error" role="alert">{move || error.get()}</p>
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clock whose day 0 starts at 0, in UTC.
    fn labels(hour: u32, weekday: u32) -> Vec<&'static str> {
        let now = Millis::from(hour) * HOUR + 1;
        let at = |days: u32, hour: u32| Millis::from(days) * DAY + Millis::from(hour) * HOUR;
        presets(now, Local { hour, weekday }, at)
            .into_iter()
            .map(|preset| preset.label)
            .collect()
    }

    #[test]
    fn the_choices_come_soonest_first() {
        assert_eq!(
            labels(10, 3),
            [
                "In 1 hour",
                "In 3 hours",
                "This evening",
                "Tomorrow",
                "Next week",
                "Indefinitely"
            ]
        );
        assert!(
            !labels(17, 3).contains(&"This evening"),
            "same as in 1 hour"
        );
        assert!(!labels(18, 3).contains(&"This evening"));
    }

    #[test]
    fn two_choices_at_the_same_minute_make_one() {
        // On a Sunday, tomorrow is next week.
        assert!(!labels(10, 0).contains(&"Next week"));
        // On a Monday, next week is in seven days.
        assert!(labels(10, 1).contains(&"Next week"));
        let now = 15 * HOUR;
        let local = Local {
            hour: 15,
            weekday: 3,
        };
        let at = |days: u32, hour: u32| Millis::from(days) * DAY + Millis::from(hour) * HOUR;
        let found = presets(now, local, at);
        assert_eq!(found.iter().filter(|p| p.until == 18 * HOUR).count(), 1);
    }

    #[test]
    fn waking_is_rounded_up() {
        for (now, until, expected) in [
            (0, SNOOZE_FOREVER, "∞"),
            (5, 5, "now"),
            (5, 4, "now"),
            (0, 1, "1m"),
            (0, 5 * MINUTE, "5m"),
            (0, HOUR - 1, "59m"),
            (0, HOUR, "1h"),
            (0, HOUR + 1, "2h"),
            (0, 23 * HOUR, "23h"),
            (0, 23 * HOUR + 1, "1d"),
            (0, DAY, "1d"),
            (0, DAY + 1, "2d"),
        ] {
            assert_eq!(wake_label(now, until), expected, "{now} {until}");
        }
    }

    #[test]
    fn durations_are_positive_and_finite() {
        assert_eq!(parse_duration("2", Unit::Hours), Some(2 * HOUR));
        assert_eq!(parse_duration(" 1,5 ", Unit::Minutes), Some(90_000));
        assert_eq!(parse_duration("0.5", Unit::Days), Some(12 * HOUR));
        for wrong in ["", "0", "-1", "NaN", "inf", "1e300", "two", "0.0000001"] {
            assert_eq!(parse_duration(wrong, Unit::Minutes), None, "{wrong}");
        }
    }

    #[test]
    fn dates_and_times_have_one_form() {
        assert_eq!(
            parse_moment("2026-12-24", "09:05"),
            Some([2026, 12, 24, 9, 5])
        );
        for (date, time) in [
            ("", "09:05"),
            ("2026-12-24", ""),
            ("2026-12-2", "09:05"),
            ("26-12-24", "09:05"),
            ("2026-12-24", "9:05"),
            ("2026-12-24", "09:05:01"),
            ("2026/12/24", "09:05"),
            ("+026-12-24", "09:05"),
        ] {
            assert_eq!(parse_moment(date, time), None, "{date} {time}");
        }
    }

    #[test]
    fn steps_stay_above_zero() {
        assert_eq!(stepped("2", 1.0), "3");
        assert_eq!(stepped("1.5", 1.0), "2");
        assert_eq!(stepped("1,5", -1.0), "1");
        assert_eq!(stepped("1", -1.0), "1");
        assert_eq!(stepped("", 1.0), "1");
    }
}
