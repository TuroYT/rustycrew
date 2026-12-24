//! Schedules as plain data: how to read a recurrence aloud, and how a form becomes a
//! `ScheduleSpec`. Nothing here touches the browser, so all of it is tested on the host.

use rustycrew_proto::{
    Millis, ProjectId, Recurrence, RunConfig, Schedule, ScheduleSpec, ScheduleTarget, Thread,
    ThreadId, WorkspaceKind,
};

pub const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
/// Shorter runs would pile up behind each other.
pub const MIN_EVERY_MINUTES: u32 = 5;
/// A year. Beyond that a one-time run is what is meant.
pub const MAX_EVERY_MINUTES: u32 = 366 * 1440;
const MAX_NAME_CHARS: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Minutes,
    Hours,
    Days,
}

impl Unit {
    pub const ALL: [Self; 3] = [Self::Minutes, Self::Hours, Self::Days];

    pub fn label(self) -> &'static str {
        match self {
            Self::Minutes => "minutes",
            Self::Hours => "hours",
            Self::Days => "days",
        }
    }

    fn minutes(self) -> u32 {
        match self {
            Self::Minutes => 1,
            Self::Hours => 60,
            Self::Days => 1440,
        }
    }
}

/// `90` minutes is 90 minutes, `120` is 2 hours, `2880` is 2 days.
pub fn split_minutes(minutes: u32) -> (u32, Unit) {
    for unit in [Unit::Days, Unit::Hours] {
        if minutes > 0 && minutes.is_multiple_of(unit.minutes()) {
            return (minutes / unit.minutes(), unit);
        }
    }
    (minutes, Unit::Minutes)
}

