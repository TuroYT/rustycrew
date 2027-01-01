//! Pull requests in detail and in lists, through `gh`.

use crate::conversation::{Comment, Conversation};
use crate::exec::{Run, failure};
use crate::github::{explain, explain_missing, host_of, read_view};
use crate::text::cut;
use crate::{GitError, Repo, Result};
use rustycrew_proto::*;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

const DETAIL_FIELDS: &str = "number,url,title,state,isDraft,baseRefName,headRefName,statusCheckRollup,author,body,mergeable,reviewDecision,reviewRequests,latestReviews,labels,comments,additions,deletions,changedFiles,headRefOid,isCrossRepository";
const LIST_FIELDS: &str =
    "number,title,state,url,headRefName,author,updatedAt,isDraft,isCrossRepository";
const BRANCH_FIELDS: &str = "number,headRefName,isDraft";

/// Longest body of a pull request kept, in bytes.
const MAX_BODY: usize = 20_000;
const MAX_COMMENTS: usize = 30;
/// Most pull requests a search returns.
pub const MAX_SEARCH: u32 = 50;
const DEFAULT_SEARCH: u32 = 20;
/// A branch list must not wait for GitHub.
const QUICK_LIST: Duration = Duration::from_secs(8);
const SEARCH_TIME: Duration = Duration::from_secs(20);
/// How long the open pull requests of a repository are reused for a branch list.
const OPEN_KEPT: Duration = Duration::from_secs(60);
/// How long the pull request of a branch is shown in the status without asking `gh` again.
const STATUS_KEPT: Duration = Duration::from_secs(10 * 60);
const MAX_REMEMBERED: usize = 256;

type Remembered = HashMap<(PathBuf, String), (Instant, Option<PullRequest>)>;
type Open = HashMap<PathBuf, (Instant, Vec<(String, BranchPr)>)>;

static REMEMBERED: LazyLock<Mutex<Remembered>> = LazyLock::new(Mutex::default);
static OPEN: LazyLock<Mutex<Open>> = LazyLock::new(Mutex::default);

#[derive(Deserialize, Default)]
pub(crate) struct Login {
    #[serde(default)]
    pub login: String,
    #[serde(default, rename = "__typename")]
    kind: String,
}

impl Login {
    pub fn is_bot(&self) -> bool {
        self.kind == "Bot" || self.login.ends_with("[bot]")
    }
}

#[derive(Deserialize)]
struct Requested {
    login: Option<String>,
    name: Option<String>,
}

#[derive(Deserialize)]
struct Review {
    author: Option<Login>,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

/// A check run or an older commit status.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    name: Option<String>,
    context: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
    started_at: Option<String>,
    completed_at: Option<String>,
    details_url: Option<String>,
    target_url: Option<String>,
}

/// What `gh pr view` says beyond [`PullRequest`].
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Extra {
    author: Option<Login>,
    body: Option<String>,
    mergeable: Option<String>,
    review_decision: Option<String>,
    review_requests: Option<Vec<Requested>>,
    latest_reviews: Option<Vec<Review>>,
    labels: Option<Vec<Label>>,
    comments: Option<Vec<Comment>>,
    status_check_rollup: Option<Vec<Item>>,
    additions: u32,
    deletions: u32,
    changed_files: u32,
    head_ref_oid: String,
    is_cross_repository: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    head_ref_name: String,
    author: Option<Login>,
    updated_at: Option<String>,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    is_cross_repository: bool,
}

