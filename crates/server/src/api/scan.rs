//! `ProjectsScan`: repositories on this machine that the user could add as projects, found
//! from the session folders of agents and from the usual places for code. It only reads
//! file names, dates and the head of a few files, within a fixed time and count.

use super::{Reply, paths};
use crate::{Shared, catalog, util::internal};
use rustycrew_agents::{Launch, history::Source};
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::{Driver, Millis, RepoCandidate};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Folders of the home folder whose children are looked at, when they exist.
const CODE_FOLDERS: &[&str] = &[
    "git",
    "code",
    "dev",
    "src",
    "projects",
    "repos",
    "work",
    "workspace",
    "Documents",
    "Documents/git",
    "Documents/code",
];
const TIME_LIMIT: Duration = Duration::from_secs(4);
const MAX_RESULTS: usize = 200;
const MAX_CHILDREN: usize = 300;
const MAX_CLAUDE_FOLDERS: usize = 500;
const MAX_CODEX_FILES: usize = 400;
/// Read from a session file to find the folder it ran in.
const HEAD_BYTES: u64 = 64 * 1024;
const MAX_REMOTE_CHARS: usize = 300;

pub async fn scan(app: &Shared) -> Reply<Vec<RepoCandidate>> {
    let home = paths::home()?;
    let mut known = HashSet::new();
    for project in app.store.projects().await.map_err(internal)? {
        known.insert(canonicalize(&project.path).unwrap_or_else(|_| PathBuf::from(project.path)));
    }
    // Those of other accounts are in folders of their own.
    let settings = app.store.settings().await.map_err(internal)?;
    let accounts: Vec<Launch> = catalog::described(&settings)
        .into_iter()
        .map(|(_, launch)| launch)
        .collect();
    let own = [app.config.home.clone(), app.config.worktrees()];
    tokio::task::spawn_blocking(move || {
        let clock = Clock::start(TIME_LIMIT);
        find(&home, &accounts, &known, &own, &clock)
    })
    .await
    .map_err(internal)
}

struct Clock {
    started: Instant,
    limit: Duration,
}

impl Clock {
    fn start(limit: Duration) -> Self {
        Self {
            started: Instant::now(),
            limit,
        }
    }

    fn over(&self) -> bool {
        self.started.elapsed() > self.limit
    }
}

#[derive(Default)]
struct Seen {
    sessions: u32,
    last_active: Option<Millis>,
}

fn find(
    home: &Path,
    accounts: &[Launch],
    known: &HashSet<PathBuf>,
    own: &[PathBuf],
    clock: &Clock,
) -> Vec<RepoCandidate> {
    let mut seen: BTreeMap<PathBuf, Seen> = BTreeMap::new();
    let usual = [
        (Driver::Claude, home.join(".claude")),
        (Driver::Codex, home.join(".codex")),
    ];
    let named = accounts
        .iter()
        .filter_map(|launch| Some((launch.driver, Source::of(launch)?.root().to_owned())));
    let mut folders: Vec<(Driver, PathBuf)> = Vec::new();
    for folder in usual.into_iter().chain(named) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    for (driver, folder) in folders {
        match driver {
            Driver::Claude => claude_sessions(&folder.join("projects"), &mut seen, clock),
            _ => codex_sessions(&folder.join("sessions"), &mut seen, clock),
        }
    }
    for folder in CODE_FOLDERS {
        children(&home.join(folder), &mut seen, clock);
    }
    let mut found: Vec<RepoCandidate> = seen
        .into_iter()
        .filter(|(path, _)| path != home && path.parent().is_some())
        .filter_map(|(path, seen)| {
            let real = canonicalize(&path).ok()?;
            if known.contains(&real) || own.iter().any(|own| real.starts_with(own)) {
                return None;
            }
            candidate(&real, &seen)
        })
        .collect();
    found.sort_by(|a, b| {
        b.last_active
            .cmp(&a.last_active)
            .then_with(|| a.path.cmp(&b.path))
    });
    found.truncate(MAX_RESULTS);
    found
}

