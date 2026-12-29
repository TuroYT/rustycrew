//! What git can do next for a thread, and why it cannot do the rest.

use rustycrew_i18n::{Text, t, text};
use rustycrew_proto::{GitHost, GitStatus, PrState};

/// How the host calls a change request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Term {
    /// `PR`
    pub short: &'static str,
    /// `pull request`
    pub long: &'static str,
}

impl Term {
    pub fn of(host: GitHost) -> Self {
        let (short, long) = match host {
            GitHost::GitHub => ("PR", "pull request"), // not translated
            GitHost::GitLab => ("MR", "merge request"), // not translated
            GitHost::Other => (
                t!("change request", "demande de modification"),
                t!("change request", "demande de modification"),
            ),
        };
        Self { short, long }
    }
}

/// Steps that run one after the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Commit,
    Push,
    CommitPush,
    /// Pushes too, when there is something to push.
    Request,
    CommitPushRequest,
    Pull,
}

impl Action {
    pub fn commits(self) -> bool {
        matches!(
            self,
            Self::Commit | Self::CommitPush | Self::CommitPushRequest
        )
    }
    pub fn pushes(self) -> bool {
        !matches!(self, Self::Commit | Self::Pull)
    }
    pub fn requests(self) -> bool {
        matches!(self, Self::Request | Self::CommitPushRequest)
    }
}

/// What the main button of the group shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quick {
    pub label: String,
    /// What it does, or why it does nothing.
    pub action: Result<Action, String>,
}

impl Quick {
    fn new(label: impl Into<String>, action: Action) -> Self {
        Self {
            label: label.into(),
            action: Ok(action),
        }
    }
    pub fn blocked(label: &str, reason: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            action: Err(reason.into()),
        }
    }
}

const UP_TO_DATE: Text = text!(
    "Branch is up to date. No action needed.",
    "La branche est à jour. Rien à faire."
);
pub const NO_STATUS: Text = text!(
    "Git status is unavailable.",
    "L’état de Git est indisponible."
);
const NO_REMOTE: Text = text!(
    "Add an \"origin\" remote before pushing.",
    "Ajoutez un dépôt distant « origin » avant le push."
);

pub fn is_default(status: &GitStatus) -> bool {
    status.branch.is_some() && status.branch == status.default_branch
}

pub fn has_open_request(status: &GitStatus) -> bool {
    let state = status.pr.as_ref().map(|pr| pr.state);
    matches!(state, Some(PrState::Open | PrState::Draft))
}

/// Whether the remote lacks commits of the branch. Without an upstream, git counts none:
/// those the default branch lacks stand for them.
fn has_unpushed(status: &GitStatus) -> bool {
    if status.upstream.is_some() {
        status.ahead > 0
    } else {
        status.ahead_of_default > 0 || is_default(status)
    }
}

/// The main action, by the first rule that applies.
pub fn quick(status: &GitStatus) -> Quick {
    let term = Term::of(status.host);
    if status.branch.is_none() {
        let reason = t!(
            format!(
                "Create and checkout a ref before pushing or opening a {}.",
                term.long
            ),
            format!(
                "Créez une branche et placez-vous dessus avant de faire un push ou d’ouvrir une {}.",
                term.long
            )
        );
        return Quick::blocked("Commit", reason); // not translated
    }
    // A request can be opened from here, and would be the next step.
    let wants_request = !has_open_request(status) && !is_default(status) && status.can_open_pr;
    if !status.files.is_empty() {
        return if status.behind > 0 || !status.has_remote {
            Quick::new("Commit", Action::Commit) // not translated
        } else if wants_request {
            let label = t!(
                format!("Commit, push & {}", term.short),
                format!("Commit, push et {}", term.short)
            );
            Quick::new(label, Action::CommitPushRequest)
        } else {
            Quick::new(t!("Commit & push", "Commit et push"), Action::CommitPush)
        };
    }
    match (status.ahead > 0, status.behind > 0) {
        (true, true) => {
            return Quick::blocked(
                t!("Sync ref", "Synchroniser"),
                t!(
                    "Branch has diverged from upstream. Rebase/merge first.",
                    "La branche a divergé de la branche distante. Faites d’abord un rebase ou un merge."
                ),
            );
        }
        (false, true) => return Quick::new("Pull", Action::Pull), // not translated
        _ => {}
    }
    if has_unpushed(status) {
        return if !status.has_remote {
            Quick::blocked("Push", NO_REMOTE.get()) // not translated
        } else if wants_request {
            let label = t!(
                format!("Push & create {}", term.short),
                format!("Push et créer la {}", term.short)
            );
            Quick::new(label, Action::Request)
        } else {
            Quick::new("Push", Action::Push) // not translated
        };
    }
    if wants_request && status.ahead_of_default > 0 && status.has_remote {
        let label = t!(
            format!("Create {}", term.short),
            format!("Créer la {}", term.short)
        );
        return Quick::new(label, Action::Request);
    }
    if status.upstream.is_none() && status.has_remote && !has_open_request(status) {
        return Quick::blocked(
            "Push", // not translated
            t!("No local commits to push.", "Aucun commit local à envoyer."),
        );
    }
    Quick::blocked("Commit", UP_TO_DATE.get()) // not translated
}

