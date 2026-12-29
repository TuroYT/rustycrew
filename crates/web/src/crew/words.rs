//! What the crew does, in words. Pure.

use crate::composer::meter::compact;
use rustycrew_i18n::{one, t};
use rustycrew_proto::*;

const SECOND: i64 = 1000;
const MINUTE: i64 = 60 * SECOND;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// The state, for whoever cannot see the gear.
pub fn state(state: CrewState) -> &'static str {
    match state {
        CrewState::Queued => t!("Waiting", "En attente"),
        CrewState::Running => t!("At work", "En cours"),
        CrewState::Waiting => t!("Needs you", "Action requise"),
        CrewState::Done => t!("Finished", "Terminé"),
        CrewState::Failed => t!("Failed", "Échec"),
        CrewState::Stopped => t!("Stopped", "Arrêté"),
        CrewState::Unknown => t!("Unknown state", "État inconnu"),
    }
}

/// `42 s`, `8 min`, `3 h 32 min`, `2 d 3 h`
pub fn duration(millis: i64) -> String {
    let millis = millis.max(0);
    let two = |large: i64, unit: &str, small: i64, rest: &str| match small {
        0 => format!("{large} {unit}"),
        _ => format!("{large} {unit} {small} {rest}"),
    };
    if millis < MINUTE {
        format!("{} s", millis / SECOND)
    } else if millis < HOUR {
        format!("{} min", millis / MINUTE)
    } else if millis < DAY {
        two(millis / HOUR, "h", millis % HOUR / MINUTE, "min")
    } else {
        two(millis / DAY, t!("d", "j"), millis % DAY / HOUR, "h")
    }
}

/// `2nd try`. Nothing the first time.
pub fn attempt(number: u32) -> Option<String> {
    let ending = match (number % 10, number % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    (number > 1).then(|| t!(format!("{number}{ending} try"), format!("{number}e essai")))
}

/// `Opus 5.6` for `claude-opus-5-6-20261101[1m]`. What does not read that way stays as it is.
pub fn model(id: &str) -> String {
    let bare = id.split('[').next().unwrap_or(id);
    let Some(rest) = bare.strip_prefix("claude-") else {
        let short = !bare.is_empty() && bare.chars().all(|letter| letter.is_ascii_lowercase());
        return if short { capital(bare) } else { id.to_owned() };
    };
    let is_number = |part: &&str| part.len() < 4 && part.chars().all(|c| c.is_ascii_digit());
    let is_date = |part: &str| part.len() == 8 && part.chars().all(|c| c.is_ascii_digit());
    let parts: Vec<&str> = rest.split('-').filter(|part| !is_date(part)).collect();
    let version: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| is_number(part))
        .collect();
    let name: Vec<String> = parts
        .iter()
        .filter(|part| !is_number(part))
        .map(|part| capital(part))
        .collect();
    format!("{} {}", name.join(" "), version.join("."))
        .trim()
        .to_owned()
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// `2nd try, Explore, Opus 5.6, 84k tokens, 31 tool calls`. `model` is its name as shown.
pub fn facts(member: &CrewMember, model: Option<String>) -> String {
    let calls = |count: u32| match count {
        1 => t!("1 tool call", "1 appel d’outil").to_owned(),
        count => t!(
            format!("{count} tool calls"),
            format!("{count} appels d’outils")
        ),
    };
    let tokens = member.tokens.filter(|tokens| *tokens > 0);
    [
        attempt(member.attempt),
        member.role.clone(),
        model,
        tokens.map(|tokens| {
            t!(
                format!("{} tokens", compact(tokens)),
                format!("{} tokens", compact(tokens))
            )
        }),
        member.tool_calls.filter(|count| *count > 0).map(calls),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// The first line of a text with something to read, without the marks of a title or a list.
fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(|line| line.trim().trim_start_matches(['#', '*', '>', '-', ' ']))
        .map(|line| line.replace("**", "").replace('`', ""))
        .find(|line| !line.trim().is_empty())
}

/// What a member does right now, or what came of it. `after` tells what it waits for.
pub fn doing(member: &CrewMember, after: Option<String>) -> String {
    let result = || member.result.as_deref().and_then(first_line);
    match member.state {
        CrewState::Waiting => t!("Waits for your answer", "Attend votre réponse").to_owned(),
        CrewState::Queued => after
            .unwrap_or_else(|| t!("Waits for a free place", "Attend une place libre").to_owned()),
        CrewState::Running => {
            let open = member.actions.iter().rfind(|act| act.ended_at.is_none());
            let last = open.or(member.actions.last());
            let now = member.now.clone().or(last.map(|act| act.text.clone()));
            now.filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| t!("Thinking", "Réflexion").to_owned())
        }
        CrewState::Done if member.cached => t!(
            "Taken over from an earlier run",
            "Repris d’une exécution précédente"
        )
        .to_owned(),
        CrewState::Done => result().unwrap_or_else(|| t!("Finished", "Terminé").to_owned()),
        CrewState::Failed => result().unwrap_or_else(|| {
            t!("Failed without saying why", "Échec sans explication").to_owned()
        }),
        CrewState::Stopped => t!("Stopped", "Arrêté").to_owned(),
        CrewState::Unknown => t!(
            "This version cannot tell what it does",
            "Cette version ne sait pas dire ce qu’il fait"
        )
        .to_owned(),
    }
}

/// How long it has worked, or worked. Nothing for one that did not begin.
pub fn span(member: &CrewMember) -> Option<(Millis, Option<Millis>)> {
    let start = match member.state {
        CrewState::Queued => return None,
        _ => member.started_at.or(Some(member.created_at)),
    };
    start.map(|start| {
        let end = member
            .state
            .is_over()
            .then(|| member.ended_at.unwrap_or(start));
        (start, end)
    })
}

/// A line of the log of a member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logged {
    /// `None` for what goes on now.
    pub at: Option<Millis>,
    pub text: String,
    /// A path or a command that follows the text.
    pub code: String,
    pub failed: bool,
}

