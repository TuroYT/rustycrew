//! `FilesSearch`: file names for `@` mentions, best match first. `FilesResolve`: the files
//! that a message names.

use super::{Reply, files as disk, invalid, not_found, workspace};
use crate::{Shared, util::internal};
use rustycrew_git::Repo;
use rustycrew_platform::path::with_slashes;
use rustycrew_proto::{ProjectId, ThreadId, rpc::*};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::sync::Mutex as AsyncMutex;

/// A folder's file list is reused for this long: typing a mention asks many times.
const CACHE_FOR: Duration = Duration::from_secs(4);
const CACHED_FOLDERS: usize = 16;
const MAX_RESULTS: usize = 100;
const DEFAULT_RESULTS: usize = 20;
/// A walk of a folder that is not under git stops at these limits.
const WALK_FILES: usize = 20_000;
const WALK_DEPTH: usize = 12;
const WALK_VISITED_FOLDERS: usize = 8_000;
/// Folders nobody mentions files from, when git is not there to say what is ignored.
const NOISE: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "__pycache__",
    "venv",
    ".venv",
    "vendor",
];

type Names = Arc<Vec<String>>;

#[derive(Default)]
struct Cached {
    at: Option<Instant>,
    names: Names,
}

static CACHE: Mutex<Vec<(PathBuf, Arc<AsyncMutex<Cached>>)>> = Mutex::new(Vec::new());

pub async fn files(app: &Shared, call: FilesSearch) -> Reply<Vec<String>> {
    let root = search_root(app, &call.project_id, call.thread_id.as_ref()).await?;
    let names = names_of(&root).await?;
    let limit = match call.limit {
        0 => DEFAULT_RESULTS,
        limit => (limit as usize).min(MAX_RESULTS),
    };
    tokio::task::spawn_blocking(move || rank(&names, &with_slashes(&call.query), limit))
        .await
        .map_err(internal)
}

pub async fn resolve(app: &Shared, call: FilesResolve) -> Reply<Vec<Option<String>>> {
    if call.paths.len() > RESOLVE_LIMIT {
        return Err(invalid(format!(
            "At most {RESOLVE_LIMIT} files can be looked up at once."
        )));
    }
    let root = workspace::locate(app, &call.thread_id).await?.root;
    let asked = Instant::now();
    let (names, at) = listed(&root, asked.checked_sub(CACHE_FOR)).await?;
    let found = look_up(&root, names, &call.paths).await?;
    if at >= asked || found.iter().all(Option::is_some) {
        return Ok(found);
    }
    // The agent names the files it just made, which a list of a moment ago does not have.
    let (names, _) = listed(&root, Some(asked)).await?;
    look_up(&root, names, &call.paths).await
}

async fn look_up(root: &Path, names: Names, paths: &[String]) -> Reply<Vec<Option<String>>> {
    let (root, paths) = (root.to_owned(), paths.to_vec());
    tokio::task::spawn_blocking(move || find(&root, &names, paths))
        .await
        .map_err(internal)
}

fn find(root: &Path, names: &[String], paths: Vec<String>) -> Vec<Option<String>> {
    let exists = |path: &String| {
        let located = disk::locate(root, path).ok();
        located.is_some_and(|located| located.existing().is_some_and(Path::is_file))
    };
    let mut found: Vec<Option<String>> = paths
        .iter()
        .map(|path| exists(path).then(|| path.clone()))
        .collect();
    let mut missing: HashMap<&str, Vec<usize>> = HashMap::new();
    for (at, path) in paths.iter().enumerate() {
        if found[at].is_none() && !path.is_empty() {
            missing.entry(base(path)).or_default().push(at);
        }
    }
    if missing.is_empty() {
        return found;
    }
    let mut matches = vec![0; paths.len()];
    for name in names {
        for &at in missing.get(base(name)).into_iter().flatten() {
            let whole = name
                .strip_suffix(paths[at].as_str())
                .is_some_and(|folder| folder.ends_with('/'));
            if whole {
                matches[at] += 1;
                found[at] = (matches[at] == 1).then(|| name.clone());
            }
        }
    }
    found
}

/// The name of a file without its folders.
fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(super) async fn search_root(
    app: &Shared,
    project_id: &ProjectId,
    thread_id: Option<&ThreadId>,
) -> Reply<PathBuf> {
    match thread_id {
        Some(thread) => {
            let located = workspace::locate(app, thread).await?;
            if located.project.id != *project_id {
                return Err(invalid("This thread belongs to another project."));
            }
            Ok(located.root)
        }
        None => {
            let project = app.store.project(project_id).await.map_err(internal)?;
            let Some(project) = project else {
                return Err(not_found("This project no longer exists."));
            };
            workspace::canonical_folder(&project.path).await
        }
    }
}

pub(super) async fn names_of(root: &Path) -> Reply<Names> {
    let oldest = Instant::now().checked_sub(CACHE_FOR);
    listed(root, oldest).await.map(|(names, _)| names)
}