/// `None` unless the folder is the top of a git working tree.
fn candidate(path: &Path, seen: &Seen) -> Option<RepoCandidate> {
    let git = path.join(".git");
    let meta = fs::metadata(&git).ok()?;
    let last_commit = meta
        .is_dir()
        .then(|| modified(&git.join("logs/HEAD")).or_else(|| modified(&git.join("HEAD"))))
        .flatten();
    Some(RepoCandidate {
        path: path.to_str()?.to_owned(),
        name: path.file_name()?.to_string_lossy().into_owned(),
        git_remote: meta.is_dir().then(|| origin(&git.join("config"))).flatten(),
        last_active: seen.last_active.max(last_commit),
        sessions: seen.sessions,
    })
}

/// The address of `origin` as the config file says, without credentials.
fn origin(config: &Path) -> Option<String> {
    let text = read_head(config, 64 * 1024)?;
    let mut in_origin = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_origin = line == "[remote \"origin\"]";
        } else if in_origin && let Some(url) = line.strip_prefix("url") {
            let url = url.trim_start().strip_prefix('=')?.trim();
            let url = rustycrew_git::redact_url(url);
            return (!url.is_empty() && url.chars().count() <= MAX_REMOTE_CHARS).then_some(url);
        }
    }
    None
}

fn modified(path: &Path) -> Option<Millis> {
    let time = fs::metadata(path).ok()?.modified().ok()?;
    let since = time.duration_since(UNIX_EPOCH).ok()?;
    Millis::try_from(since.as_millis()).ok()
}

fn note(seen: &mut BTreeMap<PathBuf, Seen>, path: PathBuf, sessions: u32, at: Option<Millis>) {
    if !path.is_absolute() {
        return;
    }
    let entry = seen.entry(path).or_default();
    entry.sessions = entry.sessions.saturating_add(sessions);
    entry.last_active = entry.last_active.max(at);
}

/// Claude Code keeps one folder per working directory, with one file per session.
fn claude_sessions(root: &Path, seen: &mut BTreeMap<PathBuf, Seen>, clock: &Clock) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for folder in entries.filter_map(Result::ok).take(MAX_CLAUDE_FOLDERS) {
        if clock.over() {
            return;
        }
        let Ok(files) = fs::read_dir(folder.path()) else {
            continue;
        };
        let mut sessions = 0;
        let mut newest: Option<(Millis, PathBuf)> = None;
        for file in files.filter_map(Result::ok) {
            let path = file.path();
            if path
                .extension()
                .is_none_or(|extension| extension != "jsonl")
            {
                continue;
            }
            sessions += 1;
            let at = modified(&path).unwrap_or(0);
            if newest.as_ref().is_none_or(|(best, _)| at > *best) {
                newest = Some((at, path));
            }
        }
        if let Some((at, path)) = newest
            && let Some(cwd) = session_folder(&path, |value| value.get("cwd"))
        {
            note(seen, PathBuf::from(cwd), sessions, Some(at));
        }
    }
}

/// Codex keeps `sessions/year/month/day/rollout-….jsonl`, newest last by name.
fn codex_sessions(root: &Path, seen: &mut BTreeMap<PathBuf, Seen>, clock: &Clock) {
    let mut files = Vec::new();
    collect_newest(root, 3, &mut files, clock);
    for path in files.into_iter().take(MAX_CODEX_FILES) {
        if clock.over() {
            return;
        }
        let at = modified(&path);
        let cwd = session_folder(&path, |value| {
            value.pointer("/payload/cwd").or(value.get("cwd"))
        });
        if let Some(cwd) = cwd {
            note(seen, PathBuf::from(cwd), 1, at);
        }
    }
}

/// Files `depth` folders below `root`, newest names first.
fn collect_newest(root: &Path, depth: usize, files: &mut Vec<PathBuf>, clock: &Clock) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut names: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    names.sort_by(|a, b| b.cmp(a));
    for path in names {
        if clock.over() || files.len() >= MAX_CODEX_FILES {
            return;
        }
        match depth {
            0 if path
                .extension()
                .is_some_and(|extension| extension == "jsonl") =>
            {
                files.push(path);
            }
            0 => {}
            _ => collect_newest(&path, depth - 1, files, clock),
        }
    }
}

