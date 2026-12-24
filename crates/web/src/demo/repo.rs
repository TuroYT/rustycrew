//! Files, git and pull requests of the demo's projects.

use super::data::{DAY, HOUR, MINUTE};
use rustycrew_proto::rpc::PrText;
use rustycrew_proto::*;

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

pub fn git_status() -> GitStatus {
    let file = |path: &str, kind, untracked| FileStatus {
        path: path.into(),
        old_path: None,
        kind,
        untracked,
        conflicted: false,
    };
    GitStatus {
        branch: Some("crew/review".into()),
        upstream: Some("origin/crew/review".into()),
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
        pr: Some(pull_request()),
    }
}

pub fn diff() -> Diff {
    let line = |kind, old, new, text: &str| DiffLine {
        kind,
        old,
        new,
        text: text.into(),
    };
    use LineKind::{Added, Context, Removed};
    let auth = FileDiff {
        path: "src/auth.rs".into(),
        old_path: None,
        kind: ChangeKind::Modified,
        binary: false,
        additions: 2,
        deletions: 1,
        hunks: vec![Hunk {
            header: "async fn device(headers: &HeaderMap)".into(),
            old_start: 12,
            new_start: 12,
            lines: vec![
                line(Context, Some(12), Some(12), "    let store = &app.store;"),
                line(Removed, Some(13), None, "    let token = bearer(headers)?;"),
                line(
                    Added,
                    None,
                    Some(13),
                    "    // A browser sends a cookie, the CLI a token.",
                ),
                line(
                    Added,
                    None,
                    Some(14),
                    "    let token = cookie(headers).or_else(|| bearer(headers))?;",
                ),
                line(
                    Context,
                    Some(14),
                    Some(15),
                    "    store.session(&hash(token)).await",
                ),
            ],
        }],
        truncated: false,
    };
    let added = FileDiff {
        path: "src/import/camt.rs".into(),
        old_path: None,
        kind: ChangeKind::Added,
        binary: false,
        additions: 12,
        deletions: 0,
        hunks: vec![Hunk {
            header: String::new(),
            old_start: 0,
            new_start: 1,
            lines: (1..=12)
                .map(|n| {
                    line(
                        Added,
                        None,
                        Some(n),
                        &format!("const FIELD_{n}: &str = \"Ntry/{n}\";"),
                    )
                })
                .collect(),
        }],
        truncated: false,
    };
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
        files: vec![auth, added, image],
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
    "src/auth.rs",
    "src/http.rs",
    "src/import/camt.rs",
    "src/main.rs",
];

/// The entries directly under a folder of [`FILES`].
pub fn list(folder: &str) -> Vec<DirEntry> {
    let prefix = match folder.trim_matches('/') {
        "" | "." => String::new(),
        folder => format!("{folder}/"),
    };
    let mut entries: Vec<DirEntry> = Vec::new();
    for rest in FILES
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

pub fn totals(base: Option<String>) -> DiffTotals {
    let (files, additions, deletions) = diff().totals();
    DiffTotals {
        base,
        files,
        additions,
        deletions,
    }
}

/// Lines of a file of a hundred lines.
pub fn lines(from: u32, to: u32) -> FileLines {
    const TOTAL: u32 = 100;
    let from = from.max(1);
    FileLines {
        from,
        lines: (from..=to.min(TOTAL))
            .map(|n| format!("    // line {n}"))
            .collect(),
        total: TOTAL,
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
        body: body.into(),
        created_at: now - age,
        url: None,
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
        comments: vec![
            comment("grace", "Does it keep the bank's own reference?", 30 * MINUTE),
            comment("ada", "Yes, in `Booking::origin`.", 22 * MINUTE),
        ],
        files: 3,
        additions: 214,
        deletions: 12,
        truncated: false,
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

/// The text of every file.
pub fn text(path: &str) -> String {
    format!("// {path}\nfn main() {{\n    println!(\"été 🦀\");\n}}\n")
}

pub fn grep(query: &str, case_sensitive: bool) -> GrepResult {
    let fold = |text: &str| match case_sensitive {
        true => text.to_owned(),
        false => text.to_ascii_lowercase(),
    };
    let wanted = fold(query);
    let mut result = GrepResult::default();
    if wanted.is_empty() {
        return result;
    }
    for path in FILES {
        let before = result.matches.len();
        for (line, text) in (1..).zip(text(path).lines()) {
            let Some(at) = fold(text).find(&wanted) else {
                continue;
            };
            let start = text[..at].chars().count() as u32;
            result.matches.push(GrepMatch {
                path: (*path).into(),
                line,
                text: text.into(),
                ranges: vec![(start, start + query.chars().count() as u32)],
            });
        }
        result.files += u32::from(result.matches.len() > before);
    }
    result
}