/// The files of a folder and when they were read. `None` as the `oldest` accepts any list.
async fn listed(root: &Path, oldest: Option<Instant>) -> Reply<(Names, Instant)> {
    let slot = slot(root);
    let mut cached = slot.lock().await;
    if let Some(at) = cached.at.filter(|at| Some(*at) >= oldest) {
        return Ok((cached.names.clone(), at));
    }
    // Before the walk: it may already have passed a file made meanwhile.
    let at = Instant::now();
    let names = Arc::new(list_files(root).await?);
    cached.at = Some(at);
    cached.names = names.clone();
    Ok((names, at))
}

/// One lock per folder, so that parallel searches share a single walk.
fn slot(root: &Path) -> Arc<AsyncMutex<Cached>> {
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, slot)) = cache.iter().find(|(path, _)| path == root) {
        return slot.clone();
    }
    if cache.len() >= CACHED_FOLDERS {
        cache.remove(0);
    }
    let slot = Arc::<AsyncMutex<Cached>>::default();
    cache.push((root.to_owned(), slot.clone()));
    slot
}

async fn list_files(root: &Path) -> Reply<Vec<String>> {
    match Repo::discover(root).await {
        Ok(Some(repo)) => match repo.files().await {
            Ok(files) => return Ok(files),
            Err(error) => tracing::warn!(
                "git could not list the files of {}: {error}",
                root.display()
            ),
        },
        Ok(None) => {}
        Err(error) => tracing::warn!("git could not look at {}: {error}", root.display()),
    }
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || walk(&root))
        .await
        .map_err(internal)
}

/// Every file below `root` that a person might mention, within fixed limits.
fn walk(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![(root.to_owned(), 0)];
    let mut visited = 0;
    while let Some((folder, depth)) = folders.pop() {
        visited += 1;
        if visited > WALK_VISITED_FOLDERS {
            break;
        }
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if kind.is_dir() {
                let hidden = name.starts_with('.');
                if depth < WALK_DEPTH && !hidden && !NOISE.contains(&name.as_str()) {
                    folders.push((entry.path(), depth + 1));
                }
            } else if kind.is_file() && !name.starts_with('.') {
                let Ok(relative) = entry.path().strip_prefix(root).map(Path::to_owned) else {
                    continue;
                };
                let Some(relative) = relative.to_str() else {
                    continue;
                };
                found.push(with_slashes(relative));
                if found.len() >= WALK_FILES {
                    return found;
                }
            }
        }
    }
    found
}

/// The best `limit` names for `query`. An empty query lists the shallowest files.
pub fn rank(names: &[String], query: &str, limit: usize) -> Vec<String> {
    let query: Vec<char> = query
        .trim()
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !c.is_whitespace())
        .collect();
    let mut scored: Vec<(i64, &String)> = if query.is_empty() {
        names.iter().map(|name| (shallow(name), name)).collect()
    } else {
        names
            .iter()
            .filter_map(|name| Some((score(&query, name)?, name)))
            .collect()
    };
    // Highest score first, then the shorter path, then alphabetical: the same query
    // always gives the same list.
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.len().cmp(&b.1.len()))
            .then_with(|| a.1.cmp(b.1))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(_, name)| name.clone())
        .collect()
}

fn shallow(name: &str) -> i64 {
    -(name.matches('/').count() as i64)
}

