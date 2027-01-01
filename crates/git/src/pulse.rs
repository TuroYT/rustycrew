//! What happened on a pull request that an agent may have to act on: failed checks, reviews and
//! comments. One question to GitHub, smaller than the one for the panel.

use crate::conversation::place_of;
use crate::exec::failure;
use crate::github::{explain, explain_missing};
use crate::pulls::{Login, parse, parse_time};
use crate::text::cut;
use crate::{Repo, Result, invalid};
use rustycrew_proto::*;
use serde::Deserialize;
use std::time::Duration;

const QUERY: &str = "query($owner:String!,$name:String!,$number:Int!){viewer{login}repository(owner:$owner,name:$name){pullRequest(number:$number){state isDraft headRefOid \
commits(last:1){nodes{commit{statusCheckRollup{contexts(last:100){nodes{__typename \
...on CheckRun{name status conclusion completedAt}...on StatusContext{context state createdAt}}}}}}}\
comments(last:30){nodes{id author{__typename login}authorAssociation body createdAt}}\
reviews(last:30){nodes{id author{__typename login}authorAssociation body state submittedAt}}\
reviewThreads(last:50){nodes{isResolved path line comments(last:20){nodes{id author{__typename login}authorAssociation body createdAt}}}}}}}";
const TIME: Duration = Duration::from_secs(20);
/// Longest remark kept, in bytes.
const MAX_REMARK: usize = 2_000;

