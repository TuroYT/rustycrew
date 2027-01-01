//! Files, git and pull requests of the demo's projects.

use super::data::{DAY, HOUR, MINUTE};
use rustycrew_proto::rpc::PrText;
use rustycrew_proto::*;

const README: &str = "# Ledger

Reads bank statements and keeps the books.

- **CAMT.053** files of four banks
- one booking per entry, with its *origin*

| Bank | Format |
| --- | --- |
| Nordea | CAMT.053 |
| Kiwi 🥝 | CSV |

```sh
cargo run -- import statements/
```
";

const RATES: &str = "currency,rate,\"valid from\"
EUR,1.0000,2026-01-01
USD,1.1712,2026-01-01
\"CHF, new\",0.9345,2026-02-01
";

const AUTH: &str = r#"//! Who is asking.

use crate::store::{Session, Store};
use axum::http::{HeaderMap, header};
use sha2::{Digest, Sha256};

/// How long a session lasts without being used, in days.
const LASTS: u32 = 30;

/// Finds the device behind a request.
///
/// A browser sends a cookie, the command line a token.
pub async fn device(headers: &HeaderMap, app: &App) -> Option<Session> {
    let store = &app.store;

    // The cookie wins: a page may still hold an old token.
    let token = cookie(headers).or_else(|| bearer(headers))?;
    store.session(&hash(token)).await
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?;
    value.to_str().ok()?.strip_prefix("Bearer ")
}

fn hash(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Forgets the devices nobody used for a while.
pub async fn sweep(store: &Store) -> usize {
    let old = store.sessions_unused_for(LASTS).await;
    let count = old.len();
    for session in old {
        store.forget(&session).await;
    }
    count
}

/// Whether a device may change things.
pub fn can_write(session: &Session) -> bool {
    !session.read_only
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    let all = headers.get(header::COOKIE)?.to_str().ok()?;
    all.split("; ")
        .find_map(|pair| pair.strip_prefix("session="))
        .filter(|value| !value.is_empty())
}

/// Ends a session.
pub async fn log_out(session: &Session, store: &Store) {
    store.forget(session).await;
}
"#;

const AUTH_TEST: &str = r#"#[tokio::test]
async fn the_cookie_wins() {
    let headers = headers([("cookie", "session=été"), ("authorization", "Bearer old")]);
    assert_eq!(device(&headers).await.unwrap().name, "browser");
}
"#;

pub fn pull_request() -> PullRequest {
    PullRequest {
        number: 128,
        url: "https://github.com/ada/ledger/pull/128".into(),
        title: "Import CAMT.053 statements".into(),
        state: PrState::Open,
        checks: CheckState::Passing,
        base: "main".into(),
        head: "crew/review".into(),
    }
}

/// The branch of a thread, with the same files changed in each. A branch without a pull
/// request was never pushed.
pub fn git_status(thread: &Thread) -> GitStatus {
    let file = |path: &str, kind, untracked| FileStatus {
        path: path.into(),
        old_path: None,
        kind,
        untracked,
        conflicted: false,
    };
    let branch = thread.workspace.branch.clone();
    let is_default = branch.as_deref() == Some("main");
    let is_pushed = is_default || thread.pull_request.is_some();
    GitStatus {
        upstream: branch
            .as_ref()
            .filter(|_| is_pushed)
            .map(|branch| format!("origin/{branch}")),
        branch,
        ahead: 2,
        behind: 0,
        files: vec![
            file("src/auth.rs", ChangeKind::Modified, false),
            file("src/import/camt.rs", ChangeKind::Added, true),
            file("migrations/2024/01.sql", ChangeKind::Deleted, false),
        ],
        has_remote: true,
        can_open_pr: true,
        default_branch: Some("main".into()),
        ahead_of_default: 2,
        host: GitHost::GitHub,
        pr: thread.pull_request.clone(),
    }
}

/// A change in a file: what is left after it, and what it replaced.
struct Change<'a> {
    /// The first line it wrote, and how many.
    at: u32,
    added: u32,
    removed: &'a [&'a str],
}