impl Logged {
    fn new(at: Option<Millis>, kind: Option<ToolKind>, text: &str, failed: bool) -> Self {
        let coded = matches!(
            kind,
            Some(ToolKind::Read | ToolKind::Edit | ToolKind::Command)
        );
        let (text, code) = text.split_once(' ').filter(|_| coded).unwrap_or((text, ""));
        Self {
            at,
            text: text.to_owned(),
            code: code.to_owned(),
            failed,
        }
    }
}

/// Its last actions, then what it does now.
pub fn log(member: &CrewMember) -> Vec<Logged> {
    let is_over = member.state.is_over();
    let done = member
        .actions
        .iter()
        .filter(|act| is_over || act.ended_at.is_some());
    let mut lines: Vec<Logged> = done
        .map(|act| Logged::new(Some(act.at), Some(act.kind), &act.text, act.failed))
        .collect();
    if matches!(member.state, CrewState::Running | CrewState::Waiting) {
        let text = doing(member, None);
        // Between two actions the last one is still the news.
        let last = member.actions.last().filter(|last| last.text == text);
        let is_past = last.is_some_and(|last| last.ended_at.is_some());
        let text = if is_past {
            t!("Thinking", "Réflexion")
        } else {
            &text
        };
        lines.push(Logged::new(None, last.map(|last| last.kind), text, false));
    }
    lines
}

/// What follows the number of those that wait for the user.
pub fn needs(count: usize) -> &'static str {
    if count == 1 {
        t!(
            "needs you",
            if one(count) {
                "vous attend"
            } else {
                "vous attendent"
            }
        )
    } else {
        t!(
            "need you",
            if one(count) {
                "vous attend"
            } else {
                "vous attendent"
            }
        )
    }
}

pub fn finished(count: usize) -> &'static str {
    t!("finished", if one(count) { "terminé" } else { "terminés" })
}