impl Repo {
    /// The pull request of the current branch, or the one with this number, in full.
    pub async fn pull_request_detail(&self, number: Option<u64>) -> Result<Option<PrDetail>> {
        let mut run = self.gh().arg("pr").arg("view");
        match number {
            Some(number) => run = run.arg(number.to_string()),
            None if self.current_branch().await?.is_none() => return Ok(None),
            None => {}
        }
        if self.remotes().await?.is_empty() {
            return Ok(None);
        }
        let run = run.args(["--json", DETAIL_FIELDS]);
        let command = run.describe();
        let output = run.output().await.map_err(explain_missing)?;
        if output.ok() {
            let mut detail = read_detail(&output.stdout)?;
            match self.conversation(&detail.pr).await {
                Ok(told) => {
                    detail.comments = told.comments;
                    detail.truncated |= told.truncated;
                    detail.merge_methods = told.merge_methods;
                    detail.own = told.own;
                    detail.outside = told.outside;
                }
                // The comments `gh` gave are still worth showing.
                Err(error) => detail.reviews_error = Some(error.to_string()),
            }
            return Ok(Some(detail));
        }
        if is_missing(&output.stderr) {
            return Ok(None);
        }
        Err(explain(output.code, failure(command, &output)))
    }

    /// Open pull requests when `query` is empty. A number finds that pull request, anything
    /// else is looked for in the titles of all of them, newest first.
    pub async fn pull_requests_search(&self, query: &str, limit: u32) -> Result<Vec<PrSummary>> {
        let limit = match limit {
            0 => DEFAULT_SEARCH,
            limit => limit.min(MAX_SEARCH),
        };
        if self.remotes().await?.is_empty() {
            return Ok(Vec::new());
        }
        let query = query.trim();
        let number = query.strip_prefix('#').unwrap_or(query);
        if !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()) {
            let run = self
                .gh()
                .args(["pr", "view", number, "--json", LIST_FIELDS]);
            return self.read_listed(run, true).await;
        }
        let mut run = self
            .gh()
            .args(["pr", "list", "--json", LIST_FIELDS])
            .arg(format!("--limit={limit}"));
        run = if query.is_empty() {
            run.arg("--state=open")
        } else {
            // `=` keeps text starting with a dash from being read as an option.
            run.arg("--state=all")
                .arg(format!("--search={query} in:title"))
        };
        self.read_listed(run, false).await
    }

    async fn read_listed(&self, run: Run, single: bool) -> Result<Vec<PrSummary>> {
        let run = run.timeout(SEARCH_TIME);
        let command = run.describe();
        let output = run.output().await.map_err(explain_missing)?;
        if !output.ok() {
            if is_missing(&output.stderr) {
                return Ok(Vec::new());
            }
            return Err(explain(output.code, failure(command, &output)));
        }
        let listed: Vec<Listed> = if single {
            vec![parse(&output.stdout)?]
        } else {
            parse(&output.stdout)?
        };
        Ok(listed.into_iter().map(summary).collect())
    }

    /// Open pull requests by their head branch, for a branch list. Never fails and never waits
    /// long: without `gh`, a login or a GitHub remote the list just has no pull requests.
    pub(crate) async fn open_pull_requests(&self) -> Vec<(String, BranchPr)> {
        let key = self.top.clone();
        let known = OPEN
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .filter(|(at, _)| at.elapsed() < OPEN_KEPT)
            .map(|(_, open)| open.clone());
        if let Some(open) = known {
            return open;
        }
        let open = self.fetch_open_pull_requests().await.unwrap_or_default();
        let mut cache = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.len() >= MAX_REMEMBERED {
            cache.clear();
        }
        cache.insert(key, (Instant::now(), open.clone()));
        open
    }

    async fn fetch_open_pull_requests(&self) -> Result<Vec<(String, BranchPr)>> {
        if self.remotes().await?.is_empty() {
            return Ok(Vec::new());
        }
        let run = self
            .gh()
            .args(["pr", "list", "--state=open", "--limit=100"])
            .args(["--json", BRANCH_FIELDS])
            .timeout(QUICK_LIST);
        let output = run.output().await.map_err(explain_missing)?;
        if !output.ok() {
            return Ok(Vec::new());
        }
        let listed: Vec<Listed> = parse(&output.stdout)?;
        Ok(listed
            .into_iter()
            .map(|pr| {
                let state = if pr.is_draft {
                    PrState::Draft
                } else {
                    PrState::Open
                };
                (
                    pr.head_ref_name,
                    BranchPr {
                        number: pr.number,
                        state,
                    },
                )
            })
            .collect())
    }

    /// What `gh` last said about the branch, for the status that must not wait for GitHub.
    pub(crate) fn remembered_pull_request(&self, branch: &str) -> Option<PullRequest> {
        let cache = REMEMBERED.lock().unwrap_or_else(PoisonError::into_inner);
        let (at, pr) = cache.get(&(self.top.clone(), branch.to_owned()))?;
        (at.elapsed() < STATUS_KEPT).then(|| pr.clone()).flatten()
    }

    pub(crate) fn remember_pull_request(&self, branch: &str, pr: Option<&PullRequest>) {
        let mut cache = REMEMBERED.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.len() >= MAX_REMEMBERED {
            cache.clear();
        }
        cache.insert(
            (self.top.clone(), branch.to_owned()),
            (Instant::now(), pr.cloned()),
        );
    }

    /// Which kind of server the branch goes to.
    pub(crate) async fn hosting(
        &self,
        branch: &str,
        remotes: &[String],
        can_open_pr: bool,
    ) -> Result<GitHost> {
        if can_open_pr {
            return Ok(GitHost::GitHub);
        }
        let Some(remote) = self.push_remote(branch).await? else {
            return Ok(GitHost::Other);
        };
        let url = if remotes.contains(&remote) {
            self.git()
                .args(["remote", "get-url", "--push", "--", &remote])
                .line()
                .await?
        } else {
            remote
        };
        Ok(host_of(&url).map_or(GitHost::Other, |(host, _)| classify_host(&host)))
    }
}