/// The hunks that turn an older text into `text`, with three lines around each change.
fn hunks(text: &str, changes: &[Change]) -> Vec<Hunk> {
    let lines: Vec<&str> = text.lines().collect();
    let context = |new: u32, old: u32| DiffLine {
        kind: LineKind::Context,
        old: Some(old),
        new: Some(new),
        text: lines[new as usize - 1].into(),
    };
    // How many lines the older text has less, up to here.
    let mut shift = 0;
    changes
        .iter()
        .map(|change| {
            let (first, removed) = (
                change.at.saturating_sub(3).max(1),
                change.removed.len() as u32,
            );
            let old_at = change.at - shift;
            let mut shown: Vec<DiffLine> = (first..change.at)
                .map(|new| context(new, new - shift))
                .collect();
            shown.extend((old_at..).zip(change.removed).map(|(old, text)| DiffLine {
                kind: LineKind::Removed,
                old: Some(old),
                new: None,
                text: (*text).into(),
            }));
            let end = change.at + change.added;
            shown.extend((change.at..end).map(|new| DiffLine {
                kind: LineKind::Added,
                old: None,
                new: Some(new),
                text: lines[new as usize - 1].into(),
            }));
            let hunk_shift = shift;
            shift = shift + change.added - removed;
            shown.extend(
                (end..(end + 3).min(lines.len() as u32 + 1)).map(|new| context(new, new - shift)),
            );
            Hunk {
                header: String::new(),
                old_start: first - hunk_shift,
                new_start: first,
                lines: shown,
            }
        })
        .collect()
}

fn changed(path: &str, kind: ChangeKind, changes: &[Change]) -> FileDiff {
    FileDiff {
        path: path.into(),
        old_path: None,
        kind,
        binary: false,
        additions: changes.iter().map(|change| change.added).sum(),
        deletions: changes
            .iter()
            .map(|change| change.removed.len() as u32)
            .sum(),
        hunks: hunks(&text(path), changes),
        truncated: false,
    }
}

pub fn diff() -> Diff {
    let whole = |path: &str| {
        let added = text(path).lines().count() as u32;
        changed(
            path,
            ChangeKind::Added,
            &[Change {
                at: 1,
                added,
                removed: &[],
            }],
        )
    };
    let auth = changed(
        "src/auth.rs",
        ChangeKind::Modified,
        &[
            Change {
                at: 16,
                added: 2,
                removed: &["    let token = bearer(headers)?;"],
            },
            Change {
                at: 46,
                added: 7,
                removed: &[],
            },
        ],
    );
    let image = FileDiff {
        path: "docs/écran.png".into(),
        old_path: None,
        kind: ChangeKind::Modified,
        binary: true,
        additions: 0,
        deletions: 0,
        hunks: Vec::new(),
        truncated: false,
    };
    Diff {
        files: vec![
            auth,
            whole("src/import/camt.rs"),
            whole("tests/auth.rs"),
            image,
        ],
    }
}

pub fn commits(now: Millis) -> Vec<Commit> {
    [
        "fix: read the cookie before the token",
        "test: cover the first request",
        "chore: update dependencies",
    ]
    .iter()
    .zip(1..)
    .map(|(subject, n)| Commit {
        sha: format!("{n}f3a9c0d1e2b4a5f60718293a4b5c6d7e8f90a1b"),
        subject: (*subject).into(),
        author: "Ada".into(),
        committed_at: now - n * 5 * HOUR,
    })
    .collect()
}

pub fn branches(now: Millis, query: &str) -> BranchPage {
    let branches: Vec<Branch> = [
        ("main", false),
        ("crew/review", true),
        ("crew/approve", false),
    ]
    .iter()
    .filter(|(name, _)| name.contains(query.trim()))
    .map(|(name, current)| Branch {
        name: (*name).into(),
        remote: false,
        current: *current,
        checked_out_at: None,
        committed_at: now - DAY,
        default: *name == "main",
        pr: (*name == "crew/review").then_some(BranchPr {
            number: 128,
            state: PrState::Open,
        }),
    })
    .collect();
    BranchPage {
        total: branches.len() as u32,
        branches,
        next_cursor: None,
    }
}