/// Why nothing can be committed.
pub fn commit_obstacle(status: &GitStatus) -> Option<&'static str> {
    status.files.is_empty().then_some(t!(
        "Worktree is clean. Make changes before committing.",
        "Rien n’a changé dans le worktree. Modifiez des fichiers avant de faire un commit."
    ))
}

/// Why nothing can be pushed.
pub fn push_obstacle(status: &GitStatus) -> Option<&'static str> {
    if status.branch.is_none() {
        Some(t!(
            "Detached HEAD: check out a branch before pushing.",
            "HEAD détachée : placez-vous sur une branche avant le push."
        ))
    } else if status.behind > 0 {
        Some(t!(
            "Branch is behind upstream. Pull/rebase before pushing.",
            "La branche est en retard sur la branche distante. Faites un pull ou un rebase avant le push."
        ))
    } else if !status.has_remote {
        Some(NO_REMOTE.get())
    } else if !has_unpushed(status) {
        Some(t!(
            "No local commits to push.",
            "Aucun commit local à envoyer."
        ))
    } else {
        None
    }
}

/// Why no change request can be opened.
pub fn request_obstacle(status: &GitStatus) -> Option<String> {
    let term = Term::of(status.host);
    let reason = if status.branch.is_none() {
        t!(
            format!(
                "Detached HEAD: check out a branch before creating a {}.",
                term.long
            ),
            format!(
                "HEAD détachée : placez-vous sur une branche avant de créer une {}.",
                term.long
            )
        )
    } else if !status.can_open_pr {
        t!(
            "Pull requests need a GitHub repository and the gh tool, signed in on the server. Run gh auth login there.",
            "Les pull requests demandent un dépôt GitHub et l’outil gh, connecté sur le serveur. Lancez-y gh auth login."
        )
        .into()
    } else if is_default(status) || status.ahead_of_default == 0 {
        t!(
            format!("No local commits to include in a {}.", term.long),
            format!("Aucun commit local à mettre dans une {}.", term.long)
        )
    } else if status.behind > 0 {
        t!(
            format!(
                "Branch is behind upstream. Pull/rebase before creating a {}.",
                term.long
            ),
            format!(
                "La branche est en retard sur la branche distante. Faites un pull ou un rebase avant de créer une {}.",
                term.long
            )
        )
    } else {
        return None;
    };
    Some(reason)
}

/// The question asked before the default branch changes on the remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guard {
    pub title: &'static str,
    pub text: String,
    pub go_on: String,
}

/// `None` when the action leaves the default branch of the remote alone.
pub fn guard(action: Action, status: &GitStatus) -> Option<Guard> {
    let branch = status.branch.as_deref().filter(|_| is_default(status))?;
    let (title, text, go_on) = match action {
        Action::Commit | Action::Pull => return None,
        Action::Push | Action::Request => (
            t!("Push to default ref?", "Push sur la branche par défaut ?"),
            t!(
                format!(
                    "This action will push local commits on \"{branch}\". You can continue on this ref or create a feature ref and run the same action there."
                ),
                format!(
                    "Cette action va envoyer les commits locaux sur « {branch} ». Vous pouvez continuer sur cette branche, ou créer une branche de travail et y lancer la même action."
                )
            ),
            t!(format!("Push to {branch}"), format!("Push sur {branch}")),
        ),
        Action::CommitPush | Action::CommitPushRequest => (
            t!(
                "Commit & push to default ref?",
                "Commit et push sur la branche par défaut ?"
            ),
            t!(
                format!(
                    "This action will commit and push changes on \"{branch}\". You can continue on this ref or create a feature ref and run the same action there."
                ),
                format!(
                    "Cette action va faire un commit et un push des changements sur « {branch} ». Vous pouvez continuer sur cette branche, ou créer une branche de travail et y lancer la même action."
                )
            ),
            t!(
                format!("Commit & push to {branch}"),
                format!("Commit et push sur {branch}")
            ),
        ),
    };
    Some(Guard { title, text, go_on })
}

