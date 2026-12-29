//! Which changes to show, and whether they can be asked for yet.

use rustycrew_i18n::t;
use rustycrew_proto::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Follows the last turn that ended.
    LastTurn,
    Fixed(DiffScope),
}

/// What the choice comes down to right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    Diff(DiffScope),
    /// No turn has ended yet.
    NoTurn,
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
            .iter()
            .rfind(|turn| turn.status != TurnStatus::Running)
            .map_or(Wanted::NoTurn, of_turn),
        Choice::Fixed(DiffScope::Turn { turn_id }) => turns
            .iter()
            .find(|turn| turn.id == *turn_id)
            .map_or(Wanted::Gone, of_turn),
        Choice::Fixed(scope) => Wanted::Diff(scope.clone()),
    }
}

/// The name of a choice on the button that changes it.
pub fn title(choice: &Choice, turns: &[Turn], commits: &[Commit]) -> String {
    match choice {
        Choice::LastTurn => t!("Latest turn", "Dernier tour").into(),
        Choice::Fixed(DiffScope::Branch) => t!("Changes", "Changements").into(),
        Choice::Fixed(DiffScope::Uncommitted) => t!("Uncommitted", "Non commité").into(),
        Choice::Fixed(DiffScope::Turn { turn_id }) => {
            turns.iter().find(|turn| turn.id == *turn_id).map_or_else(
                || t!("Turn", "Tour").into(),
                |turn| {
                    t!(
                        format!("Turn {}", turn.ordinal),
                        format!("Tour {}", turn.ordinal)
                    )
                },
            )
        }
        Choice::Fixed(DiffScope::Commit { sha }) => commits
            .iter()
            .find(|commit| commit.sha == *sha)
            .map_or_else(
                || format!("Commit {}", short_sha(sha)), // not translated
                |commit| commit.subject.clone(),
            ),
    }
}

pub fn short_sha(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// What is said while the changes load.
pub fn loading(choice: &Choice) -> &'static str {
    match choice {
        Choice::Fixed(DiffScope::Branch) => t!("Loading changes…", "Chargement des changements…"),
        Choice::Fixed(DiffScope::Uncommitted) => t!(
            "Loading uncommitted changes…",
            "Chargement des changements non commités…"
        ),
        Choice::Fixed(DiffScope::Commit { .. }) => t!("Loading commit…", "Chargement du commit…"),
        Choice::LastTurn | Choice::Fixed(DiffScope::Turn { .. }) => {
            t!(
                "Loading the changes of the turn…",
                "Chargement des changements du tour…"
            )
        }
    }
}

/// The value under which this browser keeps a choice as the one to start with. Turns and
/// commits belong to one thread, so they are not kept.
pub fn stored(choice: &Choice) -> Option<&'static str> {
    match choice {
        Choice::LastTurn => Some("latest-turn"),
        Choice::Fixed(DiffScope::Branch) => Some("branch"),
        Choice::Fixed(DiffScope::Uncommitted) => Some("uncommitted"),
        Choice::Fixed(_) => None,
    }
}

/// Reverses [`stored`]. Everything the branch changed is the default.
pub fn restored(value: Option<&str>) -> Choice {
    match value {
        Some("latest-turn") => Choice::LastTurn,
        Some("uncommitted") => Choice::Fixed(DiffScope::Uncommitted),
        _ => Choice::Fixed(DiffScope::Branch),
    }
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
    fn the_last_turn_that_ended_is_followed() {
        let resolve = |turns: &[Turn]| resolve(&Choice::LastTurn, turns);
        let done = turn("a", TurnStatus::Completed, READY);
        assert_eq!(resolve(&[]), Wanted::NoTurn);
        for (status, checkpoint, expected) in [
            (
                TurnStatus::Running,
                Checkpoint::Pending,
                Wanted::Diff(of("a")),
            ),
            (TurnStatus::Failed, Checkpoint::Pending, Wanted::Measuring),
            (
                TurnStatus::Completed,
                Checkpoint::Unavailable,
                Wanted::Unmeasured,
            ),
            (TurnStatus::Interrupted, READY, Wanted::Diff(of("b"))),
        ] {
            let last = turn("b", status, checkpoint);
            assert_eq!(resolve(&[done.clone(), last]), expected);
        }
        let running = turn("a", TurnStatus::Running, Checkpoint::Pending);
        assert_eq!(resolve(&[running]), Wanted::NoTurn);
    }

    #[test]
    fn a_chosen_turn_can_be_running_or_gone() {
        assert_eq!(resolve(&Choice::Fixed(of("x")), &[]), Wanted::Gone);
        let running = turn("x", TurnStatus::Running, Checkpoint::Pending);
        assert_eq!(
            resolve(&Choice::Fixed(of("x")), &[running]),
            Wanted::Running
        );
        let branch = Choice::Fixed(DiffScope::Branch);
        assert_eq!(resolve(&branch, &[]), Wanted::Diff(DiffScope::Branch));
    }

    #[test]
    fn choices_that_fit_any_thread_are_kept() {
        for choice in [
            Choice::LastTurn,
            Choice::Fixed(DiffScope::Uncommitted),
            Choice::Fixed(DiffScope::Branch),
        ] {
            assert_eq!(restored(stored(&choice)), choice);
        }
        assert_eq!(stored(&Choice::Fixed(of("a"))), None);
        assert_eq!(restored(None), Choice::Fixed(DiffScope::Branch));
        assert_eq!(restored(Some("?")), Choice::Fixed(DiffScope::Branch));
    }

    #[test]
    fn titles_name_turns_and_commits() {
        let commit = Commit {
            sha: "0123456789".into(),
            subject: "fix: é".into(),
            author: String::new(),
            committed_at: 0,
        };
        let of_commit = |sha: &str| Choice::Fixed(DiffScope::Commit { sha: sha.into() });
        let title = |choice: &Choice| {
            let turns = [turn("a", TurnStatus::Completed, READY)];
            title(choice, &turns, std::slice::from_ref(&commit))
        };
        assert_eq!(title(&Choice::Fixed(of("a"))), "Turn 1");
        assert_eq!(title(&Choice::Fixed(of("b"))), "Turn");
        assert_eq!(title(&of_commit("0123456789")), "fix: é");
        assert_eq!(title(&of_commit("abc")), "Commit abc");
        assert_eq!(title(&of_commit("abcdefghi")), "Commit abcdefg");
    }
}
