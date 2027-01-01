//! The choices of the snooze menu. Styles: `styles/settings.css`.

use super::controls::{Row, locked};
use super::index;
use super::save::{Saver, Status, use_saver};
use crate::app::use_app;
use crate::ui::{Button, Icon, IconButton, Select, SelectOption, Size};
use leptos::prelude::*;
use rustycrew_i18n::{plural, t, tf};
use rustycrew_proto::{MAX_SNOOZE_MINUTES, MAX_SNOOZE_PRESETS, SnoozeDay, SnoozePreset};

const HOUR: u32 = 60;
const DAY: u32 = 24 * HOUR;
/// What a row that was a duration becomes when it turns into a time, and the reverse.
const NINE: u16 = 9 * 60;
const AFTER: &str = "after"; // not translated

/// The unit a duration is shown in: the largest that divides it.
fn unit_of(minutes: u32) -> u32 {
    if minutes.is_multiple_of(DAY) {
        DAY
    } else if minutes.is_multiple_of(HOUR) {
        HOUR
    } else {
        1
    }
}

/// A typed amount of a unit, in minutes, within what the server takes.
fn minutes_of(amount: &str, unit: u32) -> Option<u32> {
    let amount: u32 = amount.trim().parse().ok()?;
    let minutes = amount.checked_mul(unit)?;
    (1..=MAX_SNOOZE_MINUTES)
        .contains(&minutes)
        .then_some(minutes)
}