/// The folder the first line of a session file that has one says it ran in.
fn session_folder(path: &Path, pick: impl Fn(&Value) -> Option<&Value>) -> Option<String> {
    let head = read_head(path, HEAD_BYTES)?;
    // The last line of the head may be cut in two: it does not parse and is skipped.
    head.lines().find_map(|line| {
        let value: Value = serde_json::from_str(line).ok()?;
        pick(&value)?.as_str().map(str::to_owned)
    })
}

fn read_head(path: &Path, limit: u64) -> Option<String> {
    // A pipe would keep the reader waiting.
    if !path.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The folders directly inside `folder`: each is a candidate, tested later for `.git`.
fn children(folder: &Path, seen: &mut BTreeMap<PathBuf, Seen>, clock: &Clock) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.filter_map(Result::ok).take(MAX_CHILDREN) {
        if clock.over() {
            return;
        }
        let path = entry.path();
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        if !hidden && path.join(".git").exists() {
            seen.entry(path).or_default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(path: &Path, remote: Option<&str>) {
        fs::create_dir_all(path.join(".git")).unwrap();
        fs::write(path.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        if let Some(remote) = remote {
            let config = format!(
                "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = {remote}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n"
            );
            fs::write(path.join(".git/config"), config).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_place_of_the_settings_does_not_block() {
        let home = tempfile::tempdir().unwrap();
        let home = canonicalize(home.path()).unwrap();
        repo(&home.join("git/app"), None);
        let pipe = home.join("git/app/.git/config");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let found = find(&home, &[], &HashSet::new(), &[], &quick());
        assert_eq!((names(&found), &found[0].git_remote), (vec!["app"], &None));
    }

    fn quick() -> Clock {
        Clock::start(Duration::from_secs(30))
    }

    fn names(found: &[RepoCandidate]) -> Vec<&str> {
        found.iter().map(|found| found.name.as_str()).collect()
    }

    #[test]
    fn repositories_of_the_usual_folders_are_found_without_credentials() {
        let home = tempfile::tempdir().unwrap();
        let home = canonicalize(home.path()).unwrap();
        repo(
            &home.join("git/app"),
            Some("https://user:secret@host.test/o/app.git"),
        );
        repo(&home.join("git/tool"), None);
        fs::create_dir_all(home.join("git/not-a-repo")).unwrap();
        repo(&home.join("git/.hidden"), None);
        let found = find(&home, &[], &HashSet::new(), &[], &quick());
        assert_eq!(names(&found).len(), 2);
        let app = found.iter().find(|found| found.name == "app").unwrap();
        assert_eq!(
            app.git_remote.as_deref(),
            Some("https://host.test/o/app.git")
        );
        assert_eq!(app.sessions, 0);
        assert!(app.last_active.is_some());
        let tool = found.iter().find(|found| found.name == "tool").unwrap();
        assert_eq!(tool.git_remote, None);
    }

    #[test]
    fn known_projects_and_the_apps_own_folders_are_left_out() {
        let home = tempfile::tempdir().unwrap();
        let home = canonicalize(home.path()).unwrap();
        repo(&home.join("git/mine"), None);
        repo(&home.join("git/other"), None);
        repo(&home.join("git/data"), None);
        let known = HashSet::from([home.join("git/mine")]);
        let own = [home.join("git/data")];
        let found = find(&home, &[], &known, &own, &quick());
        assert_eq!(names(&found), ["other"]);
        // Out of time before the first folder: nothing is read, nothing fails.
        assert!(
            find(
                &home,
                &[],
                &HashSet::new(),
                &[],
                &Clock::start(Duration::ZERO)
            )
            .is_empty()
        );
    }

    #[test]
    fn agent_sessions_name_folders_anywhere_and_count_for_them() {
        let home = tempfile::tempdir().unwrap();
        let home = canonicalize(home.path()).unwrap();
        let elsewhere = home.join("far/away/thing");
        repo(&elsewhere, None);
        let claude = home.join(".claude/projects/-far-away-thing");
        fs::create_dir_all(&claude).unwrap();
        let line = format!(
            "{{\"type\":\"user\",\"cwd\":{}}}\n",
            serde_json::json!(elsewhere)
        );
        fs::write(claude.join("a.jsonl"), &line).unwrap();
        fs::write(claude.join("b.jsonl"), format!("not json\n{line}")).unwrap();
        fs::write(claude.join("notes.txt"), "x").unwrap();
        let codex = home.join(".codex/sessions/2026/12/24");
        fs::create_dir_all(&codex).unwrap();
        let meta = format!(
            "{{\"payload\":{{\"cwd\":{}}}}}\n",
            serde_json::json!(elsewhere)
        );
        fs::write(codex.join("rollout-1.jsonl"), meta).unwrap();
        // A session of a folder that is gone, and one that is not a repository.
        let gone = format!("{{\"cwd\":{}}}\n", serde_json::json!(home.join("deleted")));
        fs::write(codex.join("rollout-2.jsonl"), gone).unwrap();
        let plain = home.join("plain");
        fs::create_dir_all(&plain).unwrap();
        let plain_line = format!("{{\"cwd\":{}}}\n", serde_json::json!(plain));
        fs::write(codex.join("rollout-3.jsonl"), plain_line).unwrap();
        let found = find(&home, &[], &HashSet::new(), &[], &quick());
        assert_eq!(names(&found), ["thing"]);
        assert_eq!(found[0].sessions, 3);
        assert!(found[0].last_active.is_some());
    }

    #[test]
    fn a_session_head_cut_in_the_middle_of_a_line_or_a_character_is_harmless() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("s.jsonl");
        let long = format!(
            "{{\"cwd\":\"/a\",\"text\":\"{}\"}}\n",
            "é".repeat(HEAD_BYTES as usize)
        );
        fs::write(&file, format!("{long}{{\"cwd\":\"/b\"}}\n")).unwrap();
        let cwd = session_folder(&file, |value| value.get("cwd"));
        // The first line is cut and does not parse; the second is out of the head.
        assert_eq!(cwd, None);
        fs::write(&file, "{\"cwd\":\"/ok\"}\n").unwrap();
        assert_eq!(
            session_folder(&file, |value| value.get("cwd")).as_deref(),
            Some("/ok")
        );
        assert_eq!(
            session_folder(&dir.path().join("missing"), |value| value.get("cwd")),
            None
        );
    }

    #[test]
    fn a_relative_or_root_folder_is_never_offered_and_the_list_is_bounded() {
        let home = tempfile::tempdir().unwrap();
        let home = canonicalize(home.path()).unwrap();
        let claude = home.join(".claude/projects/x");
        fs::create_dir_all(&claude).unwrap();
        fs::write(claude.join("a.jsonl"), "{\"cwd\":\"relative/dir\"}\n").unwrap();
        fs::write(claude.join("b.jsonl"), "{\"cwd\":\"/\"}\n").unwrap();
        assert!(find(&home, &[], &HashSet::new(), &[], &quick()).is_empty());
        for index in 0..MAX_RESULTS + 5 {
            repo(&home.join(format!("git/r{index:03}")), None);
        }
        let found = find(&home, &[], &HashSet::new(), &[], &quick());
        assert_eq!(found.len(), MAX_RESULTS);
    }

    #[test]
    fn a_remote_that_is_too_long_or_missing_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        repo(
            dir.path(),
            Some(&format!("https://h.test/{}", "x".repeat(MAX_REMOTE_CHARS))),
        );
        assert_eq!(origin(&dir.path().join(".git/config")), None);
        assert_eq!(origin(&dir.path().join(".git/missing")), None);
        fs::write(
            dir.path().join(".git/config"),
            "[remote \"upstream\"]\n\turl = x\n",
        )
        .unwrap();
        assert_eq!(origin(&dir.path().join(".git/config")), None);
    }
}