/// Longest name made from a commit message, in characters.
const LONGEST: usize = 48;

/// A branch named after the first line of a commit message: `feat: Read é` gives
/// `feature/feat-read`.
pub fn branch_name(message: &str) -> String {
    let mut name = String::new();
    for letter in message.lines().next().unwrap_or_default().chars() {
        if letter.is_ascii_alphanumeric() {
            name.push(letter.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
        if name.len() >= LONGEST {
            break;
        }
    }
    let name = name.trim_end_matches('-');
    format!("feature/{}", if name.is_empty() { "update" } else { name })
}

/// `name`, or the first of `name-2`, `name-3`… that is not taken.
pub fn free_name(name: &str, taken: &[String]) -> String {
    let is_free = |name: &str| !taken.iter().any(|known| known.eq_ignore_ascii_case(name));
    if is_free(name) {
        return name.into();
    }
    // One of these is free: there are more of them than names taken.
    (2..taken.len() + 3)
        .map(|number| format!("{name}-{number}"))
        .find(|name| is_free(name))
        .unwrap_or_else(|| name.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{ChangeKind, CheckState, FileStatus, PullRequest};

    /// A branch with a remote, all pushed, nothing to do.
    fn status() -> GitStatus {
        GitStatus {
            branch: Some("feat/x".into()),
            upstream: Some("origin/feat/x".into()),
            has_remote: true,
            can_open_pr: true,
            default_branch: Some("main".into()),
            host: GitHost::GitHub,
            ..GitStatus::default()
        }
    }

    fn dirty(mut status: GitStatus) -> GitStatus {
        status.files.push(FileStatus {
            path: "é.rs".into(),
            old_path: None,
            kind: ChangeKind::Modified,
            untracked: false,
            conflicted: false,
        });
        status
    }

    fn with_request(mut status: GitStatus, state: PrState) -> GitStatus {
        status.pr = Some(PullRequest {
            number: 1,
            url: String::new(),
            title: String::new(),
            state,
            checks: CheckState::None,
            base: "main".into(),
            head: "feat/x".into(),
        });
        status
    }

    fn on_main() -> GitStatus {
        GitStatus {
            branch: Some("main".into()),
            upstream: Some("origin/main".into()),
            ..status()
        }
    }

    fn does(status: &GitStatus) -> (String, Option<Action>) {
        let quick = quick(status);
        (quick.label, quick.action.ok())
    }

    #[test]
    fn changes_go_as_far_as_they_can() {
        let all = does(&dirty(status()));
        assert_eq!(
            all,
            ("Commit, push & PR".into(), Some(Action::CommitPushRequest))
        );
        let pushed = ("Commit & push".to_owned(), Some(Action::CommitPush));
        assert_eq!(does(&dirty(on_main())), pushed);
        assert_eq!(does(&dirty(with_request(status(), PrState::Draft))), pushed);
        let closed = dirty(with_request(status(), PrState::Merged));
        assert_eq!(does(&closed), all);
        let no_tool = GitStatus {
            can_open_pr: false,
            ..status()
        };
        assert_eq!(does(&dirty(no_tool)), pushed);

        let committed = ("Commit".to_owned(), Some(Action::Commit));
        let behind = GitStatus {
            behind: 1,
            ..status()
        };
        assert_eq!(does(&dirty(behind)), committed);
        let alone = GitStatus {
            has_remote: false,
            ..status()
        };
        assert_eq!(does(&dirty(alone)), committed);
    }

    #[test]
    fn commits_are_pushed_then_requested() {
        let ahead = GitStatus {
            ahead: 1,
            ahead_of_default: 1,
            ..status()
        };
        assert_eq!(
            does(&ahead),
            ("Push & create PR".into(), Some(Action::Request))
        );
        let gitlab = GitStatus {
            host: GitHost::GitLab,
            ..ahead.clone()
        };
        assert_eq!(does(&gitlab).0, "Push & create MR");
        let push = ("Push".to_owned(), Some(Action::Push));
        assert_eq!(does(&with_request(ahead.clone(), PrState::Open)), push);
        assert_eq!(
            does(&GitStatus {
                ahead: 1,
                ..on_main()
            }),
            push
        );
        let pushed = GitStatus {
            ahead: 0,
            ..ahead.clone()
        };
        assert_eq!(does(&pushed), ("Create PR".into(), Some(Action::Request)));
        let new = GitStatus {
            upstream: None,
            ..pushed
        };
        assert_eq!(does(&new).0, "Push & create PR");
        let alone = GitStatus {
            has_remote: false,
            ..ahead
        };
        assert_eq!(quick(&alone), Quick::blocked("Push", NO_REMOTE.get()));
    }

    #[test]
    fn a_branch_catches_up_with_its_upstream() {
        let behind = GitStatus {
            behind: 1,
            ..status()
        };
        assert_eq!(does(&behind), ("Pull".into(), Some(Action::Pull)));
        let diverged = GitStatus { ahead: 1, ..behind };
        assert_eq!(does(&diverged), ("Sync ref".into(), None));
    }

    #[test]
    fn nothing_to_do_says_why() {
        assert_eq!(quick(&status()), Quick::blocked("Commit", UP_TO_DATE.get()));
        assert_eq!(
            quick(&on_main()),
            Quick::blocked("Commit", UP_TO_DATE.get())
        );
        let new = GitStatus {
            upstream: None,
            ..status()
        };
        assert_eq!(does(&new), ("Push".into(), None));
        // Never pushed: git cannot count, but there is something to push.
        let first = GitStatus {
            upstream: None,
            ..on_main()
        };
        assert_eq!(does(&first), ("Push".into(), Some(Action::Push)));
        let detached = GitStatus {
            branch: None,
            ..status()
        };
        let reason = quick(&detached).action.unwrap_err();
        assert!(reason.contains("opening a pull request"));
        // Two unknown names are not the same branch.
        assert!(!is_default(&GitStatus::default()));
    }

    #[test]
    fn the_menu_says_what_is_missing() {
        assert!(commit_obstacle(&status()).is_some());
        assert_eq!(commit_obstacle(&dirty(status())), None);

        let push = |edit: fn(&mut GitStatus)| {
            let mut status = GitStatus {
                ahead: 1,
                ahead_of_default: 1,
                ..status()
            };
            edit(&mut status);
            (
                push_obstacle(&status).unwrap_or_default(),
                request_obstacle(&status).unwrap_or_default(),
            )
        };
        assert_eq!(push(|_| ()), ("", String::new()));
        assert!(push(|s| s.branch = None).0.starts_with("Detached"));
        assert!(push(|s| s.branch = None).1.starts_with("Detached"));
        assert!(push(|s| s.behind = 1).0.contains("behind"));
        assert!(push(|s| s.behind = 1).1.contains("behind"));
        assert!(push(|s| s.has_remote = false).0.contains("origin"));
        assert!(push(|s| s.can_open_pr = false).1.contains("gh auth login"));
        assert!(push(|s| s.ahead = 0).0.contains("No local commits"));
        // Pushed already, and still worth a request.
        assert_eq!(push(|s| s.ahead = 0).1, "");
        assert!(push(|s| s.ahead_of_default = 0).1.contains("No local"));
    }

    #[test]
    fn the_default_branch_is_guarded() {
        let asked = guard(Action::CommitPush, &on_main()).unwrap();
        assert_eq!(asked.go_on, "Commit & push to main");
        assert!(asked.text.contains("commit and push changes on \"main\""));
        assert_eq!(
            guard(Action::Push, &on_main()).unwrap().title,
            "Push to default ref?"
        );
        assert_eq!(guard(Action::Commit, &on_main()), None);
        assert_eq!(guard(Action::Pull, &on_main()), None);
        assert_eq!(guard(Action::CommitPush, &status()), None);
    }

    #[test]
    fn a_branch_is_named_after_its_commit() {
        assert_eq!(
            branch_name("fix: Read the cookie\n\nbody"),
            "feature/fix-read-the-cookie"
        );
        assert_eq!(branch_name("  --é--  "), "feature/update");
        assert_eq!(branch_name(""), "feature/update");
        let at_limit = branch_name(&"a".repeat(LONGEST));
        assert_eq!(at_limit, branch_name(&"a".repeat(LONGEST + 1)));
        // Cut after a separator, which goes too.
        let cut = branch_name(&format!("{} b", "a".repeat(LONGEST - 1)));
        assert_eq!(cut, format!("feature/{}", "a".repeat(LONGEST - 1)));
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let taken = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(free_name("a", &[]), "a");
        assert_eq!(free_name("a", &taken(&["A"])), "a-2");
        assert_eq!(free_name("a", &taken(&["a", "a-2", "a-4"])), "a-3");
        assert_eq!(free_name("a", &taken(&["a-2"])), "a");
    }
}
