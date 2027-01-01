//! The conversation of a pull request: comments, reviews and review threads. `gh pr view`
//! says neither who is a bot nor which threads are resolved, so this asks the API.

use crate::exec::failure;
use crate::github::{explain, explain_missing};
use crate::pulls::{Login, parse, parse_time};
use crate::pulse::takes_part;
use crate::text::cut;
use crate::{Repo, Result, invalid};
use rustycrew_proto::*;
use serde::Deserialize;
use std::time::Duration;

const QUERY: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){\
viewerPermission viewerDefaultMergeMethod mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed \
pullRequest(number:$number){viewerDidAuthor authorAssociation \
comments(last:30){totalCount nodes{author{__typename login}body createdAt url}}\
reviews(last:30){totalCount nodes{author{__typename login}body state submittedAt url}}\
reviewThreads(last:50){totalCount nodes{isResolved path line comments(first:20){totalCount nodes{author{__typename login}body createdAt url}}}}}}}";
const TIME: Duration = Duration::from_secs(15);
/// Longest comment kept, in bytes.
pub(crate) const MAX_COMMENT: usize = 4_000;

#[derive(Deserialize)]
struct Answer {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    repository: Option<Repository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    pull_request: Option<Asked>,
    viewer_permission: Option<String>,
    viewer_default_merge_method: Option<String>,
    #[serde(default)]
    merge_commit_allowed: bool,
    #[serde(default)]
    squash_merge_allowed: bool,
    #[serde(default)]
    rebase_merge_allowed: bool,
}