fn plural(count: u32, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

pub fn every_text(minutes: u32) -> String {
    match split_minutes(minutes) {
        (1, Unit::Days) => "Every day".to_owned(),
        (1, Unit::Hours) => "Every hour".to_owned(),
        (n, unit) => format!(
            "Every {}",
            plural(n, &unit.label()[..unit.label().len() - 1], unit.label())
        ),
    }
}

/// Sorted, each once, and none out of range. Seven days is the same as none: every day.
pub fn normalize_weekdays(days: &[u8]) -> Vec<u8> {
    let mut days: Vec<u8> = days.iter().copied().filter(|d| *d < 7).collect();
    days.sort_unstable();
    days.dedup();
    if days.len() == 7 { Vec::new() } else { days }
}

pub fn toggle_weekday(days: &[u8], day: u8) -> Vec<u8> {
    let mut next = days.to_vec();
    if let Some(at) = next.iter().position(|d| *d == day) {
        next.remove(at);
    } else {
        next.push(day);
    }
    normalize_weekdays(&next)
}

fn weekdays_text(days: &[u8]) -> String {
    match normalize_weekdays(days).as_slice() {
        [] => "every day".to_owned(),
        [0, 1, 2, 3, 4] => "on weekdays".to_owned(),
        [5, 6] => "on weekends".to_owned(),
        list => format!(
            "on {}",
            list.iter()
                .map(|d| WEEKDAYS[usize::from(*d)])
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

pub fn clock_text(hour: u8, minute: u8) -> String {
    format!("{hour:02}:{minute:02}")
}

/// `09:30`, as a time field gives it.
pub fn parse_clock(text: &str) -> Option<(u8, u8)> {
    let (hour, minute) = text.trim().split_once(':')?;
    let digits = |part: &str| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit());
    if !digits(hour) || !digits(minute) {
        return None;
    }
    let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some((hour, minute))
}

/// How a recurrence reads in the list. `date` writes an instant in the user's own time.
pub fn recurrence_text(recurrence: &Recurrence, date: impl Fn(Millis) -> String) -> String {
    match recurrence {
        Recurrence::Once { at } => format!("Once, {}", date(*at)),
        Recurrence::Every { minutes } => every_text(*minutes),
        Recurrence::Daily {
            hour,
            minute,
            weekdays,
        } => {
            let at = clock_text(*hour, *minute);
            match weekdays_text(weekdays).as_str() {
                "every day" => format!("Every day at {at}, server time"),
                days => format!("At {at} {days}, server time"),
            }
        }
    }
}

/// `2026-12-24T09:30` as a date-time field gives it: year, month, day, hour, minute.
pub fn split_local(text: &str) -> Option<(i32, u32, u32, u32, u32)> {
    let (date, time) = text.trim().split_once('T')?;
    // Checks the shape and that the day exists, so that the slices below are ASCII digits.
    crate::usage::data::Day::parse(date)?;
    let (hour, minute) = parse_clock(time)?;
    Some((
        date[..4].parse().ok()?,
        date[5..7].parse().ok()?,
        date[8..].parse().ok()?,
        hour.into(),
        minute.into(),
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Once,
    Every,
    Daily,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    NewThread,
    Thread,
}

/// Everything the dialog holds, as the user typed or picked it.
#[derive(Clone, Debug)]
pub struct Form {
    pub name: String,
    pub prompt: String,
    pub enabled: bool,
    pub when: When,
    /// A date-time field's text.
    pub once: String,
    pub every_value: String,
    pub every_unit: Unit,
    /// A time field's text.
    pub time: String,
    pub weekdays: Vec<u8>,
    pub target: Where,
    pub project: Option<ProjectId>,
    pub config: RunConfig,
    pub workspace: WorkspaceKind,
    pub thread: Option<ThreadId>,
    /// `None` is the server's own.
    pub time_zone: Option<String>,
}

/// Checks the form and builds what the server stores. `parse_local` turns a date-time
/// field's text into an instant in the browser's time zone.
pub fn build(
    form: &Form,
    now: Millis,
    parse_local: impl Fn(&str) -> Option<Millis>,
) -> Result<ScheduleSpec, String> {
    let name = form.name.trim();
    if name.is_empty() {
        return Err("Give the schedule a name.".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "Use at most {MAX_NAME_CHARS} characters for the name."
        ));
    }
    if form.prompt.trim().is_empty() {
        return Err("Write the prompt to send.".into());
    }
    let recurrence = match form.when {
        When::Once => {
            let at = parse_local(&form.once).ok_or("Pick the date and time of the run.")?;
            if at <= now {
                return Err("Pick a time in the future.".into());
            }
            Recurrence::Once { at }
        }
        When::Every => {
            let value = form.every_value.trim();
            let wrong = || {
                "Enter how many minutes, hours or days between runs, as a whole number.".to_owned()
            };
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(wrong());
            }
            let minutes = value
                .parse::<u32>()
                .ok()
                .and_then(|n| n.checked_mul(form.every_unit.minutes()))
                .ok_or_else(wrong)?;
            if minutes < MIN_EVERY_MINUTES {
                return Err(format!(
                    "Runs must be at least {MIN_EVERY_MINUTES} minutes apart."
                ));
            }
            if minutes > MAX_EVERY_MINUTES {
                return Err(
                    "Runs can be at most a year apart. For a single run, choose Once.".into(),
                );
            }
            Recurrence::Every { minutes }
        }
        When::Daily => {
            let (hour, minute) =
                parse_clock(&form.time).ok_or("Pick the time of day, such as 09:00.")?;
            Recurrence::Daily {
                hour,
                minute,
                weekdays: normalize_weekdays(&form.weekdays),
            }
        }
    };
    let target = match form.target {
        Where::NewThread => ScheduleTarget::NewThread {
            project_id: form
                .project
                .clone()
                .ok_or("Pick the project the thread starts in.")?,
            config: form.config.clone(),
            workspace: form.workspace,
        },
        Where::Thread => ScheduleTarget::Thread {
            thread_id: form
                .thread
                .clone()
                .ok_or("Pick the thread that receives the prompt.")?,
        },
    };
    Ok(ScheduleSpec {
        name: name.to_owned(),
        prompt: form.prompt.trim().to_owned(),
        recurrence,
        target,
        enabled: form.enabled,
        time_zone: form.time_zone.clone(),
    })
}

/// Schedules that will run soonest come first, paused ones last, by name.
pub fn order(schedules: &mut [Schedule]) {
    schedules.sort_by(|a, b| {
        let key = |s: &Schedule| {
            (
                !s.spec.enabled,
                s.next_run_at.unwrap_or(Millis::MAX),
                s.spec.name.to_lowercase(),
            )
        };
        key(a).cmp(&key(b))
    });
}

/// Threads a schedule can send to: not archived, most recent first. `current` stays
/// listed, marked, if it has been archived or is unknown, so that editing never changes it silently.
pub fn thread_choices(
    threads: &[Thread],
    project_name: impl Fn(&Thread) -> String,
    current: Option<&ThreadId>,
) -> Vec<(ThreadId, String)> {
    let mut live: Vec<&Thread> = threads.iter().filter(|t| t.archived_at.is_none()).collect();
    live.sort_by_key(|t| std::cmp::Reverse(t.last_activity_at));
    let mut choices: Vec<(ThreadId, String)> = live
        .into_iter()
        .map(|t| (t.id.clone(), format!("{} ({})", t.title, project_name(t))))
        .collect();
    if let Some(current) = current.filter(|c| !choices.iter().any(|(id, _)| id == *c)) {
        let label = threads.iter().find(|t| t.id == *current).map_or_else(
            || "A thread that no longer exists".to_owned(),
            |t| format!("{} (archived, refuses messages)", t.title),
        );
        choices.push((current.clone(), label));
    }
    choices
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::PermissionMode;

    fn config() -> RunConfig {
        RunConfig {
            agent: "claude".into(),
            model: None,
            effort: None,
            mode: PermissionMode::Supervised,
            plan: false,
        }
    }

    fn form() -> Form {
        Form {
            name: " Morning check ".into(),
            prompt: " Run the tests ".into(),
            enabled: true,
            when: When::Daily,
            once: String::new(),
            every_value: "30".into(),
            every_unit: Unit::Minutes,
            time: "09:00".into(),
            weekdays: vec![],
            target: Where::NewThread,
            project: Some("p".into()),
            config: config(),
            workspace: WorkspaceKind::Worktree,
            thread: None,
            time_zone: Some("Europe/Paris".into()),
        }
    }

    fn never(_: &str) -> Option<Millis> {
        None
    }

    #[test]
    fn minutes_use_the_largest_exact_unit() {
        for (minutes, expected) in [
            (1, (1, Unit::Minutes)),
            (5, (5, Unit::Minutes)),
            (59, (59, Unit::Minutes)),
            (60, (1, Unit::Hours)),
            (90, (90, Unit::Minutes)),
            (120, (2, Unit::Hours)),
            (1440, (1, Unit::Days)),
            (2880, (2, Unit::Days)),
            (1500, (25, Unit::Hours)),
            (0, (0, Unit::Minutes)),
        ] {
            assert_eq!(split_minutes(minutes), expected, "{minutes}");
        }
        assert_eq!(every_text(60), "Every hour");
        assert_eq!(every_text(1440), "Every day");
        assert_eq!(every_text(30), "Every 30 minutes");
        assert_eq!(every_text(1), "Every 1 minute");
        assert_eq!(every_text(180), "Every 3 hours");
        assert_eq!(every_text(4320), "Every 3 days");
    }

    #[test]
    fn weekdays_are_toggled_sorted_and_seven_means_every_day() {
        assert_eq!(toggle_weekday(&[], 2), [2]);
        assert_eq!(toggle_weekday(&[2], 0), [0, 2]);
        assert_eq!(toggle_weekday(&[0, 2], 2), [0]);
        assert_eq!(toggle_weekday(&[0], 0), Vec::<u8>::new());
        assert_eq!(toggle_weekday(&[0, 1, 2, 3, 4, 5], 6), Vec::<u8>::new());
        assert_eq!(normalize_weekdays(&[6, 6, 9, 1]), [1, 6]);
    }

    #[test]
    fn daily_runs_say_whose_clock_they_follow() {
        let daily = |weekdays: Vec<u8>| Recurrence::Daily {
            hour: 9,
            minute: 5,
            weekdays,
        };
        let text = |r: &Recurrence| recurrence_text(r, |at| format!("@{at}"));
        assert_eq!(text(&daily(vec![])), "Every day at 09:05, server time");
        assert_eq!(
            text(&daily(vec![0, 1, 2, 3, 4])),
            "At 09:05 on weekdays, server time"
        );
        assert_eq!(
            text(&daily(vec![6, 5])),
            "At 09:05 on weekends, server time"
        );
        assert_eq!(
            text(&daily(vec![0, 2])),
            "At 09:05 on Mon, Wed, server time"
        );
        assert_eq!(text(&Recurrence::Once { at: 7 }), "Once, @7");
        assert_eq!(text(&Recurrence::Every { minutes: 15 }), "Every 15 minutes");
    }

    #[test]
    fn clock_fields_are_strict() {
        for (text, expected) in [
            ("09:30", Some((9, 30))),
            (" 00:00 ", Some((0, 0))),
            ("23:59", Some((23, 59))),
        ] {
            assert_eq!(parse_clock(text), expected);
        }
        for bad in [
            "",
            "9:30",
            "24:00",
            "12:60",
            "12",
            "12:3",
            "ab:cd",
            "12:30:00",
            "-1:30",
            "١٢:٣٠",
        ] {
            assert_eq!(parse_clock(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn date_time_fields_split_into_parts() {
        assert_eq!(split_local("2026-12-24T09:30"), Some((2026, 12, 24, 9, 30)));
        assert_eq!(split_local(" 2028-02-29T00:00 "), Some((2028, 2, 29, 0, 0)));
        for bad in [
            "",
            "2026-12-24",
            "2026-12-24T",
            "2026-02-30T10:00",
            "2026-12-24 10:00",
            "2026-12-24T25:00",
            "T10:00",
        ] {
            assert_eq!(split_local(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_good_form_becomes_a_trimmed_spec() {
        let spec = build(&form(), 0, never).unwrap();
        assert_eq!(spec.name, "Morning check");
        assert_eq!(spec.prompt, "Run the tests");
        assert_eq!(
            spec.recurrence,
            Recurrence::Daily {
                hour: 9,
                minute: 0,
                weekdays: vec![]
            }
        );
        assert!(matches!(
            spec.target,
            ScheduleTarget::NewThread {
                workspace: WorkspaceKind::Worktree,
                ..
            }
        ));
        assert!(spec.enabled);
    }

    #[test]
    fn names_and_prompts_are_needed_and_the_name_is_limited_by_characters() {
        let mut f = form();
        f.name = " \t".into();
        assert!(build(&f, 0, never).unwrap_err().contains("name"));
        let mut f = form();
        f.prompt = "\n".into();
        assert!(build(&f, 0, never).unwrap_err().contains("prompt"));
        let mut f = form();
        f.name = "é".repeat(MAX_NAME_CHARS);
        assert!(build(&f, 0, never).is_ok());
        f.name.push('é');
        assert!(build(&f, 0, never).is_err());
    }

    #[test]
    fn a_single_run_must_be_in_the_future() {
        let mut f = form();
        f.when = When::Once;
        f.once = "x".into();
        assert!(build(&f, 100, |_| Some(101)).is_ok());
        assert_eq!(
            build(&f, 100, |_| Some(100)).unwrap_err(),
            "Pick a time in the future."
        );
        assert_eq!(
            build(&f, 100, |_| Some(5)).unwrap_err(),
            "Pick a time in the future."
        );
        assert!(build(&f, 100, never).unwrap_err().contains("date and time"));
        assert_eq!(
            build(&f, 100, |_| Some(500)).unwrap().recurrence,
            Recurrence::Once { at: 500 }
        );
    }

    #[test]
    fn intervals_have_a_floor_and_never_overflow() {
        let mut f = form();
        f.when = When::Every;
        let minutes = |f: &Form| build(f, 0, never).map(|s| s.recurrence);
        f.every_value = "5".into();
        assert_eq!(minutes(&f), Ok(Recurrence::Every { minutes: 5 }));
        f.every_value = "4".into();
        assert!(minutes(&f).unwrap_err().contains("at least 5"));
        f.every_unit = Unit::Hours;
        assert_eq!(minutes(&f), Ok(Recurrence::Every { minutes: 240 }));
        f.every_unit = Unit::Days;
        f.every_value = " 2 ".into();
        assert_eq!(minutes(&f), Ok(Recurrence::Every { minutes: 2880 }));
        for bad in [
            "",
            "0",
            "-5",
            "1.5",
            "x",
            "4294967295",
            "99999999999999999999",
        ] {
            f.every_value = bad.into();
            assert!(minutes(&f).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn daily_runs_keep_their_weekdays_in_order() {
        let mut f = form();
        f.weekdays = vec![4, 0, 4];
        assert_eq!(
            build(&f, 0, never).unwrap().recurrence,
            Recurrence::Daily {
                hour: 9,
                minute: 0,
                weekdays: vec![0, 4]
            }
        );
        f.time = "9h".into();
        assert!(build(&f, 0, never).is_err());
    }

    #[test]
    fn a_target_needs_its_project_or_thread() {
        let mut f = form();
        f.project = None;
        assert!(build(&f, 0, never).unwrap_err().contains("project"));
        f.target = Where::Thread;
        assert!(build(&f, 0, never).unwrap_err().contains("thread"));
        f.thread = Some("t".into());
        assert_eq!(
            build(&f, 0, never).unwrap().target,
            ScheduleTarget::Thread {
                thread_id: "t".into()
            }
        );
    }

    fn schedule(name: &str, enabled: bool, next: Option<Millis>) -> Schedule {
        let mut spec = build(&form(), 0, never).unwrap();
        spec.name = name.into();
        spec.enabled = enabled;
        Schedule {
            id: name.into(),
            spec,
            next_run_at: next,
            last_run_at: None,
            last_thread_id: None,
            last_error: None,
            last_status: rustycrew_proto::RunStatus::Never,
        }
    }

    #[test]
    fn the_next_run_comes_first_and_paused_schedules_last() {
        let mut all = vec![
            schedule("paused", false, Some(1)),
            schedule("later", true, Some(50)),
            schedule("never", true, None),
            schedule("Soon", true, Some(5)),
            schedule("also later", true, Some(50)),
        ];
        order(&mut all);
        let names: Vec<_> = all.iter().map(|s| s.spec.name.as_str()).collect();
        assert_eq!(names, ["Soon", "also later", "later", "never", "paused"]);
        order(&mut []);
    }
}