pub const FILES: &[&str] = &[
    "Cargo.toml",
    "README.md",
    "data/rates.csv",
    "src/auth.rs",
    "src/http.rs",
    "src/import/camt.rs",
    "src/main.rs",
    "tests/auth.rs",
];

/// The entries directly under a folder.
pub fn list(files: &[String], folder: &str) -> Vec<DirEntry> {
    let prefix = match folder.trim_matches('/') {
        "" | "." => String::new(),
        folder => format!("{folder}/"),
    };
    let mut entries: Vec<DirEntry> = Vec::new();
    for rest in files
        .iter()
        .filter_map(|file| file.strip_prefix(prefix.as_str()))
    {
        let (name, is_dir) = match rest.split_once('/') {
            Some((name, _)) => (name, true),
            None => (rest, false),
        };
        if !entries.iter().any(|entry| entry.name == name) {
            entries.push(DirEntry {
                name: name.into(),
                path: format!("{prefix}{name}"),
                is_dir,
                is_git: false,
            });
        }
    }
    entries.sort_by_key(|entry| (!entry.is_dir, entry.name.clone()));
    entries
}

pub fn totals(diff: &Diff, scope: &DiffScope, base: Option<String>) -> DiffTotals {
    let base = base.or_else(|| (*scope == DiffScope::Branch).then(|| "main".into()));
    let (files, additions, deletions) = diff.totals();
    DiffTotals {
        base,
        files,
        additions,
        deletions,
    }
}

/// Some lines of a text.
pub fn lines(text: &str, from: u32, to: u32) -> FileLines {
    let from = from.max(1);
    let shown = text.lines().take(to as usize).skip(from as usize - 1);
    FileLines {
        from,
        lines: shown.map(str::to_owned).collect(),
        total: text.lines().count() as u32,
    }
}

pub fn commit(now: Millis, message: &str) -> Commit {
    Commit {
        sha: "9f3a9c0d1e2b4a5f60718293a4b5c6d7e8f90a1b".into(),
        subject: message.lines().next().unwrap_or_default().into(),
        author: "Ada".into(),
        committed_at: now,
    }
}

pub fn pull_request_text() -> PrText {
    PrText {
        title: "Import CAMT.053 statements".into(),
        body: "Reads the statements of four banks and refuses unknown currencies.".into(),
    }
}

pub fn pull_request_detail(now: Millis, pr: PullRequest) -> PrDetail {
    let check = |name: &str, status, seconds: Option<Millis>| PrCheck {
        name: name.into(),
        status,
        started_at: Some(now - HOUR),
        completed_at: seconds.map(|seconds| now - HOUR + seconds * 1000),
        url: Some("https://github.com/ada/ledger/actions".into()),
    };
    let comment = |author: &str, body: &str, age| PrComment {
        author: author.into(),
        bot: author.ends_with("-bot"),
        body: body.into(),
        created_at: now - age,
        url: None,
        settled: false,
        verdict: ReviewDecision::None,
        place: None,
        replies: Vec::new(),
    };
    let place = |line| {
        Some(PrPlace {
            path: "src/import/camt.rs".into(),
            line,
        })
    };
    PrDetail {
        pr,
        author: "ada".into(),
        body: "Reads CAMT.053 files of four banks.\n\n- entries become bookings\n- unknown currencies are refused with the line number".into(),
        mergeable: Mergeable::Mergeable,
        review: ReviewDecision::ReviewRequired,
        reviewers: vec!["grace".into()],
        labels: vec!["import".into()],
        checks: vec![
            check("test", CheckStatus::Passed, Some(184)),
            check("clippy", CheckStatus::Passed, Some(61)),
            check("release build", CheckStatus::Running, None),
            check("docs", CheckStatus::Skipped, Some(0)),
        ],
        reviews_error: None,
        comments: vec![
            comment("grace", "Does it keep the bank's own reference?", 30 * MINUTE),
            comment("ada", "Yes, in `Booking::origin`.", 22 * MINUTE),
            PrComment {
                place: place(Some(48)),
                replies: vec![comment("ada", "Good point, it now keeps the sign.", 12 * MINUTE)],
                ..comment("grace", "A credit note comes in negative here.", 18 * MINUTE)
            },
            PrComment {
                place: place(None),
                settled: true,
                ..comment("grace", "This name is misleading.", 40 * MINUTE)
            },
            comment("coverage-bot", "Coverage went from 91% to 93%.", 50 * MINUTE),
        ],
        files: 3,
        additions: 214,
        deletions: 12,
        truncated: false,
        head_sha: "9f3a9c0d1e2b4a5f60718293a4b5c6d7e8f90a1b".into(),
        merge_methods: vec![MergeMethod::Squash, MergeMethod::Merge, MergeMethod::Rebase],
        own: false,
        outside: false,
        from_fork: false,
    }
}

