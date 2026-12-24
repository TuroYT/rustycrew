//! Which changes to show, and whether they can be asked for yet.

use crate::ui::SelectOption;
use rustycrew_proto::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Follows the last turn.
    LastTurn,
    Fixed(DiffScope),
}

/// What the choice comes down to right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    Diff(DiffScope),
    /// The turn has not ended.
    Running,
    /// The turn ended a moment ago.
    Measuring,
    /// Nothing recorded what this turn changed.
    Unmeasured,
    /// The turn was removed by going back in the conversation.
    Gone,
}

fn of_turn(turn: &Turn) -> Wanted {
    match turn.checkpoint {
        _ if turn.status == TurnStatus::Running => Wanted::Running,
        Checkpoint::Pending => Wanted::Measuring,
        Checkpoint::Unavailable => Wanted::Unmeasured,
        Checkpoint::Ready { .. } => Wanted::Diff(DiffScope::Turn {
            turn_id: turn.id.clone(),
        }),
    }
}

/// `turns` are oldest first.
pub fn resolve(choice: &Choice, turns: &[Turn]) -> Wanted {
    match choice {
        Choice::LastTurn => turns
            .last()
            .map_or(Wanted::Diff(DiffScope::Uncommitted), of_turn),
        Choice::Fixed(DiffScope::Turn { turn_id }) => turns
            .iter()
            .find(|turn| turn.id == *turn_id)
            .map_or(Wanted::Gone, of_turn),
        Choice::Fixed(scope) => Wanted::Diff(scope.clone()),
    }
}

/// The value of a choice in the picker.
pub fn value(choice: &Choice) -> String {
    match choice {
        Choice::LastTurn => "last".into(),
        Choice::Fixed(DiffScope::Uncommitted) => "uncommitted".into(),
        Choice::Fixed(DiffScope::Branch) => "branch".into(),
        Choice::Fixed(DiffScope::Turn { turn_id }) => format!("turn:{turn_id}"),
        Choice::Fixed(DiffScope::Commit { sha }) => format!("commit:{sha}"),
    }
}

/// Reverses [`value`].
pub fn parse(value: &str) -> Option<Choice> {
    Some(match value {
        "last" => Choice::LastTurn,
        "uncommitted" => Choice::Fixed(DiffScope::Uncommitted),
        "branch" => Choice::Fixed(DiffScope::Branch),
        _ => {
            let (kind, id) = value.split_once(':')?;
            Choice::Fixed(match kind {
                "turn" => DiffScope::Turn { turn_id: id.into() },
                "commit" => DiffScope::Commit { sha: id.into() },
                _ => return None,
            })
        }
    })
}

/// Everything the picker offers. `ago` writes a time.
pub fn options(
    base: Option<&str>,
    turns: &[Turn],
    commits: &[Commit],
    ago: impl Fn(Millis) -> String,
) -> Vec<SelectOption> {
    let option = |choice: Choice, label: String, hint: String, group: &str| SelectOption {
        hint,
        group: group.into(),
        ..SelectOption::new(value(&choice), label)
    };
    let branch = base.map_or_else(
        || "Everything since the branch began".into(),
        |base| format!("Everything since the branch left {base}"),
    );
    let mut out = vec![
        option(
            Choice::LastTurn,
            "Last turn".into(),
            "Follows the conversation".into(),
            "",
        ),
        option(
            Choice::Fixed(DiffScope::Uncommitted),
            "Uncommitted".into(),
            "Not in any commit yet".into(),
            "",
        ),
        option(
            Choice::Fixed(DiffScope::Branch),
            "Whole branch".into(),
            branch,
            "",
        ),
    ];
    out.extend(turns.iter().rev().map(|turn| {
        let hint = match turn.checkpoint {
            Checkpoint::Ready {
                files,
                additions,
                deletions,
            } => {
                let files = crate::panel::count(files as usize, "file");
                format!(
                    "{}, {files} +{additions} -{deletions}",
                    ago(turn.started_at)
                )
            }
            _ => ago(turn.started_at),
        };
        let scope = DiffScope::Turn {
            turn_id: turn.id.clone(),
        };
        let label = format!("Turn {}", turn.ordinal);
        option(Choice::Fixed(scope), label, hint, "Turns")
    }));
    out.extend(commits.iter().map(|commit| {
        let sha: String = commit.sha.chars().take(7).collect();
        let hint = format!("{sha}, {}, {}", commit.author, ago(commit.committed_at));
        let scope = DiffScope::Commit {
            sha: commit.sha.clone(),
        };
        option(
            Choice::Fixed(scope),
            commit.subject.clone(),
            hint,
            "Commits",
        )
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(id: &str, status: TurnStatus, checkpoint: Checkpoint) -> Turn {
        Turn {
            id: id.into(),
            thread_id: "t".into(),
            ordinal: 1,
            status,
            error: None,
            config: Settings::default().default_config,
            started_at: 0,
            ended_at: None,
            usage: None,
            checkpoint,
            failure: None,
        }
    }

    const READY: Checkpoint = Checkpoint::Ready {
        files: 1,
        additions: 2,
        deletions: 0,
    };

    fn of(id: &str) -> DiffScope {
        DiffScope::Turn { turn_id: id.into() }
    }

    #[test]
    fn the_last_turn_is_followed_through_its_states() {
        let resolve = |turns: &[Turn]| resolve(&Choice::LastTurn, turns);
        let done = turn("a", TurnStatus::Completed, READY);
        assert_eq!(resolve(&[]), Wanted::Diff(DiffScope::Uncommitted));
        assert_eq!(resolve(std::slice::from_ref(&done)), Wanted::Diff(of("a")));
        for (status, checkpoint, expected) in [
            (TurnStatus::Running, Checkpoint::Pending, Wanted::Running),
            (TurnStatus::Failed, Checkpoint::Pending, Wanted::Measuring),
            (
                TurnStatus::Completed,
                Checkpoint::Unavailable,
                Wanted::Unmeasured,
            ),
            (TurnStatus::Interrupted, READY, Wanted::Diff(of("b"))),
        ] {
            assert_eq!(
                resolve(&[done.clone(), turn("b", status, checkpoint)]),
                expected
            );
        }
    }

    #[test]
    fn a_removed_turn_is_gone() {
        assert_eq!(resolve(&Choice::Fixed(of("x")), &[]), Wanted::Gone);
        let branch = Choice::Fixed(DiffScope::Branch);
        assert_eq!(resolve(&branch, &[]), Wanted::Diff(DiffScope::Branch));
    }

    #[test]
    fn choices_survive_the_picker() {
        for choice in [
            Choice::LastTurn,
            Choice::Fixed(DiffScope::Uncommitted),
            Choice::Fixed(DiffScope::Branch),
            Choice::Fixed(of("a:b")),
            Choice::Fixed(DiffScope::Commit { sha: "f00".into() }),
        ] {
            assert_eq!(parse(&value(&choice)), Some(choice));
        }
        assert_eq!(parse(""), None);
        assert_eq!(parse("nope:1"), None);
    }

    #[test]
    fn newest_turns_come_first() {
        let turns = [
            turn("a", TurnStatus::Completed, READY),
            turn("b", TurnStatus::Running, Checkpoint::Pending),
        ];
        let options = options(Some("main"), &turns, &[], |_| "now".into());
        let values: Vec<&str> = options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(
            values,
            ["last", "uncommitted", "branch", "turn:b", "turn:a"]
        );
        assert_eq!(options[3].hint, "now");
        assert_eq!(options[4].hint, "now, 1 file +2 -0");
        assert!(options[2].hint.ends_with("main"));
    }
}