/// `09:30` of a time field, in minutes from midnight.
fn minute_of(time: &str) -> Option<u16> {
    let (hour, minute) = time.split_once(':')?;
    let (hour, minute): (u16, u16) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

fn time_of(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

fn day_name(day: SnoozeDay) -> &'static str {
    match day {
        SnoozeDay::Today => t!("Today", "Aujourd’hui"),
        SnoozeDay::Tomorrow => t!("Tomorrow", "Demain"),
        SnoozeDay::Monday => t!("Monday", "Lundi"),
        SnoozeDay::Tuesday => t!("Tuesday", "Mardi"),
        SnoozeDay::Wednesday => t!("Wednesday", "Mercredi"),
        SnoozeDay::Thursday => t!("Thursday", "Jeudi"),
        SnoozeDay::Friday => t!("Friday", "Vendredi"),
        SnoozeDay::Saturday => t!("Saturday", "Samedi"),
        SnoozeDay::Sunday => t!("Sunday", "Dimanche"),
    }
}

/// The value of a day in the list of choices.
fn day_value(day: SnoozeDay) -> String {
    let at = SnoozeDay::ALL.iter().position(|known| *known == day);
    at.unwrap_or_default().to_string()
}

/// The row once another way of saying when was chosen.
fn with_when(preset: SnoozePreset, when: &str) -> SnoozePreset {
    if when == AFTER {
        return match preset {
            SnoozePreset::After { .. } => preset,
            SnoozePreset::At { .. } => SnoozePreset::After { minutes: HOUR },
        };
    }
    let Some(day) = when
        .parse()
        .ok()
        .and_then(|at: usize| SnoozeDay::ALL.get(at))
    else {
        return preset;
    };
    let minute = match preset {
        SnoozePreset::At { minute, .. } => minute,
        SnoozePreset::After { .. } => NINE,
    };
    SnoozePreset::At { day: *day, minute }
}

/// What "Add an option" adds: the first usual choice that is not there yet.
fn next_option(list: &[SnoozePreset]) -> SnoozePreset {
    let usual = SnoozePreset::defaults().into_iter().chain([
        SnoozePreset::After { minutes: 30 },
        SnoozePreset::At {
            day: SnoozeDay::Saturday,
            minute: NINE,
        },
        SnoozePreset::After { minutes: DAY },
    ]);
    let mut usual = usual.filter(|preset| !list.contains(preset));
    usual
        .next()
        .unwrap_or(SnoozePreset::After { minutes: HOUR })
}

#[derive(Clone, Copy)]
struct Options {
    list: Memo<Vec<SnoozePreset>>,
    saver: Saver,
    status: RwSignal<Status>,
}

impl Options {
    fn change(self, change: impl FnOnce(&mut Vec<SnoozePreset>) + 'static) {
        self.saver.apply(self.status, move |settings| {
            change(&mut settings.snooze_presets)
        });
    }

    fn set(self, at: usize, preset: SnoozePreset) {
        self.change(move |list| {
            if let Some(known) = list.get_mut(at) {
                *known = preset;
            }
        });
    }
}

#[component]
pub fn SnoozeOptions() -> impl IntoView {
    let app = use_app();
    let options = Options {
        list: Memo::new(move |_| app.shell.settings.with(|s| s.snooze_presets.clone())),
        saver: use_saver(),
        status: RwSignal::new(Status::Idle),
    };
    let locked = locked();
    let changed =
        Signal::derive(move || options.list.with(|list| *list != SnoozePreset::defaults()));
    let full = move || options.list.with(Vec::len) >= MAX_SNOOZE_PRESETS;
    view! {
        <Row
            words=&index::SNOOZE_OPTIONS changed status=options.status wide=true
            on_reset=move |()| options.change(|list| *list = SnoozePreset::defaults())
        >
            <div class="snooze-options">
                <For each=move || 0..options.list.with(Vec::len) key=|at| *at let:at>
                    <Line options at locked/>
                </For>
                <Show when=move || options.list.with(Vec::is_empty)>
                    <p class="note">{t!("The menu only offers a date of your own.", "Le menu ne propose plus qu’une date de votre choix.")}</p>
                </Show>
                <div>
                    <Button
                        size=Size::Sm icon=Icon::Plus
                        disabled=Signal::derive(move || locked.get() || full())
                        on:click=move |_| options.change(|list| {
                            let next = next_option(list);
                            list.push(next);
                        })
                    >
                        {t!("Add an option", "Ajouter une option")}
                    </Button>
                    <Show when=full>
                        <span class="note">{tf!("{MAX_SNOOZE_PRESETS} options at most.", "{MAX_SNOOZE_PRESETS} options au maximum.")}</span>
                    </Show>
                </div>
            </div>
        </Row>
    }
}

#[component]
fn Line(options: Options, at: usize, locked: Signal<bool>) -> impl IntoView {
    let preset = Memo::new(move |_| {
        let known = options.list.with(|list| list.get(at).copied());
        known.unwrap_or(SnoozePreset::After { minutes: HOUR })
    });
    let number = at + 1;
    let when = Signal::derive(move || match preset.get() {
        SnoozePreset::After { .. } => AFTER.to_owned(),
        SnoozePreset::At { day, .. } => day_value(day),
    });
    let mut whens = vec![SelectOption::new(AFTER, t!("In", "Dans"))];
    let days = SnoozeDay::ALL.iter();
    whens.extend(days.map(|day| SelectOption::new(day_value(*day), day_name(*day))));
    let after = Memo::new(move |_| matches!(preset.get(), SnoozePreset::After { .. }));
    view! {
        <div class="snooze-option" role="group" aria-label=tf!("Snooze option {number}", "Option de pause {number}")>
            <Select
                options=whens value=when label=t!("When", "Quand") size=Size::Sm
                disabled=locked
                on_change=move |next: String| options.set(at, with_when(preset.get_untracked(), &next))
            />
            {move || if after.get() {
                view! { <Duration options at preset locked/> }.into_any()
            } else {
                view! {
                    <input
                        type="time" class="input input-sm" disabled=locked
                        aria-label=t!("Time", "Heure")
                        prop:value=move || match preset.get() {
                            SnoozePreset::At { minute, .. } => time_of(minute),
                            SnoozePreset::After { .. } => String::new(),
                        }
                        // On leaving the field: a browser reports each part as it is typed.
                        on:blur=move |event| {
                            if let (SnoozePreset::At { day, minute: old }, Some(minute)) =
                                (preset.get_untracked(), minute_of(&event_target_value(&event)))
                                && minute != old
                            {
                                options.set(at, SnoozePreset::At { day, minute });
                            }
                        }
                    />
                }.into_any()
            }}
            <IconButton
                icon=Icon::Trash2 disabled=locked
                label=tf!("Remove snooze option {number}", "Retirer l’option de pause {number}")
                on:click=move |_| options.change(move |list| {
                    if at < list.len() {
                        list.remove(at);
                    }
                })
            />
        </div>
    }
}

#[component]
fn Duration(
    options: Options,
    at: usize,
    preset: Memo<SnoozePreset>,
    locked: Signal<bool>,
) -> impl IntoView {
    let minutes = Memo::new(move |_| match preset.get() {
        SnoozePreset::After { minutes } => minutes,
        SnoozePreset::At { .. } => HOUR,
    });
    let unit = Memo::new(move |_| unit_of(minutes.get()));
    let amount = move || (minutes.get() / unit.get()).to_string();
    let save = move |next: Option<u32>| {
        if let Some(next) = next
            && next != minutes.get_untracked()
        {
            options.set(at, SnoozePreset::After { minutes: next });
        }
    };
    let units = Signal::derive(move || {
        let amount = minutes.get() / unit.get();
        vec![
            SelectOption::new(
                "1",
                plural!(amount, ["minute", "minutes"], ["minute", "minutes"]),
            ),
            SelectOption::new(
                HOUR.to_string(),
                plural!(amount, ["hour", "hours"], ["heure", "heures"]),
            ),
            SelectOption::new(
                DAY.to_string(),
                plural!(amount, ["day", "days"], ["jour", "jours"]),
            ),
        ]
    });
    view! {
        <input
            type="text" inputmode="numeric" class="input input-sm mono snooze-amount"
            autocomplete="off" disabled=locked aria-label=t!("Amount", "Quantité")
            prop:value=amount
            on:change=move |event| {
                let typed = minutes_of(&event_target_value(&event), unit.get_untracked());
                // A wrong amount gives way to the stored one.
                if typed.is_none() {
                    let input = event_target::<web_sys::HtmlInputElement>(&event);
                    input.set_value(&(minutes.get_untracked() / unit.get_untracked()).to_string());
                }
                save(typed);
            }
        />
        <Select
            options=units value=Signal::derive(move || unit.get().to_string())
            label=t!("Unit", "Unité") size=Size::Sm disabled=locked
            on_change=move |next: String| {
                let amount = minutes.get_untracked() / unit.get_untracked();
                let next = next.parse().unwrap_or(1);
                save(Some(amount.saturating_mul(next).min(MAX_SNOOZE_MINUTES)));
            }
        />
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_is_shown_in_its_largest_unit() {
        assert_eq!(unit_of(1), 1);
        assert_eq!(unit_of(90), 1);
        assert_eq!(unit_of(120), HOUR);
        assert_eq!(unit_of(DAY), DAY);
        assert_eq!(unit_of(DAY + HOUR), HOUR);
    }

    #[test]
    fn amounts_stay_within_a_year() {
        assert_eq!(minutes_of(" 2 ", HOUR), Some(120));
        assert_eq!(minutes_of("365", DAY), Some(MAX_SNOOZE_MINUTES));
        for (amount, unit) in [
            ("366", DAY),
            ("0", 1),
            ("", 1),
            ("-1", 1),
            ("1.5", HOUR),
            ("4294967295", DAY),
        ] {
            assert_eq!(minutes_of(amount, unit), None, "{amount}");
        }
    }

    #[test]
    fn times_have_hours_and_minutes() {
        assert_eq!(minute_of("00:00"), Some(0));
        assert_eq!(minute_of("23:59"), Some(1439));
        assert_eq!(time_of(545), "09:05");
        for wrong in ["", "24:00", "12:60", "9", "ab:cd"] {
            assert_eq!(minute_of(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn changing_when_keeps_the_time() {
        let monday = with_when(
            SnoozePreset::After { minutes: 5 },
            &day_value(SnoozeDay::Monday),
        );
        assert_eq!(
            monday,
            SnoozePreset::At {
                day: SnoozeDay::Monday,
                minute: NINE
            }
        );
        assert_eq!(
            with_when(monday, AFTER),
            SnoozePreset::After { minutes: HOUR }
        );
        assert_eq!(with_when(monday, "99"), monday);
    }

    #[test]
    fn adding_proposes_what_is_missing() {
        assert_eq!(next_option(&[]), SnoozePreset::After { minutes: HOUR });
        let usual = SnoozePreset::defaults();
        assert_eq!(next_option(&usual), SnoozePreset::After { minutes: 30 });
    }
}
