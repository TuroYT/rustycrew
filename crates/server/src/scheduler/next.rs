//! When a schedule runs next. Pure functions, so every edge can be tested with named zones.

use jiff::{Timestamp, tz::TimeZone};
use rustycrew_proto::{Millis, Recurrence};

/// A year: nobody schedules a prompt less often than that with "every N minutes".
pub const MAX_EVERY_MINUTES: u32 = 366 * 24 * 60;
const MINUTE: Millis = 60_000;
/// A week with a spare day. A day may be skipped by a time zone change, never six in a row.
const DAYS_TO_TRY: u32 = 8;

/// What is wrong with a recurrence, in words for the person who typed it.
pub fn check(recurrence: &Recurrence) -> Result<(), String> {
    match recurrence {
        Recurrence::Once { .. } => Ok(()),
        Recurrence::Every { minutes } if (1..=MAX_EVERY_MINUTES).contains(minutes) => Ok(()),
        Recurrence::Every { .. } => Err(format!(
            "Repeat every 1 to {MAX_EVERY_MINUTES} minutes (a year)."
        )),
        Recurrence::Daily {
            hour,
            minute,
            weekdays,
        } => {
            if *hour > 23 || *minute > 59 {
                return Err("The time of day must be between 00:00 and 23:59.".into());
            }
            if weekdays.iter().any(|day| *day > 6) {
                return Err("Weekdays go from 0 (Monday) to 6 (Sunday).".into());
            }
            Ok(())
        }
        Recurrence::Unknown => {
            Err("This version of RustyCrew cannot repeat a task this way.".into())
        }
    }
}

/// The first run strictly after `after`, `None` when there is none.
///
/// A time of day that does not exist (the clocks jump over it) runs once, at the same
/// distance after the jump. One that happens twice runs at its first occurrence only, so
/// asking again from a run's own start never gives the same day twice.
pub fn next_run(recurrence: &Recurrence, after: Millis, zone: &TimeZone) -> Option<Millis> {
    match recurrence {
        Recurrence::Once { at } => (*at > after).then_some(*at),
        Recurrence::Every { minutes } => {
            let step = Millis::from(*minutes).checked_mul(MINUTE)?;
            after.checked_add(step).filter(|_| *minutes > 0)
        }
        Recurrence::Daily {
            hour,
            minute,
            weekdays,
        } => next_daily(*hour, *minute, weekdays, after, zone),
        Recurrence::Unknown => None,
    }
}