pub(crate) fn is_missing(stderr: &str) -> bool {
    [
        "no pull requests found",
        "no git remotes found",
        "none of the git remotes",
        "Could not resolve to a PullRequest",
    ]
    .iter()
    .any(|sign| stderr.contains(sign))
}

pub(crate) fn parse<T: serde::de::DeserializeOwned>(json: &[u8]) -> Result<T> {
    serde_json::from_slice(json)
        .map_err(|error| GitError::Invalid(format!("Unexpected answer from `gh`: {error}")))
}

fn classify_host(host: &str) -> GitHost {
    let host = host.to_ascii_lowercase();
    if host == "github.com" || host.ends_with(".github.com") {
        GitHost::GitHub
    } else if host == "gitlab.com" || host.starts_with("gitlab.") || host.contains(".gitlab.") {
        GitHost::GitLab
    } else {
        GitHost::Other
    }
}

fn summary(pr: Listed) -> PrSummary {
    PrSummary {
        number: pr.number,
        title: pr.title,
        state: state_of(&pr.state, pr.is_draft),
        url: pr.url,
        head: pr.head_ref_name,
        author: pr.author.map(|author| author.login).unwrap_or_default(),
        updated_at: pr.updated_at.as_deref().and_then(parse_time),
        from_fork: pr.is_cross_repository,
    }
}

pub(crate) fn state_of(state: &str, draft: bool) -> PrState {
    match state {
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        _ if draft => PrState::Draft,
        _ => PrState::Open,
    }
}