fn failed(count: usize) -> &'static str {
    t!("failed", if one(count) { "échec" } else { "échecs" })
}

fn stopped(count: usize) -> &'static str {
    t!("stopped", if one(count) { "arrêté" } else { "arrêtés" })
}

/// `10 finished, 1 failed, 2 stopped`
pub fn ended(states: impl IntoIterator<Item = CrewState>) -> String {
    let (mut done, mut failed, mut stopped) = (0, 0, 0);
    for state in states {
        match state {
            CrewState::Done => done += 1,
            CrewState::Failed => failed += 1,
            CrewState::Stopped => stopped += 1,
            _ => {}
        }
    }
    list(&[
        (done, finished(done)),
        (failed, self::failed(failed)),
        (stopped, self::stopped(stopped)),
    ])
}

/// `2 finished, 1 at work, 3 waiting`: everybody, in the order of the work.
pub fn states(states: impl IntoIterator<Item = CrewState> + Clone) -> String {
    let count = |wanted: CrewState| {
        let states = states.clone().into_iter();
        states.filter(|state| *state == wanted).count()
    };
    let need = count(CrewState::Waiting);
    let now = list(&[
        (need, needs(need)),
        (count(CrewState::Running), t!("at work", "en cours")),
        (count(CrewState::Queued), t!("waiting", "en attente")),
    ]);
    let parts = [ended(states.clone()), now];
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// `2 finished, 1 waiting`, without what there is none of.
pub fn list(counts: &[(usize, &str)]) -> String {
    let some = counts.iter().filter(|(count, _)| *count > 0);
    some.map(|(count, word)| format!("{count} {word}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `truth`, `truth and eyes`. Nothing when there are too many to name.
pub fn names(names: &[&str]) -> Option<String> {
    match names {
        [one] => Some((*one).to_owned()),
        [one, two] => Some(t!(format!("{one} and {two}"), format!("{one} et {two}"))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(state: CrewState) -> CrewMember {
        let id = CrewId {
            row: "a".into(),
            index: None,
        };
        CrewMember {
            state,
            ..CrewMember::new(id, "é", 100)
        }
    }

    fn act(text: &str, at: Millis, ended_at: Option<Millis>) -> CrewAction {
        CrewAction {
            kind: ToolKind::Read,
            text: text.into(),
            at,
            ended_at,
            failed: false,
        }
    }

    #[test]
    fn durations_have_two_units_at_most() {
        for (millis, text) in [
            (-5, "0 s"),
            (59_999, "59 s"),
            (MINUTE, "1 min"),
            (HOUR - 1, "59 min"),
            (HOUR, "1 h"),
            (3 * HOUR + 32 * MINUTE, "3 h 32 min"),
            (DAY - 1, "23 h 59 min"),
            (DAY, "1 d"),
            (2 * DAY + 3 * HOUR, "2 d 3 h"),
        ] {
            assert_eq!(duration(millis), text, "{millis}");
        }
    }

    #[test]
    fn tries_are_counted_from_the_second() {
        let words: Vec<_> = [1, 2, 3, 4, 11, 12, 13, 21, 112]
            .map(|n| attempt(n).unwrap_or_default())
            .into();
        let expected = [
            "",
            "2nd try",
            "3rd try",
            "4th try",
            "11th try",
            "12th try",
            "13th try",
            "21st try",
            "112th try",
        ];
        assert_eq!(words, expected);
    }

    #[test]
    fn models_are_named_as_people_do() {
        for (id, name) in [
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-opus-5-6-20261101[1m]", "Opus 5.6"),
            ("claude-3-5-haiku-20241022", "Haiku 3.5"),
            ("claude-sonnet-5", "Sonnet 5"),
            ("haiku", "Haiku"),
            ("gpt-5.2-codex", "gpt-5.2-codex"),
            ("", ""),
        ] {
            assert_eq!(model(id), name, "{id}");
        }
    }

    #[test]
    fn facts_leave_out_what_nobody_knows() {
        let mut member = member(CrewState::Running);
        assert_eq!(facts(&member, None), "");
        member.tokens = Some(0);
        member.tool_calls = Some(1);
        assert_eq!(facts(&member, None), "1 tool call");
        member.tokens = Some(84_000);
        member.attempt = 2;
        let expected = "2nd try, Opus 5.6, 84k tokens, 1 tool call";
        assert_eq!(facts(&member, Some("Opus 5.6".into())), expected);
    }

    #[test]
    fn a_member_says_what_it_does_and_then_what_came_of_it() {
        let mut one = member(CrewState::Running);
        assert_eq!(doing(&one, None), "Thinking");
        one.actions = vec![act("Read a", 1, Some(2)), act("Read b", 3, None)];
        assert_eq!(doing(&one, None), "Read b");
        one.now = Some("Run é".into());
        assert_eq!(doing(&one, None), "Run é");
        one.state = CrewState::Done;
        assert_eq!(doing(&one, None), "Finished");
        one.result = Some("\n## **All** good\nmore".into());
        assert_eq!(doing(&one, None), "All good");
        one.cached = true;
        assert_eq!(doing(&one, None), "Taken over from an earlier run");
        one.state = CrewState::Failed;
        assert_eq!(doing(&one, None), "All good");
        one.state = CrewState::Queued;
        assert_eq!(doing(&one, None), "Waits for a free place");
        assert_eq!(doing(&one, Some("After a".into())), "After a");
    }

    #[test]
    fn the_time_starts_with_the_work_and_stops_with_it() {
        let mut one = member(CrewState::Queued);
        one.started_at = Some(150);
        assert_eq!(span(&one), None);
        one.state = CrewState::Running;
        assert_eq!(span(&one), Some((150, None)));
        one.started_at = None;
        assert_eq!(span(&one), Some((100, None)));
        // Nobody knows when it ended.
        one.state = CrewState::Stopped;
        assert_eq!(span(&one), Some((100, Some(100))));
        one.ended_at = Some(180);
        assert_eq!(span(&one), Some((100, Some(180))));
    }

    #[test]
    fn the_log_ends_with_what_goes_on() {
        let mut one = member(CrewState::Running);
        one.actions = vec![act("Read a", 1, Some(2)), act("Read b", 3, None)];
        let lines = |one: &CrewMember| -> Vec<(Option<Millis>, String)> {
            let line = |l: Logged| (l.at, format!("{} {}", l.text, l.code).trim().to_owned());
            log(one).into_iter().map(line).collect()
        };
        assert_eq!(
            lines(&one),
            [(Some(1), "Read a".into()), (None, "Read b".into())]
        );
        one.actions[1].ended_at = Some(4);
        assert_eq!(lines(&one).last(), Some(&(None, "Thinking".into())));
        one.state = CrewState::Waiting;
        let last = lines(&one).pop();
        assert_eq!(last, Some((None, "Waits for your answer".into())));
        one.state = CrewState::Done;
        one.actions[1].ended_at = None;
        assert_eq!(lines(&one).len(), 2);
        assert_eq!(lines(&member(CrewState::Queued)), []);
    }

    #[test]
    fn counts_leave_out_the_zeros() {
        use CrewState::*;
        assert_eq!(ended([Done, Done, Failed]), "2 finished, 1 failed");
        assert_eq!(ended([Stopped, Running]), "1 stopped");
        assert_eq!(ended([]), "");
        assert_eq!(states([]), "");
        assert_eq!(states([Waiting, Failed, Waiting]), "1 failed, 2 need you");
        assert_eq!(
            states([Queued, Running, Done]),
            "1 finished, 1 at work, 1 waiting"
        );
        assert_eq!(names(&["a", "b"]).as_deref(), Some("a and b"));
        assert_eq!(names(&["a", "b", "c"]), None);
    }
}