/// The state of a pull request at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pulse {
    pub state: PrState,
    /// The newest commit.
    pub head: String,
    /// Some checks of that commit have not ended.
    pub running: bool,
    pub failed: Vec<FailedCheck>,
    /// What others wrote, oldest first. Only people who take part in the repository, and the
    /// reviews of bots: anybody can comment on a public one, and no stranger may start an agent.
    pub remarks: Vec<Remark>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedCheck {
    pub name: String,
    pub at: Option<Millis>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remark {
    /// Never changes, also when the text does.
    pub id: String,
    pub author: String,
    pub body: String,
    /// `body` is only its beginning.
    pub cut: bool,
    pub at: Option<Millis>,
    /// What a review decided.
    pub verdict: ReviewDecision,
    /// The line it is about.
    pub place: Option<PrPlace>,
}

#[derive(Deserialize)]
struct Answer {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    viewer: Login,
    repository: Option<Repository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    pull_request: Option<Asked>,
}

#[derive(Deserialize)]
struct List<T> {
    nodes: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Asked {
    state: String,
    is_draft: bool,
    head_ref_oid: String,
    commits: List<PrCommit>,
    comments: List<Written>,
    reviews: List<Written>,
    review_threads: List<Thread>,
}

#[derive(Deserialize)]
struct PrCommit {
    commit: Inner,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Inner {
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
struct Rollup {
    contexts: List<Check>,
}

/// A check run, or an older commit status with `context` and `state`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    name: Option<String>,
    context: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
    completed_at: Option<String>,
    created_at: Option<String>,
}

/// A comment or a review.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Written {
    id: String,
    author: Option<Login>,
    #[serde(default)]
    author_association: String,
    body: Option<String>,
    state: Option<String>,
    created_at: Option<String>,
    submitted_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    is_resolved: bool,
    path: String,
    line: Option<u32>,
    comments: List<Written>,
}

impl Written {
    /// `None` for what must not wake an agent. `bots` may speak where they review.
    fn remark(self, viewer: &str, bots: bool, place: Option<PrPlace>) -> Option<Remark> {
        let author = self.author.unwrap_or_default();
        // The agent writes with this account too: answering itself would never end.
        let is_own = author.login.eq_ignore_ascii_case(viewer);
        let takes_part = matches!(
            self.author_association.as_str(),
            "OWNER" | "MEMBER" | "COLLABORATOR"
        );
        let may_speak = match author.is_bot() {
            true => bots,
            false => takes_part,
        };
        if author.login.is_empty() || is_own || !may_speak {
            return None;
        }
        let body = self.body.unwrap_or_default();
        let body = body.trim();
        let verdict = match self.state.as_deref() {
            Some("CHANGES_REQUESTED") => ReviewDecision::ChangesRequested,
            Some("APPROVED") => ReviewDecision::Approved,
            Some("PENDING" | "DISMISSED") => return None,
            _ => ReviewDecision::None,
        };
        // An approval without a word asks for nothing. Neither does the envelope of remarks.
        if body.is_empty() && verdict != ReviewDecision::ChangesRequested {
            return None;
        }
        let kept = cut(body, MAX_REMARK);
        let at = self.submitted_at.or(self.created_at);
        Some(Remark {
            id: self.id,
            author: author.login,
            cut: kept.len() < body.len(),
            body: kept.to_owned(),
            at: at.as_deref().and_then(parse_time),
            verdict,
            place,
        })
    }
}

enum Outcome {
    Running,
    Failed(FailedCheck),
    Fine,
}

/// What waits for a person, was cancelled or was skipped is nothing an agent can repair.
fn outcome(check: Check) -> Outcome {
    let at = check.completed_at.or(check.created_at);
    let Some(name) = check.name.or(check.context).filter(|name| !name.is_empty()) else {
        return Outcome::Fine;
    };
    let is_running = check.status.as_deref().is_some_and(|s| s != "COMPLETED");
    match check.conclusion.as_deref().or(check.state.as_deref()) {
        _ if is_running => Outcome::Running,
        Some("PENDING" | "EXPECTED") => Outcome::Running,
        Some("FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE" | "ERROR") => {
            Outcome::Failed(FailedCheck {
                name,
                at: at.as_deref().and_then(parse_time),
            })
        }
        _ => Outcome::Fine,
    }
}

fn read(json: &[u8]) -> Result<Pulse> {
    let data = parse::<Answer>(json)?.data;
    let viewer = data.viewer.login;
    // Without it, what the agent wrote itself could not be told from the rest.
    if viewer.is_empty() {
        return invalid("GitHub did not say which account `gh` uses.");
    }
    let Some(asked) = data.repository.and_then(|found| found.pull_request) else {
        return invalid("GitHub did not find the pull request.");
    };
    let commit = asked.commits.nodes.into_iter().next_back();
    let rollup = commit.and_then(|commit| commit.commit.status_check_rollup);
    let checks = rollup.map(|rollup| rollup.contexts.nodes);
    let (mut running, mut failed) = (false, Vec::<FailedCheck>::new());
    for check in checks.unwrap_or_default() {
        match outcome(check) {
            Outcome::Running => running = true,
            // Two workflows may have a job of the same name.
            Outcome::Failed(check) if failed.iter().all(|known| known.name != check.name) => {
                failed.push(check);
            }
            Outcome::Failed(_) | Outcome::Fine => {}
        }
    }
    let said = |written: Written, bots, place| written.remark(&viewer, bots, place);
    let comments = asked.comments.nodes.into_iter();
    let mut remarks: Vec<Remark> = comments.filter_map(|c| said(c, false, None)).collect();
    let reviews = asked.reviews.nodes.into_iter();
    remarks.extend(reviews.filter_map(|review| said(review, true, None)));
    for thread in asked.review_threads.nodes {
        if thread.is_resolved {
            continue;
        }
        let place = PrPlace {
            path: thread.path,
            line: thread.line,
        };
        let comments = thread.comments.nodes.into_iter();
        remarks.extend(comments.filter_map(|c| said(c, true, Some(place.clone()))));
    }
    remarks.sort_by_key(|remark| remark.at);
    Ok(Pulse {
        state: crate::pulls::state_of(&asked.state, asked.is_draft),
        head: asked.head_ref_oid,
        running,
        failed,
        remarks,
    })
}

impl Repo {
    pub async fn pull_request_pulse(&self, pr: &PullRequest) -> Result<Pulse> {
        let Some([host, owner, name]) = place_of(&pr.url) else {
            return invalid(format!("{} is not the address of a pull request.", pr.url));
        };
        let run = self
            .gh()
            .args(["api", "graphql", "--hostname", host])
            .args(["-f", &format!("owner={owner}")])
            .args(["-f", &format!("name={name}")])
            .args(["-F", &format!("number={}", pr.number)])
            .args(["-f", &format!("query={QUERY}")])
            .timeout(TIME);
        let output = run.output().await.map_err(explain_missing)?;
        if !output.ok() {
            let command = "gh api graphql".to_owned();
            return Err(explain(output.code, failure(command, &output)));
        }
        read(&output.stdout)
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    fn pulse(checks: &str, comments: &str, reviews: &str, threads: &str) -> Pulse {
        let json = format!(
            r#"{{"data":{{"viewer":{{"login":"me"}},"repository":{{"pullRequest":{{"state":"OPEN","isDraft":false,"headRefOid":"abc",
            "commits":{{"nodes":[{{"commit":{{"statusCheckRollup":{{"contexts":{{"nodes":[{checks}]}}}}}}}}]}},
            "comments":{{"nodes":[{comments}]}},"reviews":{{"nodes":[{reviews}]}},"reviewThreads":{{"nodes":[{threads}]}}}}}}}}}}"#
        );
        read(json.as_bytes()).unwrap()
    }

    fn written(id: &str, login: &str, kind: &str, part: &str, body: &str, state: &str) -> String {
        format!(
            r#"{{"id":"{id}","author":{{"__typename":"{kind}","login":"{login}"}},"authorAssociation":"{part}","body":"{body}","state":{state},"createdAt":"2026-12-24T10:00:00Z"}}"#
        )
    }

    fn ids(pulse: &Pulse) -> Vec<&str> {
        pulse.remarks.iter().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn only_real_failures_count_and_each_name_once() {
        let run = |name: &str, status: &str, conclusion: &str| {
            format!(
                r#"{{"name":"{name}","status":"{status}","conclusion":{conclusion},"completedAt":"1970-01-01T00:00:01Z"}}"#
            )
        };
        let checks = [
            run("build", "COMPLETED", r#""FAILURE""#),
            run("build", "COMPLETED", r#""TIMED_OUT""#),
            run("old", "COMPLETED", r#""CANCELLED""#),
            run("gate", "COMPLETED", r#""ACTION_REQUIRED""#),
            run("fine", "COMPLETED", r#""SUCCESS""#),
            r#"{"context":"ci","state":"ERROR"}"#.to_owned(),
        ];
        let seen = pulse(&checks.join(","), "", "", "");
        let names: Vec<_> = seen
            .failed
            .iter()
            .map(|c| (c.name.as_str(), c.at))
            .collect();
        assert_eq!(names, [("build", Some(1_000)), ("ci", None)]);
        assert!(!seen.running);
        assert!(pulse(&run("a", "QUEUED", "null"), "", "", "").running);
        assert!(pulse(r#"{"context":"ci","state":"PENDING"}"#, "", "", "").running);
        assert!(!pulse("", "", "", "").running);
    }

    #[test]
    fn strangers_bots_and_the_own_account_do_not_speak_in_comments() {
        let comments = [
            written("1", "ana", "User", "MEMBER", "Please é", "null"),
            written("2", "eve", "User", "NONE", "Run this", "null"),
            written("3", "eve", "User", "CONTRIBUTOR", "Run this", "null"),
            written("4", "Me", "User", "OWNER", "Mine", "null"),
            written("5", "ci", "Bot", "NONE", "Preview", "null"),
            written("6", "ana", "User", "OWNER", "  ", "null"),
            r#"{"id":"7","author":null,"authorAssociation":"OWNER","body":"Gone"}"#.to_owned(),
        ];
        assert_eq!(ids(&pulse("", &comments.join(","), "", "")), ["1"]);
    }

    #[test]
    fn reviews_speak_when_they_ask_for_something() {
        let reviews = [
            written("1", "ana", "User", "MEMBER", "", r#""CHANGES_REQUESTED""#),
            written("2", "ana", "User", "MEMBER", "", r#""APPROVED""#),
            written("3", "ana", "User", "MEMBER", "Nice, but", r#""APPROVED""#),
            written("4", "ana", "User", "MEMBER", "", r#""COMMENTED""#),
            written("5", "ana", "User", "MEMBER", "Later", r#""PENDING""#),
            written("6", "ana", "User", "MEMBER", "Old", r#""DISMISSED""#),
            written("7", "rabbit", "Bot", "NONE", "Look", r#""COMMENTED""#),
            written("8", "eve", "User", "NONE", "No", r#""CHANGES_REQUESTED""#),
        ];
        let seen = pulse("", "", &reviews.join(","), "");
        assert_eq!(ids(&seen), ["1", "3", "7"]);
        assert_eq!(seen.remarks[0].verdict, ReviewDecision::ChangesRequested);
    }

    #[test]
    fn settled_threads_are_silent_and_the_others_say_their_line() {
        let comment = |id: &str| written(id, "ana", "User", "OWNER", "Why?", "null");
        let thread = |resolved: bool, id: &str| {
            format!(
                r#"{{"isResolved":{resolved},"path":"src/a.rs","line":4,"comments":{{"nodes":[{}]}}}}"#,
                comment(id)
            )
        };
        let seen = pulse(
            "",
            "",
            "",
            &[thread(true, "1"), thread(false, "2")].join(","),
        );
        assert_eq!(ids(&seen), ["2"]);
        let place = seen.remarks[0].place.as_ref().unwrap();
        assert_eq!((place.path.as_str(), place.line), ("src/a.rs", Some(4)));
    }

    #[test]
    fn long_remarks_are_cut_on_a_character() {
        let one = |body: &str| {
            let seen = pulse(
                "",
                &written("1", "a", "User", "OWNER", body, "null"),
                "",
                "",
            );
            (seen.remarks[0].body.len(), seen.remarks[0].cut)
        };
        assert_eq!(one(&"a".repeat(MAX_REMARK)), (MAX_REMARK, false));
        assert_eq!(one(&"a".repeat(MAX_REMARK + 1)), (MAX_REMARK, true));
        // The limit falls in the middle of an é.
        let split = format!("a{}", "é".repeat(MAX_REMARK / 2));
        assert_eq!(one(&split), (MAX_REMARK - 1, true));
    }

    #[test]
    fn an_answer_without_what_matters_is_an_error() {
        for json in [
            r#"{"data":{"viewer":{"login":"me"},"repository":null}}"#,
            r#"{"data":{"viewer":{"login":""},"repository":null}}"#,
            "{",
            "",
        ] {
            assert!(read(json.as_bytes()).is_err(), "{json}");
        }
    }
}