fn read_detail(json: &[u8]) -> Result<PrDetail> {
    let pr = read_view(json)?;
    let extra: Extra = parse(json)?;
    let body = extra.body.unwrap_or_default();
    let mut told = Conversation::default();
    let written = extra.comments.unwrap_or_default();
    let older = written.len().saturating_sub(MAX_COMMENTS);
    let newest = written.into_iter().skip(older);
    let comments = newest.map(|comment| told.comment(comment)).collect();
    let mut reviewers: Vec<String> = Vec::new();
    let requested = extra
        .review_requests
        .unwrap_or_default()
        .into_iter()
        .filter_map(|request| request.login.or(request.name));
    let reviewed = extra
        .latest_reviews
        .unwrap_or_default()
        .into_iter()
        .filter_map(|review| review.author.map(|author| author.login));
    for name in requested.chain(reviewed).filter(|name| !name.is_empty()) {
        if !reviewers.contains(&name) {
            reviewers.push(name);
        }
    }
    Ok(PrDetail {
        pr,
        author: extra.author.map(|author| author.login).unwrap_or_default(),
        body: cut(&body, MAX_BODY).to_owned(),
        mergeable: match extra.mergeable.as_deref() {
            Some("MERGEABLE") => Mergeable::Mergeable,
            Some("CONFLICTING") => Mergeable::Conflicting,
            _ => Mergeable::Unknown,
        },
        review: match extra.review_decision.as_deref() {
            Some("APPROVED") => ReviewDecision::Approved,
            Some("CHANGES_REQUESTED") => ReviewDecision::ChangesRequested,
            Some("REVIEW_REQUIRED") => ReviewDecision::ReviewRequired,
            _ => ReviewDecision::None,
        },
        reviewers,
        labels: extra
            .labels
            .unwrap_or_default()
            .into_iter()
            .map(|label| label.name)
            .collect(),
        checks: extra
            .status_check_rollup
            .unwrap_or_default()
            .into_iter()
            .filter_map(check)
            .collect(),
        comments,
        reviews_error: None,
        files: extra.changed_files,
        additions: extra.additions,
        deletions: extra.deletions,
        truncated: told.truncated || older > 0 || body.len() > MAX_BODY,
        head_sha: extra.head_ref_oid,
        merge_methods: Vec::new(),
        own: false,
        outside: false,
        from_fork: extra.is_cross_repository,
    })
}

fn check(item: Item) -> Option<PrCheck> {
    let name = item.name.or(item.context).filter(|name| !name.is_empty())?;
    let result = item
        .conclusion
        .as_deref()
        .filter(|conclusion| !conclusion.is_empty())
        .or(item.state.as_deref());
    let running = item
        .status
        .as_deref()
        .is_some_and(|status| status != "COMPLETED");
    let status = match (running, item.status.as_deref(), result) {
        (true, Some("IN_PROGRESS"), _) => CheckStatus::Running,
        (true, ..) => CheckStatus::Queued,
        (false, _, Some("SUCCESS")) => CheckStatus::Passed,
        (false, _, Some("NEUTRAL" | "SKIPPED")) => CheckStatus::Skipped,
        (false, _, Some("CANCELLED")) => CheckStatus::Cancelled,
        (false, _, Some("PENDING" | "EXPECTED")) | (false, _, None) => CheckStatus::Running,
        (false, _, Some(_)) => CheckStatus::Failed,
    };
    let parse = |time: Option<String>| time.as_deref().and_then(parse_time);
    Some(PrCheck {
        name,
        status,
        started_at: parse(item.started_at),
        completed_at: parse(item.completed_at),
        url: item
            .details_url
            .or(item.target_url)
            .filter(|url| !url.is_empty()),
    })
}

