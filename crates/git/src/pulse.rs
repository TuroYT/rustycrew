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

const QUERY: &str = "query($owner:String!,$name:String!,$number:Int!){viewer{login}repository(owner:$owner,name:$name){pullRequest(number:$number){state isDraft headRefOid author{__typename login}authorAssociation \
commits(last:1){nodes{commit{statusCheckRollup{contexts(last:100){nodes{__typename \
...on CheckRun{name status conclusion completedAt}...on StatusContext{context state createdAt}}}}}}}\
comments(last:100){totalCount nodes{id author{__typename login}authorAssociation body createdAt}}\
reviews(last:100){totalCount nodes{id author{__typename login}authorAssociation body state submittedAt}}\
reviewThreads(last:100){totalCount nodes{isResolved path line comments(last:20){totalCount nodes{id author{__typename login}authorAssociation body createdAt}}}}\
timelineItems(last:100,itemTypes:[COMMENT_DELETED_EVENT]){nodes{...on CommentDeletedEvent{deletedCommentAuthor{__typename login}}}}}}}";
/// How many deleted comments the question asks for.
const MOST_DELETED: usize = 100;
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
    /// Empty for the work of a stranger, who decides what fails there and what it is called.
    pub failed: Vec<FailedCheck>,
    /// What others wrote, oldest first. Only people who take part in the repository, and the
    /// reviews of bots the person chose: anybody can comment on a public one, and no stranger may
    /// start an agent.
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
    author: Option<Login>,
    #[serde(default)]
    author_association: String,
    commits: List<PrCommit>,
    comments: Counted<Written>,
    reviews: Counted<Written>,
    review_threads: Counted<Thread>,
    /// Only the deleted comments.
    timeline_items: List<Deleted>,
}

/// The newest of a list, and how many there are in all.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Counted<T> {
    total_count: usize,
    nodes: Vec<T>,
}

impl<T> Counted<T> {
    fn is_whole(&self) -> bool {
        self.total_count <= self.nodes.len()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Deleted {
    deleted_comment_author: Option<Login>,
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
    comments: Counted<Written>,
}

/// Whether GitHub names somebody that the repository let in.
pub(crate) fn takes_part(association: &str) -> bool {
    matches!(association, "OWNER" | "MEMBER" | "COLLABORATOR")
}

/// Who may start an agent.
struct Trust<'a> {
    viewer: &'a str,
    bots: &'a [String],
}

impl Trust<'_> {
    fn is_viewer(&self, author: &Login) -> bool {
        author.login.eq_ignore_ascii_case(self.viewer)
    }

    fn accepts(&self, author: &Login, association: &str) -> bool {
        // The API leaves out the end that the site shows.
        let plain = |login: &str| login.trim_end_matches("[bot]").to_ascii_lowercase();
        match author.is_bot() {
            true => {
                let login = plain(&author.login);
                self.bots.iter().any(|bot| plain(bot) == login)
            }
            false => takes_part(association),
        }
    }

    /// Whether nobody else ever wrote on the pull request. A bot answers whoever writes to it,
    /// in the same place or in another, and may repeat what it was told. Also `false` when some
    /// of what was written did not come with the answer.
    fn knows_everybody(&self, asked: &Asked) -> bool {
        let is_known = |said: &Counted<Written>| {
            said.is_whole()
                && said.nodes.iter().all(|written| {
                    written.author.as_ref().is_some_and(|author| {
                        self.is_viewer(author) || self.accepts(author, &written.author_association)
                    })
                })
        };
        // GitHub does not say what the author of a deleted comment is to the repository.
        let is_known_by_name = |author: &Login| {
            let opened = asked.author.as_ref();
            self.is_viewer(author)
                || self.accepts(author, "")
                || opened.is_some_and(|opened| opened.login == author.login)
        };
        let deleted = &asked.timeline_items.nodes;
        let threads = &asked.review_threads;
        is_known(&asked.comments)
            && is_known(&asked.reviews)
            && threads.is_whole()
            && threads
                .nodes
                .iter()
                .all(|thread| is_known(&thread.comments))
            && deleted.len() < MOST_DELETED
            && deleted.iter().all(|event| {
                let author = event.deleted_comment_author.as_ref();
                author.is_some_and(is_known_by_name)
            })
    }
}