/// What the person of the demo says on a pull request.
pub fn said(now: Millis, body: String, verdict: ReviewDecision) -> PrComment {
    PrComment {
        author: "you".into(),
        bot: false,
        body,
        created_at: now,
        url: None,
        settled: false,
        verdict,
        place: None,
        replies: Vec::new(),
    }
}

pub fn pull_requests(now: Millis, query: &str) -> Vec<PrSummary> {
    let summary = |number: u64, title: &str, state, author: &str, age| PrSummary {
        number,
        title: title.into(),
        state,
        url: format!("https://github.com/ada/ledger/pull/{number}"),
        head: format!("crew/{number}"),
        author: author.into(),
        updated_at: Some(now - age),
        from_fork: author == "grace",
    };
    let query = query.trim_start_matches('#').to_lowercase();
    let mut found = vec![
        summary(
            128,
            "Import CAMT.053 statements",
            PrState::Open,
            "ada",
            HOUR,
        ),
        summary(127, "Try a denser table", PrState::Draft, "grace", DAY),
        summary(121, "Round half to even", PrState::Merged, "ada", 4 * DAY),
        summary(119, "Vendor the fonts", PrState::Closed, "grace", 9 * DAY),
    ];
    found.retain(|pr| match query.as_str() {
        "" => matches!(pr.state, PrState::Open | PrState::Draft),
        query => pr.title.to_lowercase().contains(query) || pr.number.to_string().contains(query),
    });
    found
}

/// The text of a file.
pub fn text(path: &str) -> String {
    match path {
        "src/auth.rs" => AUTH.into(),
        "tests/auth.rs" => AUTH_TEST.into(),
        "README.md" => README.into(),
        "data/rates.csv" => RATES.into(),
        "src/import/camt.rs" => (1..=12)
            .map(|n| format!("const FIELD_{n}: &str = \"Ntry/{n}\";\n"))
            .collect(),
        _ => format!("// {path}\nfn main() {{\n    println!(\"été 🦀\");\n}}\n"),
    }
}

/// Searches files, given with their text.
pub fn grep(
    files: impl Iterator<Item = (String, String)>,
    query: &str,
    case_sensitive: bool,
) -> GrepResult {
    let fold = |text: &str| match case_sensitive {
        true => text.to_owned(),
        false => text.to_ascii_lowercase(),
    };
    let wanted = fold(query);
    let mut result = GrepResult::default();
    if wanted.is_empty() {
        return result;
    }
    for (path, text) in files {
        let before = result.matches.len();
        for (line, text) in (1..).zip(text.lines()) {
            let Some(at) = fold(text).find(&wanted) else {
                continue;
            };
            let start = text[..at].chars().count() as u32;
            result.matches.push(GrepMatch {
                path: path.clone(),
                line,
                text: text.into(),
                ranges: vec![(start, start + query.chars().count() as u32)],
            });
        }
        result.files += u32::from(result.matches.len() > before);
    }
    result
}