impl Repository {
    /// Empty for an account that may only read. The one GitHub would offer comes first.
    fn merge_methods(&self) -> Vec<MergeMethod> {
        let permission = self.viewer_permission.as_deref();
        if !matches!(permission, Some("WRITE" | "MAINTAIN" | "ADMIN")) {
            return Vec::new();
        }
        let mut methods: Vec<MergeMethod> = [
            (self.merge_commit_allowed, MergeMethod::Merge),
            (self.squash_merge_allowed, MergeMethod::Squash),
            (self.rebase_merge_allowed, MergeMethod::Rebase),
        ]
        .into_iter()
        .filter_map(|(allowed, method)| allowed.then_some(method))
        .collect();
        let usual = match self.viewer_default_merge_method.as_deref() {
            Some("SQUASH") => MergeMethod::Squash,
            Some("REBASE") => MergeMethod::Rebase,
            _ => MergeMethod::Merge,
        };
        methods.sort_by_key(|method| *method != usual);
        methods
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Asked {
    #[serde(default)]
    viewer_did_author: bool,
    author_association: Option<String>,
    comments: List<Comment>,
    reviews: List<Review>,
    review_threads: List<Thread>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct List<T> {
    total_count: usize,
    nodes: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Comment {
    author: Option<Login>,
    body: Option<String>,
    created_at: Option<String>,
    url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Review {
    author: Option<Login>,
    body: Option<String>,
    state: String,
    submitted_at: Option<String>,
    url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    is_resolved: bool,
    path: String,
    line: Option<u32>,
    comments: List<Comment>,
}

/// Comments in no particular order, and whether some are missing or cut.
#[derive(Default)]
pub(crate) struct Conversation {
    pub comments: Vec<PrComment>,
    pub truncated: bool,
    pub merge_methods: Vec<MergeMethod>,
    pub own: bool,
    pub outside: bool,
}

impl Conversation {
    fn seen<T>(&mut self, list: List<T>) -> Vec<T> {
        self.truncated |= list.total_count > list.nodes.len();
        list.nodes
    }

    pub fn comment(&mut self, comment: Comment) -> PrComment {
        let body = comment.body.unwrap_or_default();
        self.truncated |= body.len() > MAX_COMMENT;
        let at = comment.created_at.as_deref().and_then(parse_time);
        let author = comment.author.unwrap_or_default();
        PrComment {
            bot: author.is_bot(),
            author: author.login,
            body: cut(&body, MAX_COMMENT).to_owned(),
            created_at: at.unwrap_or(0),
            url: comment.url,
            settled: false,
            verdict: ReviewDecision::None,
            place: None,
            replies: Vec::new(),
        }
    }

    /// `None` for a review that is only the envelope of its threads, or not sent yet.
    fn review(&mut self, review: Review) -> Option<PrComment> {
        let verdict = match review.state.as_str() {
            "APPROVED" => ReviewDecision::Approved,
            "CHANGES_REQUESTED" => ReviewDecision::ChangesRequested,
            _ => ReviewDecision::None,
        };
        let is_dismissed = review.state == "DISMISSED";
        let is_silent = review.body.as_deref().unwrap_or_default().trim().is_empty();
        if review.state == "PENDING"
            || (is_silent && !is_dismissed && verdict == ReviewDecision::None)
        {
            return None;
        }
        let comment = self.comment(Comment {
            author: review.author,
            body: review.body,
            created_at: review.submitted_at,
            url: review.url,
        });
        Some(PrComment {
            settled: is_dismissed,
            verdict,
            ..comment
        })
    }

    fn thread(&mut self, thread: Thread) -> Option<PrComment> {
        let comments = self.seen(thread.comments);
        let mut comments = comments.into_iter().map(|comment| self.comment(comment));
        let first = comments.next()?;
        Some(PrComment {
            settled: thread.is_resolved,
            place: Some(PrPlace {
                path: thread.path,
                line: thread.line,
            }),
            replies: comments.collect(),
            ..first
        })
    }
}

fn read(json: &[u8]) -> Result<Conversation> {
    let answer: Answer = parse(json)?;
    let mut repository = answer.data.repository;
    let asked = repository.as_mut().and_then(|it| it.pull_request.take());
    let (Some(repository), Some(asked)) = (repository, asked) else {
        return invalid("GitHub did not find the pull request.");
    };
    let mut told = Conversation {
        merge_methods: repository.merge_methods(),
        own: asked.viewer_did_author,
        outside: !asked.viewer_did_author
            && asked
                .author_association
                .as_deref()
                .is_some_and(|part| !takes_part(part)),
        ..Conversation::default()
    };
    let comments = told.seen(asked.comments);
    let mut all: Vec<PrComment> = comments.into_iter().map(|c| told.comment(c)).collect();
    let reviews = told.seen(asked.reviews);
    all.extend(reviews.into_iter().filter_map(|review| told.review(review)));
    let threads = told.seen(asked.review_threads);
    all.extend(threads.into_iter().filter_map(|thread| told.thread(thread)));
    told.comments = all;
    Ok(told)
}

/// Host, owner and name of `https://host/owner/name/pull/7`.
pub(crate) fn place_of(url: &str) -> Option<[&str; 3]> {
    let (path, _) = url.strip_prefix("https://")?.rsplit_once("/pull/")?;
    let mut parts = path.split('/');
    let place = [parts.next()?, parts.next()?, parts.next()?];
    let is_whole = parts.next().is_none() && place.iter().all(|part| !part.is_empty());
    is_whole.then_some(place)
}

impl Repo {
    pub(crate) async fn conversation(&self, pr: &PullRequest) -> Result<Conversation> {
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

    fn answer(comments: &str, reviews: &str, threads: &str) -> Conversation {
        let json = format!(
            r#"{{"data":{{"repository":{{"pullRequest":{{"comments":{comments},"reviews":{reviews},"reviewThreads":{threads}}}}}}}}}"#
        );
        read(json.as_bytes()).unwrap()
    }

    const NOTHING: &str = r#"{"totalCount":0,"nodes":[]}"#;

    #[test]
    fn bots_and_settled_conversations_are_marked() {
        let told = answer(
            r#"{"totalCount":2,"nodes":[
                {"author":{"__typename":"Bot","login":"ci"},"body":"Built","createdAt":"2026-12-24T10:00:00Z","url":"u"},
                {"author":null,"body":"Gone é","createdAt":"2026-12-24T10:00:00Z","url":"u"}]}"#,
            r#"{"totalCount":5,"nodes":[
                {"author":{"__typename":"User","login":"bob"},"body":"","state":"APPROVED","submittedAt":"2026-12-24T10:00:00Z","url":"u"},
                {"author":{"__typename":"User","login":"bob"},"body":" ","state":"COMMENTED","submittedAt":"2026-12-24T10:00:00Z","url":"u"},
                {"author":{"__typename":"User","login":"bob"},"body":"x","state":"PENDING","submittedAt":null,"url":"u"},
                {"author":{"__typename":"User","login":"cy"},"body":"","state":"DISMISSED","submittedAt":"2026-12-24T10:00:00Z","url":"u"},
                {"author":{"__typename":"User","login":"cy"},"body":"Look","state":"COMMENTED","submittedAt":"2026-12-24T10:00:00Z","url":"u"}]}"#,
            r#"{"totalCount":2,"nodes":[
                {"isResolved":true,"path":"src/a.rs","line":null,"comments":{"totalCount":2,"nodes":[
                    {"author":{"__typename":"User","login":"bob"},"body":"Why?","createdAt":"2026-12-24T10:00:00Z","url":"u"},
                    {"author":{"__typename":"User","login":"ana"},"body":"So.","createdAt":"2026-12-24T10:00:00Z","url":"u"}]}},
                {"isResolved":false,"path":"src/b.rs","line":4,"comments":{"totalCount":0,"nodes":[]}}]}"#,
        );
        let seen: Vec<_> = told
            .comments
            .iter()
            .map(|c| (c.author.as_str(), c.bot, c.settled, c.verdict))
            .collect();
        let none = ReviewDecision::None;
        assert_eq!(
            seen,
            [
                ("ci", true, false, none),
                ("", false, false, none),
                ("bob", false, false, ReviewDecision::Approved),
                ("cy", false, true, none),
                ("cy", false, false, none),
                ("bob", false, true, none),
            ]
        );
        assert!(!told.truncated);
        let thread = told.comments.last().unwrap();
        assert_eq!(thread.place.as_ref().unwrap().path, "src/a.rs");
        assert_eq!(thread.replies[0].body, "So.");
    }