/// `None` when `query` is not a subsequence of `name`, ignoring case.
fn score(query: &[char], name: &str) -> Option<i64> {
    let chars: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let original: Vec<char> = name.chars().collect();
    // Lowercasing can change the length (`İ`): compare positions only when it did not.
    let aligned = chars.len() == original.len();
    let base_start = chars.iter().rposition(|c| *c == '/').map_or(0, |at| at + 1);
    let mut total = 0_i64;
    let mut at = 0;
    let mut previous: Option<usize> = None;
    for wanted in query {
        let found = (at..chars.len()).find(|&i| chars[i] == *wanted)?;
        let mut points = 10;
        if previous == Some(found.wrapping_sub(1)) && found > 0 {
            points += 15;
        }
        let starts_word = found == 0
            || matches!(chars[found - 1], '/' | '.' | '_' | '-' | ' ')
            || (aligned && original[found].is_uppercase() && original[found - 1].is_lowercase());
        if starts_word {
            points += 12;
        }
        if found >= base_start {
            points += 6;
        }
        total += points;
        previous = Some(found);
        at = found + 1;
    }
    let base: String = chars[base_start..].iter().collect();
    let wanted: String = query.iter().collect();
    if base == wanted {
        total += 200;
    } else if base.starts_with(&wanted) {
        total += 100;
    } else if base.contains(&wanted) {
        total += 50;
    }
    // Shorter paths are likelier to be the one meant.
    Some(total * 4 - (chars.len() as i64).min(200))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_platform::path::canonicalize;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn an_exact_file_name_beats_a_scattered_match() {
        let all = names(&[
            "src/api/mod.rs",
            "src/mod_helpers/readme.rs",
            "docs/mod.md",
            "src/model/rust.rs",
        ]);
        assert_eq!(rank(&all, "mod.rs", 3)[0], "src/api/mod.rs");
        assert_eq!(rank(&all, "MOD.RS", 1)[0], "src/api/mod.rs");
    }

    #[test]
    fn a_named_file_is_itself_or_the_only_one_it_can_be() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize(dir.path()).unwrap();
        fs::create_dir_all(root.join("src/é.rs")).unwrap();
        fs::write(root.join("Cargo.toml"), "x").unwrap();
        // The list may be a few seconds old: `new.rs` is on disk and not in it yet.
        fs::write(root.join("new.rs"), "x").unwrap();
        let all = names(&[
            "Cargo.toml",
            "a/mod.rs",
            "b/mod.rs",
            "web/src/row.rs",
            "web/src/arrow.rs",
        ]);
        let one = |path: &str| find(&root, &all, vec![path.to_owned()]).remove(0);
        let some = |path: &str| Some(path.to_owned());
        assert_eq!(one("Cargo.toml"), some("Cargo.toml"));
        assert_eq!(one("new.rs"), some("new.rs"));
        assert_eq!(one("row.rs"), some("web/src/row.rs"));
        assert_eq!(one("src/row.rs"), some("web/src/row.rs"));
        for path in ["gone.rs", "mod.rs", "c/mod.rs", "src/é.rs", "../x", ""] {
            assert_eq!(one(path), None, "{path}");
        }
        let both = find(&root, &all, names(&["gone.rs", "row.rs", "row.rs"]));
        assert_eq!(both, [None, some("web/src/row.rs"), some("web/src/row.rs")]);
        assert!(find(&root, &all, Vec::new()).is_empty());
    }

    #[test]
    fn letters_must_appear_in_order() {
        let all = names(&["abc.txt", "cba.txt"]);
        assert_eq!(rank(&all, "ac", 5), ["abc.txt"]);
        assert!(rank(&all, "zz", 5).is_empty());
    }

    #[test]
    fn word_starts_and_the_file_name_count_more() {
        let all = names(&[
            "src/foo_bar_baz.rs",
            "src/fxoxoxbxaxr.rs",
            "deep/er/fbb/x.rs",
        ]);
        // The initials of the words of a file name beat the same letters in a folder name,
        // and a name that has only one b is no match at all.
        assert_eq!(
            rank(&all, "fbb", 3),
            ["src/foo_bar_baz.rs", "deep/er/fbb/x.rs"]
        );
    }

    #[test]
    fn an_empty_query_lists_shallow_files_first_and_ties_are_stable() {
        let all = names(&["a/b/c.rs", "z.rs", "a/y.rs", "b.rs"]);
        assert_eq!(rank(&all, "", 3), ["b.rs", "z.rs", "a/y.rs"]);
        assert_eq!(rank(&all, "   ", 1), ["b.rs"]);
        assert_eq!(rank(&all, "", 3), rank(&all, "", 3));
    }

    #[test]
    fn limits_and_odd_input_do_not_break_anything() {
        let all = names(&["é/ñandú.rs", "İstanbul.rs", "plain.rs"]);
        assert!(rank(&[], "x", 5).is_empty());
        assert!(rank(&all, "x", 0).is_empty());
        assert_eq!(rank(&all, "ñ", 5), ["é/ñandú.rs"]);
        assert_eq!(rank(&all, "istanbul", 5).len(), 1);
        assert_eq!(rank(&all, "", 1).len(), 1);
        // Spaces typed by mistake are ignored.
        assert_eq!(rank(&all, "pl ain", 5), ["plain.rs"]);
    }

    #[test]
    fn a_walk_skips_noise_and_hidden_files_and_stops_at_its_limits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        for file in [
            "src/a.rs",
            "node_modules/pkg/x.js",
            ".hidden/y.rs",
            ".env",
            "readme.md",
        ] {
            let file = path.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "x").unwrap();
        }
        let mut found = walk(path);
        found.sort();
        assert_eq!(found, ["readme.md", "src/a.rs"]);
        assert!(walk(&path.join("missing")).is_empty());
    }

    #[tokio::test]
    async fn parallel_searches_share_one_listing_for_a_few_seconds() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize(dir.path()).unwrap();
        fs::write(root.join("first.txt"), "x").unwrap();
        let before = names_of(&root).await.unwrap();
        assert_eq!(*before, ["first.txt"]);
        fs::write(root.join("second.txt"), "x").unwrap();
        // Still the old list: it is cached.
        assert_eq!(names_of(&root).await.unwrap().len(), 1);
        let slot = slot(&root);
        slot.lock().await.at = Some(Instant::now() - CACHE_FOR - Duration::from_millis(1));
        assert_eq!(names_of(&root).await.unwrap().len(), 2);
        // A list from before the question does not do for a name that is not in it.
        fs::write(root.join("third.txt"), "x").unwrap();
        let asked = Some(Instant::now());
        assert_eq!(listed(&root, asked).await.unwrap().0.len(), 3);
    }
}