/// `2026-12-24T10:30:00Z` as milliseconds since the epoch. `None` for anything else, and
/// for the year-1 date GitHub sends for something that never started.
pub(crate) fn parse_time(text: &str) -> Option<Millis> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let mut date = date.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (date.next()??, date.next()??, date.next()??);
    let mut time = time.splitn(3, ':').map(|part| part.parse::<i64>().ok());
    let (hour, minute, second) = (time.next()??, time.next()??, time.next()??);
    let valid = (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day)
        && (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && (0..61).contains(&second);
    valid.then(|| {
        let days = days_from_civil(year, month, day);
        ((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000
    })
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a date of the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn times_are_read_in_utc() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("1970-01-02T00:00:01Z"), Some(86_401_000));
        assert_eq!(parse_time("2024-02-29T12:00:00Z"), Some(1_709_208_000_000));
        assert_eq!(parse_time("2026-12-24T10:30:15Z"), Some(1_798_108_215_000));
    }

    #[test]
    fn times_that_mean_nothing_are_refused() {
        for text in [
            "",
            "0001-01-01T00:00:00Z",
            "2026-12-24T10:30:15",
            "2026-12-24 10:30:15Z",
            "2026-13-01T00:00:00Z",
            "2023-02-29T00:00:00Z",
            "2026-12-24T24:00:00Z",
            "2026-12-24T10:60:00Z",
            "2026-12-24T10:30Z",
            "é026-12-24T10:30:15Z",
        ] {
            assert_eq!(parse_time(text), None, "{text:?}");
        }
    }

    #[test]
    fn hosts_are_told_apart() {
        for (host, expected) in [
            ("github.com", GitHost::GitHub),
            ("GitHub.com", GitHost::GitHub),
            ("octo.github.com", GitHost::GitHub),
            ("gitlab.com", GitHost::GitLab),
            ("gitlab.example.org", GitHost::GitLab),
            ("code.gitlab.example.org", GitHost::GitLab),
            ("notgithub.com", GitHost::Other),
            ("git.example.org", GitHost::Other),
            ("", GitHost::Other),
        ] {
            assert_eq!(classify_host(host), expected, "{host}");
        }
    }

    fn item(json: &str) -> Option<PrCheck> {
        check(serde_json::from_str(json).unwrap())
    }

    #[test]
    fn checks_take_the_status_of_their_kind() {
        let status = |json: &str| item(json).map(|check| check.status);
        let run = |status: &str, conclusion: &str| {
            format!(r#"{{"name":"build","status":"{status}","conclusion":"{conclusion}"}}"#)
        };
        assert_eq!(status(&run("QUEUED", "")), Some(CheckStatus::Queued));
        assert_eq!(status(&run("WAITING", "")), Some(CheckStatus::Queued));
        assert_eq!(status(&run("IN_PROGRESS", "")), Some(CheckStatus::Running));
        assert_eq!(
            status(&run("COMPLETED", "SUCCESS")),
            Some(CheckStatus::Passed)
        );
        assert_eq!(
            status(&run("COMPLETED", "SKIPPED")),
            Some(CheckStatus::Skipped)
        );
        assert_eq!(
            status(&run("COMPLETED", "NEUTRAL")),
            Some(CheckStatus::Skipped)
        );
        assert_eq!(
            status(&run("COMPLETED", "CANCELLED")),
            Some(CheckStatus::Cancelled)
        );
        assert_eq!(
            status(&run("COMPLETED", "TIMED_OUT")),
            Some(CheckStatus::Failed)
        );
        assert_eq!(
            status(&run("COMPLETED", "FAILURE")),
            Some(CheckStatus::Failed)
        );
        assert_eq!(
            status(r#"{"context":"ci","state":"PENDING"}"#),
            Some(CheckStatus::Running)
        );
        assert_eq!(
            status(r#"{"context":"ci","state":"SUCCESS"}"#),
            Some(CheckStatus::Passed)
        );
        assert_eq!(
            status(r#"{"context":"ci","state":"ERROR"}"#),
            Some(CheckStatus::Failed)
        );
        // Nothing tells what it is called.
        assert_eq!(status(r#"{"state":"SUCCESS"}"#), None);
        assert_eq!(status(r#"{"name":"","state":"SUCCESS"}"#), None);
    }

    #[test]
    fn a_check_keeps_its_times_and_link() {
        let check = item(
            r#"{"name":"build","status":"COMPLETED","conclusion":"SUCCESS",
            "startedAt":"2026-12-24T10:00:00Z","completedAt":"2026-12-24T10:01:30Z",
            "detailsUrl":"https://ci/run/1"}"#,
        )
        .unwrap();
        assert_eq!(check.duration_ms(), Some(90_000));
        assert_eq!(check.url.as_deref(), Some("https://ci/run/1"));
        let old = item(r#"{"context":"ci","state":"SUCCESS","targetUrl":"","startedAt":"0001-01-01T00:00:00Z"}"#)
            .unwrap();
        assert_eq!((old.started_at, old.url), (None, None));
    }

    const VIEW: &str = r#"{"number":7,"url":"https://github.com/a/b/pull/7","title":"T","state":"OPEN",
        "isDraft":false,"baseRefName":"main","headRefName":"feat","statusCheckRollup":[
        {"name":"build","status":"COMPLETED","conclusion":"SUCCESS"}],
        "author":{"login":"ana"},"body":"Body é","mergeable":"CONFLICTING",
        "reviewDecision":"CHANGES_REQUESTED",
        "reviewRequests":[{"__typename":"User","login":"bob"},{"__typename":"Team","name":"core"}],
        "latestReviews":[{"author":{"login":"bob"},"state":"COMMENTED"},{"author":{"login":"cy"}}],
        "labels":[{"name":"bug"}],
        "comments":[{"author":{"login":"cy"},"body":"Hi","createdAt":"2026-12-24T10:00:00Z","url":"u"}],
        "additions":10,"deletions":2,"changedFiles":3}"#;

    #[test]
    fn a_full_view_is_read() {
        let detail = read_detail(VIEW.as_bytes()).unwrap();
        assert_eq!(detail.pr.number, 7);
        assert_eq!(detail.pr.checks, CheckState::Passing);
        assert_eq!(
            (detail.author.as_str(), detail.body.as_str()),
            ("ana", "Body é")
        );
        assert_eq!(detail.mergeable, Mergeable::Conflicting);
        assert_eq!(detail.review, ReviewDecision::ChangesRequested);
        assert_eq!(detail.reviewers, ["bob", "core", "cy"]);
        assert_eq!(detail.labels, ["bug"]);
        assert_eq!(
            (detail.files, detail.additions, detail.deletions),
            (3, 10, 2)
        );
        assert_eq!(detail.comments.len(), 1);
        assert_eq!(detail.comments[0].created_at, 1_798_106_400_000);
        assert!(!detail.truncated);
    }

    #[test]
    fn a_bare_view_has_empty_details() {
        let json = r#"{"number":1,"url":"u","title":"t","state":"MERGED","baseRefName":"main",
            "headRefName":"x","statusCheckRollup":null,"author":null,"body":null,"comments":null,"labels":null}"#;
        let detail = read_detail(json.as_bytes()).unwrap();
        let bare = r#"{"number":1,"url":"u","title":"t","state":"MERGED","baseRefName":"main",
            "headRefName":"x"}"#;
        assert_eq!(read_detail(bare.as_bytes()).unwrap(), detail);
        assert_eq!(detail.pr.state, PrState::Merged);
        assert_eq!(detail.author, "");
        assert_eq!(detail.mergeable, Mergeable::Unknown);
        assert_eq!(detail.review, ReviewDecision::None);
        assert!(detail.checks.is_empty() && detail.comments.is_empty());
    }

    #[test]
    fn long_texts_are_cut_on_a_character_and_flagged() {
        let body = "é".repeat(MAX_BODY);
        let comments: Vec<String> = (0..MAX_COMMENTS + 5)
            .map(|n| format!(r#"{{"body":"c{n}","createdAt":"2026-12-24T10:00:00Z"}}"#))
            .collect();
        let json = format!(
            r#"{{"number":1,"url":"u","title":"t","state":"OPEN","baseRefName":"main","headRefName":"x",
            "body":"{body}","comments":[{}]}}"#,
            comments.join(",")
        );
        let detail = read_detail(json.as_bytes()).unwrap();
        assert!(detail.truncated);
        assert_eq!(detail.body.len(), MAX_BODY);
        assert_eq!(detail.comments.len(), MAX_COMMENTS);
        // The newest comments are kept.
        assert_eq!(detail.comments.last().map(|c| c.body.as_str()), Some("c34"));
    }

    #[test]
    fn a_body_exactly_at_the_limit_is_not_cut() {
        let json = format!(
            r#"{{"number":1,"url":"u","title":"t","state":"OPEN","baseRefName":"main","headRefName":"x","body":"{}"}}"#,
            "a".repeat(MAX_BODY)
        );
        let detail = read_detail(json.as_bytes()).unwrap();
        assert!(!detail.truncated);
        assert_eq!(detail.body.len(), MAX_BODY);
    }
}
