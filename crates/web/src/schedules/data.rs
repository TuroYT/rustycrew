//! Schedules as plain data: how to read a recurrence aloud, and how a form becomes a
//! `ScheduleSpec`. Nothing here touches the browser, so all of it is tested on the host.

use rustycrew_i18n::{Text, t, text};
use rustycrew_proto::{
    Millis, ProjectId, Recurrence, RunConfig, RunStatus, Schedule, ScheduleSpec, ScheduleTarget,
    Thread, ThreadId, WorkspaceKind,
};

pub const WEEKDAYS: [Text; 7] = [
    text!("Mon", "lun."),
    text!("Tue", "mar."),
    text!("Wed", "mer."),
    text!("Thu", "jeu."),
    text!("Fri", "ven."),
    text!("Sat", "sam."),
    text!("Sun", "dim."),
];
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
            Self::Minutes => t!("minutes", "minutes"),
            Self::Hours => t!("hours", "heures"),
            Self::Days => t!("days", "jours"),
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

pub fn every_text(minutes: u32) -> String {
    match split_minutes(minutes) {
        (1, Unit::Days) => t!("Every day", "Tous les jours").to_owned(),
        (1, Unit::Hours) => t!("Every hour", "Toutes les heures").to_owned(),
        (1, Unit::Minutes) => t!("Every 1 minute", "Toutes les minutes").to_owned(),
        (n, Unit::Days) => t!(format!("Every {n} days"), format!("Tous les {n} jours")),
        (n, Unit::Hours) => t!(format!("Every {n} hours"), format!("Toutes les {n} heures")),
        (n, Unit::Minutes) => t!(
            format!("Every {n} minutes"),
            format!("Toutes les {n} minutes")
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
        [] => t!("Daily", "Tous les jours").to_owned(),
        [0, 1, 2, 3, 4] => t!("Weekdays", "En semaine").to_owned(),
        [5, 6] => t!("Weekends", "Le week-end").to_owned(),
        list => list
            .iter()
            .map(|d| WEEKDAYS[usize::from(*d)].get())
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// Whose clock a daily time follows, written after the time, when it is not the user's own:
/// ` (Europe/Paris)` for a zone other than the browser's, ` (server time)` for none.
pub fn zone_suffix(zone: Option<&str>, browser: Option<&str>) -> String {
    match zone.map(str::trim).filter(|zone| !zone.is_empty()) {
        Some(zone) if Some(zone) == browser => String::new(),
        Some(zone) => format!(" ({zone})"),
        None => t!(" (server time)", " (heure du serveur)").to_owned(),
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

/// How a recurrence reads in the list. `date` writes an instant in the user's own time and
/// `zone` is what [`zone_suffix`] gave.
pub fn recurrence_text(
    recurrence: &Recurrence,
    zone: &str,
    date: impl Fn(Millis) -> String,
) -> String {
    match recurrence {
        Recurrence::Once { at } => t!(
            format!("Once, {}", date(*at)),
            format!("Une fois, {}", date(*at))
        ),
        Recurrence::Every { minutes } => every_text(*minutes),
        Recurrence::Daily {
            hour,
            minute,
            weekdays,
        } => {
            let (days, time) = (weekdays_text(weekdays), clock_text(*hour, *minute));
            t!(
                format!("{days} at {time}{zone}"),
                format!("{days} à {time}{zone}")
            )
        }
        Recurrence::Unknown => t!(
            "Update to see when it runs",
            "Mettez à jour pour voir quand elle s’exécute"
        )
        .to_owned(),
    }
}

/// What the status line says about the next run: `Paused`, `Next run in 5m`,
/// `Not scheduled` (an enabled schedule that has no run left, such as a one-time run that
/// is done). `relative` writes how far ahead an instant is.
pub fn state_text(
    enabled: bool,
    next_run_at: Option<Millis>,
    relative: impl Fn(Millis) -> String,
) -> String {
    match (enabled, next_run_at) {
        (false, _) => t!("Paused", "En pause").to_owned(),
        (true, Some(at)) => t!(
            format!("Next run {}", relative(at)),
            format!("Prochaine exécution {}", relative(at))
        ),
        (true, None) => t!("Not scheduled", "Non planifiée").to_owned(),
    }
}

/// The word of the badge that says how the latest run ended, `None` before the first run.
pub fn run_label(status: RunStatus) -> Option<&'static str> {
    match status {
        RunStatus::Never => None,
        RunStatus::Queued => Some(t!("Queued", "En attente")),
        RunStatus::Running => Some(t!("Running", "En cours")),
        RunStatus::Succeeded => Some(t!("Succeeded", "Réussie")),
        RunStatus::Failed => Some(t!("Failed", "Échec")),
        RunStatus::Unknown => Some(t!("Unknown state", "État inconnu")),
    }
}

/// A prompt people often schedule, to start the form from.
pub struct Template {
    pub name: Text,
    pub detail: Text,
    pub prompt: &'static str,
    pub when: When,
    pub time: &'static str,
    pub weekdays: &'static [u8],
    pub every_minutes: u32,
}

pub const TEMPLATES: [Template; 3] = [
    Template {
        name: text!("Morning check", "Vérification du matin"),
        detail: text!(
            "Run the tests every weekday morning.",
            "Lancer les tests chaque matin en semaine."
        ),
        // not translated
        prompt: "Run the test suite and tell me what fails and why. Do not change any file.",
        when: When::Daily,
        time: "09:00",
        weekdays: &[0, 1, 2, 3, 4],
        every_minutes: 0,
    },
    Template {
        name: text!("Outdated dependencies", "Dépendances à jour"),
        detail: text!(
            "A weekly look at what needs an update.",
            "Chaque semaine, ce qui doit être mis à jour."
        ),
        // not translated
        prompt: "List the dependencies that have a newer version, say which updates are risky, and propose the order to do them in. Do not change any file.",
        when: When::Daily,
        time: "08:30",
        weekdays: &[0],
        every_minutes: 0,
    },
    Template {
        name: text!("Open to-dos", "Tâches à faire"),
        detail: text!(
            "Every day, the notes left in the code.",
            "Chaque jour, les notes laissées dans le code."
        ),
        // not translated
        prompt: "Find the TODO and FIXME comments added since yesterday and list them with their file and line.",
        when: When::Every,
        time: "09:00",
        weekdays: &[],
        every_minutes: 1440,
    },
];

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
        return Err(t!("Give the task a name.", "Donnez un nom à la tâche.").into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(t!(
            format!("Use at most {MAX_NAME_CHARS} characters for the name."),
            format!("Le nom fait au maximum {MAX_NAME_CHARS} caractères.")
        ));
    }
    if form.prompt.trim().is_empty() {
        return Err(t!("Write the prompt to send.", "Écrivez le prompt à envoyer.").into());
    }
    let recurrence = match form.when {
        When::Once => {
            let at = parse_local(&form.once).ok_or(t!(
                "Pick the date and time of the run.",
                "Choisissez la date et l’heure de l’exécution."
            ))?;
            if at <= now {
                return Err(t!(
                    "Pick a time in the future.",
                    "Choisissez un moment à venir."
                )
                .into());
            }
            Recurrence::Once { at }
        }
        When::Every => {
            let value = form.every_value.trim();
            let wrong = || {
                t!(
                    "Enter how many minutes, hours or days between runs, as a whole number.",
                    "Indiquez en nombre entier les minutes, heures ou jours entre deux exécutions."
                )
                .to_owned()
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
                return Err(t!(
                    format!("Runs must be at least {MIN_EVERY_MINUTES} minutes apart."),
                    format!("Il faut au moins {MIN_EVERY_MINUTES} minutes entre deux exécutions.")
                ));
            }
            if minutes > MAX_EVERY_MINUTES {
                return Err(
                    t!(
                        "Runs can be at most a year apart. For a single run, choose Once.",
                        "L’écart ne peut pas dépasser un an. Pour une seule exécution, choisissez « Une fois »."
                    )
                    .into(),
                );
            }
            Recurrence::Every { minutes }
        }
        When::Daily => {
            let (hour, minute) = parse_clock(&form.time).ok_or(t!(
                "Pick the time of day, such as 09:00.",
                "Choisissez une heure, par exemple 09:00."
            ))?;
            Recurrence::Daily {
                hour,
                minute,
                weekdays: normalize_weekdays(&form.weekdays),
            }
        }
    };
    let target = match form.target {
        Where::NewThread => ScheduleTarget::NewThread {
            project_id: form.project.clone().ok_or(t!(
                "Pick the project the thread starts in.",
                "Choisissez le projet où le fil démarre."
            ))?,
            config: form.config.clone(),
            workspace: form.workspace,
        },
        Where::Thread => ScheduleTarget::Thread {
            thread_id: form.thread.clone().ok_or(t!(
                "Pick the thread that receives the prompt.",
                "Choisissez le fil qui reçoit le prompt."
            ))?,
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

/// What a new schedule starts from when nothing else says otherwise.
pub struct Defaults {
    pub config: RunConfig,
    pub workspace: WorkspaceKind,
    pub project: Option<ProjectId>,
    /// The browser's zone, which new schedules read their times in.
    pub zone: Option<String>,
}

/// The form for a schedule being edited, for one started from a template, or for a blank one.
/// `local_input` writes an instant as a date-time field's text.
pub fn initial(
    existing: Option<&ScheduleSpec>,
    template: Option<&Template>,
    defaults: &Defaults,
    local_input: impl Fn(Millis) -> String,
) -> Form {
    let (every_value, every_unit) = match existing.map(|s| &s.recurrence) {
        Some(Recurrence::Every { minutes }) => split_minutes(*minutes),
        None if template.is_some_and(|t| t.every_minutes > 0) => {
            split_minutes(template.map_or(0, |t| t.every_minutes))
        }
        _ => (1, Unit::Hours),
    };
    let (when, once, time, weekdays) = match existing.map(|s| &s.recurrence) {
        Some(Recurrence::Once { at }) => (When::Once, local_input(*at), "09:00".to_owned(), vec![]),
        Some(Recurrence::Every { .. }) => (When::Every, String::new(), "09:00".to_owned(), vec![]),
        Some(Recurrence::Daily {
            hour,
            minute,
            weekdays,
        }) => (
            When::Daily,
            String::new(),
            clock_text(*hour, *minute),
            weekdays.clone(),
        ),
        Some(Recurrence::Unknown) | None => match template {
            Some(t) => (
                t.when,
                String::new(),
                t.time.to_owned(),
                t.weekdays.to_vec(),
            ),
            None => (When::Daily, String::new(), "09:00".to_owned(), vec![]),
        },
    };
    let (target, project, config, workspace, thread) = match existing.map(|s| &s.target) {
        Some(ScheduleTarget::NewThread {
            project_id,
            config,
            workspace,
        }) => (
            Where::NewThread,
            Some(project_id.clone()),
            config.clone(),
            *workspace,
            None,
        ),
        Some(ScheduleTarget::Thread { thread_id }) => (
            Where::Thread,
            None,
            defaults.config.clone(),
            defaults.workspace,
            Some(thread_id.clone()),
        ),
        Some(ScheduleTarget::Unknown) | None => (
            Where::NewThread,
            defaults.project.clone(),
            defaults.config.clone(),
            defaults.workspace,
            None,
        ),
    };
    Form {
        name: existing
            .map(|s| s.name.clone())
            .or_else(|| template.map(|t| t.name.get().to_owned()))
            .unwrap_or_default(),
        prompt: existing
            .map(|s| s.prompt.clone())
            .or_else(|| template.map(|t| t.prompt.to_owned()))
            .unwrap_or_default(),
        enabled: existing.is_none_or(|s| s.enabled),
        when,
        once,
        every_value: every_value.to_string(),
        every_unit,
        time,
        weekdays,
        target,
        project,
        config,
        workspace,
        thread,
        time_zone: match existing {
            Some(spec) => spec.time_zone.clone(),
            None => defaults.zone.clone(),
        },
    }
}

/// The zones a schedule can read its daily time in: the server's (empty value), the
/// browser's, and the one it already has, so that editing never changes it silently.
pub fn zone_options(browser: Option<&str>, current: &str) -> Vec<(String, String)> {
    let mut options = vec![(
        String::new(),
        t!("Server time", "Heure du serveur").to_owned(),
    )];
    if let Some(browser) = browser {
        options.push((
            browser.to_owned(),
            t!(
                format!("This browser ({browser})"),
                format!("Ce navigateur ({browser})")
            ),
        ));
    }
    if !current.is_empty() && !options.iter().any(|(value, _)| value == current) {
        options.push((current.to_owned(), current.to_owned()));
    }
    options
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
            || t!("A thread that no longer exists", "Un fil qui n’existe plus").to_owned(),
            |t| {
                t!(
                    format!("{} (archived, refuses messages)", t.title),
                    format!("{} (archivé, refuse les messages)", t.title)
                )
            },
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
            options: Default::default(),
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

    fn defaults() -> Defaults {
        Defaults {
            config: config(),
            workspace: WorkspaceKind::Worktree,
            project: Some("p".into()),
            zone: Some("Europe/Paris".into()),
        }
    }

    fn at(millis: Millis) -> String {
        format!("@{millis}")
    }

    #[test]
    fn a_blank_form_starts_daily_in_the_browsers_zone() {
        let f = initial(None, None, &defaults(), at);
        assert_eq!((f.when, f.time.as_str()), (When::Daily, "09:00"));
        assert_eq!(f.time_zone.as_deref(), Some("Europe/Paris"));
        assert_eq!(f.project, Some("p".into()));
        assert!(f.enabled && f.name.is_empty() && f.prompt.is_empty());
        assert_eq!((f.every_value.as_str(), f.every_unit), ("1", Unit::Hours));
    }

    #[test]
    fn a_template_fills_the_name_prompt_and_time() {
        let f = initial(None, Some(&TEMPLATES[0]), &defaults(), at);
        assert_eq!(f.name, "Morning check");
        assert_eq!(
            (f.when, f.weekdays.as_slice()),
            (When::Daily, &[0, 1, 2, 3, 4][..])
        );
        let every = initial(None, Some(&TEMPLATES[2]), &defaults(), at);
        assert_eq!(every.when, When::Every);
        assert_eq!(
            (every.every_value.as_str(), every.every_unit),
            ("1", Unit::Days)
        );
    }

    #[test]
    fn editing_gives_back_what_was_saved() {
        let paris = |weekdays: Vec<u8>| {
            let mut f = form();
            f.weekdays = weekdays;
            build(&f, 0, never).unwrap()
        };
        for spec in [paris(vec![]), paris(vec![1, 3])] {
            let f = initial(Some(&spec), None, &defaults(), at);
            assert_eq!(build(&f, 0, never).unwrap(), spec);
        }
        let mut every = form();
        every.when = When::Every;
        every.every_value = "90".into();
        let spec = build(&every, 0, never).unwrap();
        let f = initial(Some(&spec), None, &defaults(), at);
        assert_eq!(
            (f.every_value.as_str(), f.every_unit),
            ("90", Unit::Minutes)
        );
        assert_eq!(build(&f, 0, never).unwrap(), spec);
        let mut once = form();
        once.when = When::Once;
        let spec = build(&once, 0, |_| Some(900)).unwrap();
        let f = initial(Some(&spec), None, &defaults(), at);
        assert_eq!(f.once, "@900");
        assert_eq!(build(&f, 0, |_| Some(900)).unwrap(), spec);
    }

    #[test]
    fn a_schedule_keeps_the_server_zone_when_it_had_none() {
        let mut f = form();
        f.time_zone = None;
        let spec = build(&f, 0, never).unwrap();
        let again = initial(Some(&spec), None, &defaults(), at);
        assert_eq!(again.time_zone, None);
    }

    #[test]
    fn a_schedule_on_a_thread_keeps_its_thread() {
        let mut f = form();
        f.target = Where::Thread;
        f.thread = Some("t".into());
        let spec = build(&f, 0, never).unwrap();
        let again = initial(Some(&spec), None, &defaults(), at);
        assert_eq!(
            (again.target, again.thread.clone()),
            (Where::Thread, Some("t".into()))
        );
        assert_eq!(build(&again, 0, never).unwrap().target, spec.target);
    }

    #[test]
    fn the_zone_menu_keeps_the_current_zone_once() {
        let names = |options: Vec<(String, String)>| {
            options
                .into_iter()
                .map(|(value, _)| value)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(zone_options(None, "")), [""]);
        assert_eq!(
            names(zone_options(Some("Europe/Paris"), "")),
            ["", "Europe/Paris"]
        );
        assert_eq!(
            names(zone_options(Some("Europe/Paris"), "Europe/Paris")),
            ["", "Europe/Paris"]
        );
        assert_eq!(
            names(zone_options(Some("Europe/Paris"), "Asia/Tokyo")),
            ["", "Europe/Paris", "Asia/Tokyo"]
        );
        assert_eq!(names(zone_options(None, "Asia/Tokyo")), ["", "Asia/Tokyo"]);
    }

    #[test]
    fn recurrences_read_aloud() {
        let daily = |weekdays: Vec<u8>| Recurrence::Daily {
            hour: 9,
            minute: 5,
            weekdays,
        };
        let text = |r: &Recurrence| recurrence_text(r, "", |at| format!("@{at}"));
        assert_eq!(text(&daily(vec![])), "Daily at 09:05");
        assert_eq!(text(&daily(vec![0, 1, 2, 3, 4])), "Weekdays at 09:05");
        assert_eq!(text(&daily(vec![6, 5])), "Weekends at 09:05");
        assert_eq!(text(&daily(vec![0, 2])), "Mon, Wed at 09:05");
        assert_eq!(text(&daily(vec![0, 1, 2, 3, 4, 5, 6])), "Daily at 09:05");
        assert_eq!(text(&Recurrence::Once { at: 7 }), "Once, @7");
        assert_eq!(text(&Recurrence::Every { minutes: 15 }), "Every 15 minutes");
        // The zone follows a daily time only.
        assert_eq!(
            recurrence_text(&daily(vec![]), " (Asia/Tokyo)", |_| String::new()),
            "Daily at 09:05 (Asia/Tokyo)"
        );
        assert_eq!(
            recurrence_text(&Recurrence::Every { minutes: 5 }, " (Asia/Tokyo)", |_| {
                String::new()
            }),
            "Every 5 minutes"
        );
    }

    #[test]
    fn a_zone_is_named_only_when_it_is_not_the_users() {
        let paris = Some("Europe/Paris");
        assert_eq!(zone_suffix(paris, paris), "");
        assert_eq!(zone_suffix(Some(" Europe/Paris "), paris), "");
        assert_eq!(zone_suffix(Some("Asia/Tokyo"), paris), " (Asia/Tokyo)");
        assert_eq!(zone_suffix(Some("Asia/Tokyo"), None), " (Asia/Tokyo)");
        assert_eq!(zone_suffix(None, paris), " (server time)");
        assert_eq!(zone_suffix(Some("  "), paris), " (server time)");
    }

    #[test]
    fn the_status_line_names_the_next_run() {
        let relative = |at: Millis| format!("in {at}m");
        assert_eq!(state_text(false, Some(5), relative), "Paused");
        assert_eq!(state_text(false, None, relative), "Paused");
        assert_eq!(state_text(true, Some(5), relative), "Next run in 5m");
        assert_eq!(state_text(true, None, relative), "Not scheduled");
    }

    #[test]
    fn only_a_run_that_happened_has_a_badge() {
        assert_eq!(run_label(RunStatus::Never), None);
        for status in [
            RunStatus::Queued,
            RunStatus::Running,
            RunStatus::Succeeded,
            RunStatus::Failed,
        ] {
            assert!(run_label(status).is_some());
        }
    }

    #[test]
    fn every_template_makes_a_valid_schedule() {
        for template in &TEMPLATES {
            let mut f = form();
            f.name = template.name.en.into();
            f.prompt = template.prompt.into();
            f.when = template.when;
            f.time = template.time.into();
            f.weekdays = template.weekdays.to_vec();
            let (value, unit) = split_minutes(template.every_minutes.max(MIN_EVERY_MINUTES));
            f.every_value = value.to_string();
            f.every_unit = unit;
            assert!(build(&f, 0, never).is_ok(), "{}", template.name.en);
            assert!(template.name.en.chars().count() <= MAX_NAME_CHARS);
            assert!(template.name.fr.chars().count() <= MAX_NAME_CHARS);
            assert!(!template.detail.en.is_empty() && !template.detail.fr.is_empty());
        }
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