    #[test]
    fn what_is_missing_or_cut_is_flagged() {
        assert!(!answer(NOTHING, NOTHING, NOTHING).truncated);
        assert!(answer(r#"{"totalCount":1,"nodes":[]}"#, NOTHING, NOTHING).truncated);
        let one = |body: &str| {
            let list = format!(
                r#"{{"totalCount":1,"nodes":[{{"author":null,"body":"{body}","createdAt":null,"url":null}}]}}"#
            );
            let told = answer(&list, NOTHING, NOTHING);
            (told.comments[0].body.len(), told.truncated)
        };
        assert_eq!(one(&"a".repeat(MAX_COMMENT)), (MAX_COMMENT, false));
        assert_eq!(one(&"a".repeat(MAX_COMMENT + 1)), (MAX_COMMENT, true));
        // The limit falls in the middle of an é.
        let split = format!("a{}", "é".repeat(MAX_COMMENT / 2));
        assert_eq!(one(&split), (MAX_COMMENT - 1, true));
    }

    #[test]
    fn the_ways_to_merge_are_those_the_account_may_use() {
        let methods = |fields: &str| {
            let json = format!(
                r#"{{"data":{{"repository":{{{fields}"pullRequest":{{"viewerDidAuthor":true,"comments":{NOTHING},"reviews":{NOTHING},"reviewThreads":{NOTHING}}}}}}}}}"#
            );
            let told = read(json.as_bytes()).unwrap();
            assert!(told.own);
            told.merge_methods
        };
        let all =
            r#""mergeCommitAllowed":true,"squashMergeAllowed":true,"rebaseMergeAllowed":true,"#;
        let (merge, squash, rebase) =
            (MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase);
        let usual = |permission: &str, method: &str| {
            methods(&format!(
                r#"{all}"viewerPermission":"{permission}","viewerDefaultMergeMethod":"{method}","#
            ))
        };
        assert_eq!(usual("WRITE", "SQUASH"), [squash, merge, rebase]);
        assert_eq!(usual("ADMIN", "MERGE"), [merge, squash, rebase]);
        assert_eq!(usual("READ", "MERGE"), []);
        assert_eq!(usual("TRIAGE", "MERGE"), []);
        // The usual way may not be one of those allowed.
        let only = r#""rebaseMergeAllowed":true,"viewerPermission":"MAINTAIN","viewerDefaultMergeMethod":"MERGE","#;
        assert_eq!(methods(only), [rebase]);
        assert_eq!(methods(""), [], "unknown");
    }

    #[test]
    fn the_work_of_a_stranger_is_marked() {
        let outside = |fields: &str| {
            let json = format!(
                r#"{{"data":{{"repository":{{"pullRequest":{{{fields}"comments":{NOTHING},"reviews":{NOTHING},"reviewThreads":{NOTHING}}}}}}}}}"#
            );
            read(json.as_bytes()).unwrap().outside
        };
        assert!(outside(r#""authorAssociation":"CONTRIBUTOR","#));
        assert!(!outside(r#""authorAssociation":"MEMBER","#));
        assert!(!outside(
            r#""viewerDidAuthor":true,"authorAssociation":"NONE","#
        ));
    }

    #[test]
    fn a_pull_request_nobody_finds_is_an_error() {
        for json in [
            r#"{"data":{"repository":null}}"#,
            r#"{"data":{"repository":{"pullRequest":null}}}"#,
            "{",
            "",
        ] {
            assert!(read(json.as_bytes()).is_err(), "{json}");
        }
    }

    #[test]
    fn the_repository_is_read_from_the_address() {
        assert_eq!(
            place_of("https://github.com/a/b/pull/7"),
            Some(["github.com", "a", "b"])
        );
        for bad in [
            "",
            "u",
            "https://h/a/pull/7",
            "https://h//b/pull/7",
            "https://h/a/b/c/pull/7",
            "http://h/a/b/pull/7",
        ] {
            assert_eq!(place_of(bad), None, "{bad}");
        }
    }
}