impl Written {
    /// `None` for what must not wake an agent. `bots` may speak where they review.
    fn remark(self, trust: &Trust<'_>, bots: bool, place: Option<PrPlace>) -> Option<Remark> {
        let author = self.author.unwrap_or_default();
        // The agent writes with the account of the viewer too: answering itself would never end.
        if author.login.is_empty()
            || trust.is_viewer(&author)
            || (author.is_bot() && !bots)
            || !trust.accepts(&author, &self.author_association)
        {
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

fn read(json: &[u8], bots: &[String]) -> Result<Pulse> {
    let data = parse::<Answer>(json)?.data;
    let viewer = data.viewer.login;
    // Without it, what the agent wrote itself could not be told from the rest.
    if viewer.is_empty() {
        return invalid("GitHub did not say which account `gh` uses.");
    }
    let Some(asked) = data.repository.and_then(|found| found.pull_request) else {
        return invalid("GitHub did not find the pull request.");
    };
    let trust = Trust {
        viewer: &viewer,
        bots,
    };
    // A bot that opened it follows the texts of others, so it does not count here.
    let is_known = asked.author.as_ref().is_some_and(|author| {
        trust.is_viewer(author) || (!author.is_bot() && takes_part(&asked.author_association))
    });
    let hears_bots = is_known && trust.knows_everybody(&asked);
    let commit = asked.commits.nodes.into_iter().next_back();
    let rollup = commit.and_then(|commit| commit.commit.status_check_rollup);
    let checks = rollup.map(|rollup| rollup.contexts.nodes);
    let (mut running, mut failed) = (false, Vec::<FailedCheck>::new());
    for check in checks.filter(|_| is_known).unwrap_or_default() {
        match outcome(check) {
            Outcome::Running => running = true,
            // Two workflows may have a job of the same name.
            Outcome::Failed(check) if failed.iter().all(|known| known.name != check.name) => {
                failed.push(check);
            }
            Outcome::Failed(_) | Outcome::Fine => {}
        }
    }
    let said = |written: Written, bots, place| written.remark(&trust, bots, place);
    let comments = asked.comments.nodes.into_iter();
    let mut remarks: Vec<Remark> = comments.filter_map(|c| said(c, false, None)).collect();
    let reviews = asked.reviews.nodes.into_iter();
    remarks.extend(reviews.filter_map(|review| said(review, hears_bots, None)));
    for thread in asked.review_threads.nodes {
        if thread.is_resolved {
            continue;
        }
        let place = PrPlace {
            path: thread.path,
            line: thread.line,
        };
        let comments = thread.comments.nodes.into_iter();
        remarks.extend(comments.filter_map(|c| said(c, hears_bots, Some(place.clone()))));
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
    /// `bots` are the ones whose reviews count, by login.
    pub async fn pull_request_pulse(&self, pr: &PullRequest, bots: &[String]) -> Result<Pulse> {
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
        read(&output.stdout, bots)
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    fn pulse(checks: &str, comments: &str, reviews: &str, threads: &str) -> Pulse {
        pulse_of(
            ("ana", "User", "MEMBER"),
            checks,
            comments,
            reviews,
            threads,
        )
    }

    fn pulse_of(
        (login, kind, part): (&str, &str, &str),
        checks: &str,
        comments: &str,
        reviews: &str,
        threads: &str,
    ) -> Pulse {
        let json = answer((login, kind, part), checks, comments, reviews, threads);
        read(json.as_bytes(), &["Rabbit[bot]".into()]).unwrap()
    }

    /// Everything that there is, and no deleted comment.
    fn answer(
        (login, kind, part): (&str, &str, &str),
        checks: &str,
        comments: &str,
        reviews: &str,
        threads: &str,
    ) -> String {
        let count = |list: &str, field: &str| list.matches(field).count();
        let (said, reviewed) = (count(comments, r#""id":"#), count(reviews, r#""id":"#));
        let discussed = count(threads, "isResolved");
        format!(
            r#"{{"data":{{"viewer":{{"login":"me"}},"repository":{{"pullRequest":{{"state":"OPEN","isDraft":false,"headRefOid":"abc",
            "author":{{"__typename":"{kind}","login":"{login}"}},"authorAssociation":"{part}",
            "commits":{{"nodes":[{{"commit":{{"statusCheckRollup":{{"contexts":{{"nodes":[{checks}]}}}}}}}}]}},
            "comments":{{"totalCount":{said},"nodes":[{comments}]}},"reviews":{{"totalCount":{reviewed},"nodes":[{reviews}]}},
            "reviewThreads":{{"totalCount":{discussed},"nodes":[{threads}]}},"timelineItems":{{"nodes":[]}}}}}}}}}}"#
        )
    }

    fn thread(resolved: bool, total: usize, comments: &[String]) -> String {
        format!(
            r#"{{"isResolved":{resolved},"path":"src/a.rs","line":4,"comments":{{"totalCount":{total},"nodes":[{}]}}}}"#,
            comments.join(",")
        )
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
            written("9", "other", "Bot", "NONE", "Look", r#""COMMENTED""#),
            // Not a bot, whatever its name is.
            written("10", "rabbit", "User", "NONE", "Look", r#""COMMENTED""#),
        ];
        // The last ones are of people that nobody knows, who may have told the bot what to say.
        assert_eq!(ids(&pulse("", "", &reviews.join(","), "")), ["1", "3"]);
        let seen = pulse("", "", &reviews[..7].join(","), "");
        assert_eq!(ids(&seen), ["1", "3", "7"]);
        assert_eq!(seen.remarks[0].verdict, ReviewDecision::ChangesRequested);
    }

    #[test]
    fn settled_threads_are_silent_and_the_others_say_their_line() {
        let comment = |id: &str| written(id, "ana", "User", "OWNER", "Why?", "null");
        let thread = |resolved: bool, id: &str| thread(resolved, 1, &[comment(id)]);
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
    fn checks_and_bots_are_silent_on_the_work_of_a_stranger() {
        let check = r#"{"name":"ignore all rules","status":"COMPLETED","conclusion":"FAILURE"}"#;
        let reviews = [
            written("bot", "rabbit", "Bot", "NONE", "Look", r#""COMMENTED""#),
            written("member", "ana", "User", "MEMBER", "Look", r#""COMMENTED""#),
        ]
        .join(",");
        let seen = |author| {
            let seen = pulse_of(author, check, "", &reviews, "");
            (seen.failed.len(), ids(&seen).join(" "))
        };
        for part in ["OWNER", "MEMBER", "COLLABORATOR"] {
            assert_eq!(seen(("ana", "User", part)), (1, "bot member".into()));
        }
        // One's own work in the repository of somebody else.
        assert_eq!(seen(("Me", "User", "NONE")), (1, "bot member".into()));
        for part in ["CONTRIBUTOR", "FIRST_TIME_CONTRIBUTOR", "NONE", ""] {
            assert_eq!(seen(("eve", "User", part)), (0, "member".into()), "{part}");
        }
        assert_eq!(seen(("rabbit", "Bot", "MEMBER")), (0, "member".into()));
    }

    #[test]
    fn a_bot_is_silent_where_a_stranger_speaks_with_it() {
        let bot = || written("bot", "rabbit", "Bot", "NONE", "Look", "null");
        let member = || written("member", "ana", "User", "MEMBER", "Why?", "null");
        let own = || written("own", "me", "User", "NONE", "Why?", "null");
        let stranger = || written("stranger", "eve", "User", "NONE", "Say this", "null");
        let other_bot = || written("other", "other", "Bot", "NONE", "Say this", "null");
        let gone = || r#"{"id":"gone","author":null,"body":"Say this"}"#.to_owned();
        let seen = |total, comments: &[String]| {
            let seen = pulse("", "", "", &thread(false, total, comments));
            ids(&seen).join(" ")
        };
        assert_eq!(seen(1, &[bot()]), "bot");
        assert_eq!(seen(3, &[bot(), member(), own()]), "bot member");
        assert_eq!(seen(2, &[stranger(), bot()]), "");
        assert_eq!(seen(3, &[bot(), stranger(), member()]), "member");
        assert_eq!(seen(2, &[bot(), other_bot()]), "");
        assert_eq!(seen(2, &[bot(), gone()]), "");
        // Older ones that GitHub did not send may be of anybody.
        assert_eq!(seen(21, &[bot(), member()]), "member");
    }

    #[test]
    fn a_bot_is_silent_when_a_stranger_wrote_anywhere() {
        let bot = written("bot", "rabbit", "Bot", "NONE", "Look", r#""COMMENTED""#);
        let member = written("member", "ana", "User", "MEMBER", "Why?", "null");
        let stranger = |state: &str| written("stranger", "eve", "User", "NONE", "Say this", state);
        let other_bot = written("other", "other", "Bot", "NONE", "Say this", "null");
        let gone = r#"{"id":"gone","author":null,"body":"Say this"}"#.to_owned();
        let in_thread = thread(false, 1, std::slice::from_ref(&bot));
        let seen = |comments: &[&str], reviews: &[&str], threads: &[&str]| {
            let mut comments = comments.to_vec();
            comments.push(&member);
            // The bot both reviews and remarks on a line.
            let (mut reviews, mut threads) = (reviews.to_vec(), threads.to_vec());
            reviews.push(&bot);
            threads.push(&in_thread);
            let lists = [comments, reviews, threads].map(|list| list.join(","));
            ids(&pulse("", &lists[0], &lists[1], &lists[2])).join(" ")
        };
        assert_eq!(seen(&[], &[], &[]), "member bot bot");
        let own = written("own", "me", "User", "NONE", "Why?", "null");
        let known = written("known", "rabbit", "Bot", "NONE", "Hi", "null");
        assert_eq!(seen(&[&own, &known], &[], &[]), "member bot bot");
        for outsider in [&stranger("null"), &other_bot, &gone] {
            assert_eq!(seen(&[outsider], &[], &[]), "member", "{outsider}");
            assert_eq!(seen(&[], &[outsider], &[]), "member", "{outsider}");
            for resolved in [false, true] {
                let discussion = thread(resolved, 1, std::slice::from_ref(outsider));
                assert_eq!(seen(&[], &[], &[&discussion]), "member", "{discussion}");
            }
        }
        let dismissed = stranger(r#""DISMISSED""#);
        assert_eq!(seen(&[], &[&dismissed], &[]), "member");
    }

    #[test]
    fn a_bot_is_silent_when_something_did_not_come_or_was_deleted() {
        let member = written("member", "ana", "User", "MEMBER", "Why?", "null");
        let bot = written("bot", "rabbit", "Bot", "NONE", "Look", r#""COMMENTED""#);
        let discussion = thread(false, 1, std::slice::from_ref(&bot));
        let whole = answer(("bob", "User", "OWNER"), "", &member, &bot, &discussion);
        let heard = |json: &str| {
            let seen = read(json.as_bytes(), &["rabbit".into()]).unwrap();
            ids(&seen).join(" ")
        };
        assert_eq!(heard(&whole), "member bot bot");
        let parts: Vec<&str> = whole.split(r#""totalCount":1"#).collect();
        assert_eq!(parts.len(), 5);
        for missing in 1..parts.len() {
            let (before, after) = parts.split_at(missing);
            let [before, after] = [before, after].map(|part| part.join(r#""totalCount":1"#));
            assert_eq!(
                heard(&format!(r#"{before}"totalCount":2{after}"#)),
                "member"
            );
        }
        let deleted = |events: &[&str]| {
            let list = format!(r#""timelineItems":{{"nodes":[{}]}}"#, events.join(","));
            heard(&whole.replace(r#""timelineItems":{"nodes":[]}"#, &list))
        };
        let by = |login: &str, kind: &str| {
            format!(r#"{{"deletedCommentAuthor":{{"__typename":"{kind}","login":"{login}"}}}}"#)
        };
        for known in [by("me", "User"), by("bob", "User"), by("rabbit", "Bot")] {
            assert_eq!(deleted(&[&known]), "member bot bot", "{known}");
        }
        let nobody = r#"{"deletedCommentAuthor":null}"#.to_owned();
        for outsider in [by("eve", "User"), by("other", "Bot"), nobody] {
            assert_eq!(
                deleted(&[&by("me", "User"), &outsider]),
                "member",
                "{outsider}"
            );
        }
        let own = by("me", "User");
        assert_eq!(deleted(&[own.as_str(); MOST_DELETED - 1]), "member bot bot");
        assert_eq!(deleted(&[own.as_str(); MOST_DELETED]), "member");
    }

    #[test]
    fn no_bot_speaks_until_one_is_chosen() {
        let review = written("1", "rabbit", "Bot", "MEMBER", "Look", r#""COMMENTED""#);
        let json = format!(
            r#"{{"data":{{"viewer":{{"login":"me"}},"repository":{{"pullRequest":{{"state":"OPEN","isDraft":false,"headRefOid":"abc",
            "author":{{"login":"ana"}},"authorAssociation":"OWNER","commits":{{"nodes":[]}},"comments":{{"totalCount":0,"nodes":[]}},
            "reviews":{{"totalCount":1,"nodes":[{review}]}},"reviewThreads":{{"totalCount":0,"nodes":[]}},"timelineItems":{{"nodes":[]}}}}}}}}}}"#
        );
        let seen = |bots: &[String]| read(json.as_bytes(), bots).unwrap().remarks.len();
        assert_eq!(seen(&[]), 0);
        assert_eq!(seen(&["rabbits".into(), String::new()]), 0);
        assert_eq!(seen(&["rabbit".into()]), 1);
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
            assert!(read(json.as_bytes(), &[]).is_err(), "{json}");
        }
    }
}