fn next_daily(
    hour: u8,
    minute: u8,
    weekdays: &[u8],
    after: Millis,
    zone: &TimeZone,
) -> Option<Millis> {
    let start = Timestamp::from_millisecond(after).ok()?;
    let mut day = zone.to_datetime(start).date();
    for _ in 0..DAYS_TO_TRY {
        let monday_first = day.weekday().to_monday_zero_offset();
        let allowed = weekdays.is_empty()
            || weekdays
                .iter()
                .any(|d| i8::try_from(*d) == Ok(monday_first));
        if allowed {
            let local = day.at(hour.try_into().ok()?, minute.try_into().ok()?, 0, 0);
            let at = zone.to_ambiguous_timestamp(local).compatible().ok()?;
            if at > start {
                return Some(at.as_millisecond());
            }
        }
        day = day.tomorrow().ok()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(name: &str) -> TimeZone {
        TimeZone::get(name).unwrap()
    }

    /// `2026-03-29T01:30` in `zone`, as milliseconds.
    fn at(zone: &TimeZone, text: &str) -> Millis {
        let local: jiff::civil::DateTime = text.parse().unwrap();
        zone.to_ambiguous_timestamp(local)
            .earlier()
            .unwrap()
            .as_millisecond()
    }

    fn local(zone: &TimeZone, millis: Millis) -> String {
        let ts = Timestamp::from_millisecond(millis).unwrap();
        zone.to_datetime(ts).to_string()
    }

    fn daily(hour: u8, minute: u8, weekdays: &[u8]) -> Recurrence {
        Recurrence::Daily {
            hour,
            minute,
            weekdays: weekdays.to_vec(),
        }
    }

    fn next_local(zone: &TimeZone, rule: &Recurrence, after: &str) -> Option<String> {
        let found = next_run(rule, at(zone, after), zone)?;
        Some(local(zone, found))
    }

    #[test]
    fn a_day_later_when_todays_time_has_passed() {
        let paris = zone("Europe/Paris");
        let rule = daily(9, 30, &[]);
        assert_eq!(
            next_local(&paris, &rule, "2026-06-10T08:00").as_deref(),
            Some("2026-06-10T09:30:00")
        );
        assert_eq!(
            next_local(&paris, &rule, "2026-06-10T09:30").as_deref(),
            Some("2026-06-11T09:30:00"),
            "the instant itself is not 'after'"
        );
        assert_eq!(
            next_local(&paris, &rule, "2026-06-10T23:59").as_deref(),
            Some("2026-06-11T09:30:00")
        );
    }

    #[test]
    fn month_year_and_leap_day_ends() {
        let paris = zone("Europe/Paris");
        let rule = daily(0, 0, &[]);
        for (after, expected) in [
            ("2026-01-31T12:00", "2026-02-01T00:00:00"),
            ("2026-02-28T12:00", "2026-03-01T00:00:00"),
            ("2028-02-28T12:00", "2028-02-29T00:00:00"),
            ("2028-02-29T12:00", "2028-03-01T00:00:00"),
            ("2026-04-30T00:00", "2026-05-01T00:00:00"),
            ("2026-12-31T23:59", "2027-01-01T00:00:00"),
        ] {
            assert_eq!(next_local(&paris, &rule, after).as_deref(), Some(expected));
        }
    }

    #[test]
    fn weekdays_are_counted_from_monday() {
        let paris = zone("Europe/Paris");
        // 2026-06-10 is a Wednesday.
        let weekend = daily(8, 0, &[5, 6]);
        assert_eq!(
            next_local(&paris, &weekend, "2026-06-10T12:00").as_deref(),
            Some("2026-06-13T08:00:00")
        );
        let monday = daily(8, 0, &[0]);
        assert_eq!(
            next_local(&paris, &monday, "2026-06-10T12:00").as_deref(),
            Some("2026-06-15T08:00:00")
        );
        // The same weekday, later today.
        let wednesday = daily(18, 0, &[2]);
        assert_eq!(
            next_local(&paris, &wednesday, "2026-06-10T12:00").as_deref(),
            Some("2026-06-10T18:00:00")
        );
        // Already past today: the same weekday next week.
        assert_eq!(
            next_local(&paris, &wednesday, "2026-06-10T18:00").as_deref(),
            Some("2026-06-17T18:00:00")
        );
    }

    #[test]
    fn a_weekday_that_does_not_exist_never_runs() {
        let paris = zone("Europe/Paris");
        assert_eq!(next_run(&daily(8, 0, &[9]), 0, &paris), None);
    }

    #[test]
    fn a_time_inside_the_spring_gap_runs_after_it_once() {
        let paris = zone("Europe/Paris");
        // 2026-03-29: 02:00 became 03:00.
        let rule = daily(2, 30, &[]);
        let first = next_run(&rule, at(&paris, "2026-03-28T12:00"), &paris).unwrap();
        assert_eq!(local(&paris, first), "2026-03-29T03:30:00");
        // From that very run, the next one is the next day: never twice on the gap day.
        let second = next_run(&rule, first, &paris).unwrap();
        assert_eq!(local(&paris, second), "2026-03-30T02:30:00");
        // Asking from inside the gap's neighbourhood still finds the same run.
        let from_before_gap = at(&paris, "2026-03-29T01:59");
        assert_eq!(next_run(&rule, from_before_gap, &paris), Some(first));
    }

    #[test]
    fn a_time_inside_the_autumn_overlap_runs_at_its_first_occurrence_only() {
        let paris = zone("Europe/Paris");
        // 2026-10-25: 03:00 went back to 02:00, so 02:30 happens twice.
        let rule = daily(2, 30, &[]);
        let first = next_run(&rule, at(&paris, "2026-10-24T12:00"), &paris).unwrap();
        let later = Timestamp::from_millisecond(first).unwrap();
        assert_eq!(
            paris.to_offset(later).seconds(),
            2 * 3600,
            "the first 02:30 is still on summer time"
        );
        let second = next_run(&rule, first, &paris).unwrap();
        assert_eq!(local(&paris, second), "2026-10-26T02:30:00");
        // The repeated 02:30 (one hour after the first) must not fire again.
        assert!(second - first > 24 * 3_600_000);
    }

    #[test]
    fn days_are_local_days_not_24_hours() {
        let paris = zone("Europe/Paris");
        let rule = daily(12, 0, &[]);
        // Over the spring change the day is 23 hours long, and the run stays at noon.
        let before = next_run(&rule, at(&paris, "2026-03-28T13:00"), &paris).unwrap();
        assert_eq!(local(&paris, before), "2026-03-29T12:00:00");
        let after = next_run(&rule, before, &paris).unwrap();
        assert_eq!(local(&paris, after), "2026-03-30T12:00:00");
        assert_eq!(after - before, 24 * 3_600_000);
    }

    #[test]
    fn a_zone_that_skips_a_whole_day_does_not_fire_twice() {
        // Samoa jumped from 29 to 31 December 2011.
        let apia = zone("Pacific/Apia");
        let rule = daily(10, 0, &[]);
        let mut at_ms = at(&apia, "2011-12-28T12:00");
        let mut seen = Vec::new();
        for _ in 0..4 {
            at_ms = next_run(&rule, at_ms, &apia).unwrap();
            seen.push(at_ms);
        }
        assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
    }

    #[test]
    fn a_half_hour_zone_and_a_negative_zone() {
        for (name, after, expected) in [
            ("Asia/Kolkata", "2026-06-10T09:00", "2026-06-10T09:30:00"),
            (
                "America/St_Johns",
                "2026-06-10T09:31",
                "2026-06-11T09:30:00",
            ),
        ] {
            let zone = zone(name);
            assert_eq!(
                next_local(&zone, &daily(9, 30, &[]), after).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn a_fixed_interval_counts_from_the_given_instant() {
        let utc = TimeZone::UTC;
        assert_eq!(
            next_run(&Recurrence::Every { minutes: 1 }, 1_000, &utc),
            Some(61_000)
        );
        assert_eq!(
            next_run(&Recurrence::Every { minutes: 90 }, 0, &utc),
            Some(5_400_000)
        );
        assert_eq!(next_run(&Recurrence::Every { minutes: 0 }, 0, &utc), None);
        assert_eq!(
            next_run(&Recurrence::Every { minutes: u32::MAX }, Millis::MAX, &utc),
            None
        );
    }

    #[test]
    fn a_single_run_is_only_in_the_future() {
        let utc = TimeZone::UTC;
        let once = Recurrence::Once { at: 10_000 };
        assert_eq!(next_run(&once, 9_999, &utc), Some(10_000));
        assert_eq!(next_run(&once, 10_000, &utc), None);
        assert_eq!(next_run(&once, 20_000, &utc), None);
        assert_eq!(next_run(&once, -5, &utc), Some(10_000));
    }

    #[test]
    fn instants_outside_the_calendar_do_not_panic() {
        let utc = TimeZone::UTC;
        for after in [Millis::MIN, Millis::MAX, i64::MAX / 2] {
            assert_eq!(next_run(&daily(1, 0, &[]), after, &utc), None);
        }
    }

    #[test]
    fn recurrences_are_checked() {
        assert!(check(&Recurrence::Every { minutes: 1 }).is_ok());
        assert!(
            check(&Recurrence::Every {
                minutes: MAX_EVERY_MINUTES
            })
            .is_ok()
        );
        assert!(check(&Recurrence::Every { minutes: 0 }).is_err());
        assert!(
            check(&Recurrence::Every {
                minutes: MAX_EVERY_MINUTES + 1
            })
            .is_err()
        );
        assert!(check(&daily(23, 59, &[0, 6])).is_ok());
        assert!(check(&daily(24, 0, &[])).is_err());
        assert!(check(&daily(0, 60, &[])).is_err());
        assert!(check(&daily(0, 0, &[7])).is_err());
        assert!(check(&Recurrence::Once { at: -1 }).is_ok());
    }
}
