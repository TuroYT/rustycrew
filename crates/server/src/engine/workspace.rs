//! Where a thread works: the project folder, or a git worktree made for it.

use super::{
    Engine, Reply,
    actor::Actor,
    conflict, invalid,
    setup::{self, Progress},
};
use crate::{Shared, api::has_repository, util::internal};
use rustix::process::{Pid, Signal, kill_process_group};
use rustycrew_git::{Repo, slug};
use rustycrew_proto::*;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::mpsc,
    time::{Instant, timeout, timeout_at},
};

/// Installing dependencies takes minutes on a slow connection.
pub(super) const SETUP_LIMIT: Duration = Duration::from_secs(20 * 60);
/// How long output may still arrive once a setup command has ended.
const DRAIN: Duration = Duration::from_millis(500);
/// More threads with the same title than this is a mistake somewhere.
const MAX_SUFFIX: u32 = 1_000;

/// The workspace of a new thread. A worktree is only created with the first message:
/// until then the path is the project's.
pub(super) async fn plan(
    project: &Project,
    kind: WorkspaceKind,
    base_branch: Option<String>,
) -> Reply<Workspace> {
    let folder = Path::new(&project.path);
    if !folder.is_dir() {
        return invalid(format!("The folder {} no longer exists.", project.path));
    }
    let base_branch = base_branch.filter(|branch| !branch.trim().is_empty());
    let repo = match Repo::discover(folder).await {
        Ok(repo) => repo,
        Err(error) if kind == WorkspaceKind::Worktree => return super::git_failed(error),
        Err(error) => {
            tracing::warn!("cannot read the repository of a new thread: {error}");
            None
        }
    };
    let current = match &repo {
        Some(repo) => repo.current_branch().await.unwrap_or_default(),
        None => None,
    };
    let (branch, base_branch) = match (kind, &repo) {
        (WorkspaceKind::Local, _) => (current, base_branch.or(project.default_branch.clone())),
        (WorkspaceKind::Worktree, None) => {
            return invalid(format!(
                "{} is not a git repository, so it cannot have worktrees. Work in the project folder instead.",
                project.name
            ));
        }
        (WorkspaceKind::Worktree, Some(repo)) => {
            let base = match base_branch.or(current) {
                Some(base) => Some(base),
                None => head_commit(repo).await,
            };
            (None, base)
        }
    };
    Ok(Workspace {
        kind,
        path: project.path.clone(),
        branch,
        base_branch,
    })
}

/// A folder for a thread without a project: that of the thread that started it, else a new
/// one named after what it is `about`, so that such threads do not find the files of each other.
pub(super) async fn scratch(
    app: &Shared,
    project: &Project,
    parent: Option<&ThreadId>,
    about: &str,
    kind: WorkspaceKind,
) -> Reply<Workspace> {
    if kind == WorkspaceKind::Worktree {
        return invalid("A thread without a project has no repository to make a worktree from.");
    }
    if let Some(parent) = parent
        && let Some(parent) = app.store.thread(parent).await.map_err(internal)?
        && parent.project_id == project.id
    {
        return Ok(parent.workspace);
    }
    let root = Path::new(&project.path);
    let refused = |folder: &Path, error: std::io::Error| {
        invalid(format!(
            "Cannot create the folder {}: {error}",
            folder.display()
        ))
    };
    if let Err(error) = crate::config::create_private_dir(root) {
        return refused(root, error);
    }
    let name = slug(about);
    for number in 1..=MAX_SUFFIX {
        let folder = root.join(numbered(&name, number));
        match std::fs::create_dir(&folder) {
            Ok(()) => {
                // Else the thread would work on a repository that holds the data folder,
                // such as a home folder with its settings under git.
                if has_repository(root)
                    && let Err(error) = Repo::init(&folder).await
                {
                    let _ = std::fs::remove_dir_all(&folder);
                    return super::git_failed(error);
                }
                return Ok(Workspace {
                    kind,
                    path: folder.to_string_lossy().into_owned(),
                    branch: None,
                    base_branch: None,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return refused(&folder, error),
        }
    }
    invalid(format!(
        "Too many folders are called {name} in {}. Remove some and try again.",
        root.display()
    ))
}

/// Removes the folder of a thread that never began, unless something was written in it.
pub(super) fn drop_scratch(folder: &Path) {
    let is_empty = std::fs::read_dir(folder)
        .is_ok_and(|entries| entries.flatten().all(|entry| entry.file_name() == ".git"));
    if is_empty {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// `name`, then `name-2`.
fn numbered(name: &str, number: u32) -> String {
    match number {
        1 => name.to_owned(),
        _ => format!("{name}-{number}"),
    }
}

/// Where a detached HEAD stands.
async fn head_commit(repo: &Repo) -> Option<String> {
    let commits = repo.commits(1).await.unwrap_or_default();
    commits.into_iter().next().map(|commit| commit.sha)
}

/// Whether the worktree of this thread has yet to be created.
pub(super) fn is_missing(workspace: &Workspace, project: &Project) -> bool {
    workspace.kind == WorkspaceKind::Worktree
        && workspace.branch.is_none()
        && workspace.path == project.path
}

/// A new worktree, and the commands to run in it.
pub(super) struct Created {
    pub workspace: Workspace,
    pub commands: Vec<ProjectAction>,
    pub progress: Progress,
}

/// Creates the worktree of a thread, on a new branch named after its title.
pub(super) async fn create(
    app: &Shared,
    thread: &Thread,
    mut progress: Progress,
) -> Result<Created, String> {
    let read = "The project could not be read.";
    let project = app.store.project(&thread.project_id).await;
    let project = project.ok().flatten().ok_or(read)?;
    let settings = app.store.settings().await.map_err(|_| read)?;
    let repo = Repo::discover(Path::new(&project.path))
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("{} is not a git repository any more.", project.path))?;
    let folder = worktree_root(&settings, app.config.worktrees())?.join(slug(&project.name));
    tokio::fs::create_dir_all(&folder)
        .await
        .map_err(|error| format!("Cannot create the folder {}: {error}", folder.display()))?;
    let base = thread.workspace.base_branch.as_deref().unwrap_or("HEAD");
    if repo.is_remote_branch(base).await.unwrap_or_default() {
        progress.begin(setup::FETCH);
        progress.show().await;
        if let Err(error) = repo.fetch_remote_branch(base).await {
            // What was fetched last is still a place to start from.
            progress.end(SetupState::Failed);
            let text = format!(
                "The newest commits of {base} could not be fetched, so the worktree may start from older ones. {error}"
            );
            progress.warn("fetch", text).await;
        }
    }
    progress.begin(setup::CHECK_OUT);
    progress.show().await;

    // Two threads with the same title must not choose the same free name.
    let lock = app.engine.worktrees.get(&project.path);
    let _alone = lock.lock().await;
    let name = slug(&thread.title);
    let mut taken = Taken::read(&repo).await?;
    for number in 1..=MAX_SUFFIX {
        let name = numbered(&name, number);
        let branch = format!("{}{name}", settings.branch_prefix.trim());
        let path = folder.join(&name);
        if taken.has(&branch) || path.symlink_metadata().is_ok() {
            continue;
        }
        match repo.worktree_add(&path, &branch, base).await {
            Ok(worktree) => {
                return Ok(Created {
                    workspace: Workspace {
                        kind: WorkspaceKind::Worktree,
                        path: worktree.root().to_string_lossy().into_owned(),
                        branch: Some(branch),
                        base_branch: Some(base.to_owned()),
                    },
                    commands: commands(&project),
                    progress,
                });
            }
            Err(error) => {
                // Somebody else may just have created this branch.
                taken = Taken::read(&repo).await?;
                if !taken.has(&branch) {
                    return Err(error.to_string());
                }
            }
        }
    }
    Err(format!(
        "Too many branches are called {name}. Rename the thread and try again."
    ))
}

fn worktree_root(settings: &Settings, default: PathBuf) -> Result<PathBuf, String> {
    let root = settings.worktree_root.trim();
    if root.is_empty() {
        return Ok(std::path::absolute(&default).unwrap_or(default));
    }
    let root = Path::new(root);
    let root = match (root.strip_prefix("~"), std::env::home_dir()) {
        (Ok(inside), Some(home)) => home.join(inside),
        _ => root.to_owned(),
    };
    if root.is_absolute() {
        Ok(root)
    } else {
        Err("The folder for worktrees in the settings must be an absolute path.".into())
    }
}

fn commands(project: &Project) -> Vec<ProjectAction> {
    let chosen = project.actions.iter().filter(|action| action.on_worktree);
    chosen
        .filter(|action| !action.command.trim().is_empty())
        .cloned()
        .collect()
}

/// Branch names in use, on remotes too: pushing would mix the two up.
struct Taken(Vec<String>);

impl Taken {
    async fn read(repo: &Repo) -> Result<Self, String> {
        let branches = repo.branches().await.map_err(|error| error.to_string())?;
        let name = |branch: Branch| match branch.name.split_once('/') {
            Some((_, name)) if branch.remote => name.to_owned(),
            _ => branch.name,
        };
        Ok(Self(branches.into_iter().map(name).collect()))
    }

    /// Ignores case, as some file systems do.
    fn has(&self, branch: &str) -> bool {
        self.0.iter().any(|name| name.eq_ignore_ascii_case(branch))
    }
}

/// Kills everything a command started when it is stopped before its end.
struct Group(Option<Pid>);

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            let _ = kill_process_group(pid, Signal::KILL);
        }
    }
}

/// Returns the exit code, or what went wrong. `started` gets the process group, which may
/// outlive the command.
pub(super) async fn run(
    command: &str,
    shell: &str,
    folder: &Path,
    limit: Duration,
    progress: &mut Progress,
    started: impl FnOnce(Pid),
) -> Result<i32, String> {
    let mut child = Command::new(shell)
        .args(["-l", "-c", command])
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("could not start ({shell}: {error})"))?;
    let pid = child.id().and_then(|id| i32::try_from(id).ok());
    let mut group = Group(pid.and_then(Pid::from_raw));
    if let Some(pid) = group.0 {
        started(pid);
    }
    let (pieces, mut output) = mpsc::channel(64);
    if let Some(pipe) = child.stdout.take() {
        tokio::spawn(read_text(pipe, pieces.clone()));
    }
    if let Some(pipe) = child.stderr.take() {
        tokio::spawn(read_text(pipe, pieces));
    }

    let mut deadline = Instant::now() + limit;
    let mut status = None;
    loop {
        tokio::select! {
            // Output comes last: a command that never stops printing would hide the others.
            biased;
            () = tokio::time::sleep_until(deadline) => break,
            ended = child.wait(), if status.is_none() => {
                status = Some(ended);
                // A process left in the background may hold the pipes open.
                deadline = Instant::now() + DRAIN;
            }
            piece = output.recv() => match piece {
                Some(text) => progress.print(text).await,
                None => break,
            },
        }
    }
    let ended = match status {
        Some(ended) => ended,
        None => timeout_at(deadline, child.wait())
            .await
            .map_err(|_| format!("was stopped after {} minutes", limit.as_secs() / 60))?,
    };
    group.0 = None;
    let ended = ended.map_err(|error| format!("could not be waited for ({error})"))?;
    ended.code().ok_or_else(|| "was killed".to_owned())
}

/// Kills what is left of a setup command. Its number may belong to somebody else by now, so
/// one of its processes has to be at work in `folder`.
fn end_group(group: Pid, folder: &Path) {
    let Ok(processes) = std::fs::read_dir("/proc") else {
        return;
    };
    let ours = processes.flatten().any(|process| {
        let process = process.path();
        group_of(&process) == Some(group.as_raw_nonzero().get())
            && std::fs::read_link(process.join("cwd")).is_ok_and(|cwd| cwd.starts_with(folder))
    });
    if ours {
        let _ = kill_process_group(group, Signal::KILL);
    }
}

fn group_of(process: &Path) -> Option<i32> {
    let stat = std::fs::read_to_string(process.join("stat")).ok()?;
    // The name of the program comes first and may hold anything: state, parent and group
    // follow its last bracket.
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(2)?.parse().ok()
}

/// Sends text as it comes, holding back a character whose last bytes have not arrived.
async fn read_text(mut pipe: impl AsyncRead + Unpin, pieces: mpsc::Sender<String>) {
    let mut bytes = Vec::new();
    let mut chunk = [0; 8 * 1024];
    while let Ok(read @ 1..) = pipe.read(&mut chunk).await {
        bytes.extend_from_slice(&chunk[..read]);
        let rest = bytes.split_off(bytes.len() - unfinished(&bytes));
        let text = String::from_utf8_lossy(&bytes).into_owned();
        bytes = rest;
        if !text.is_empty() && pieces.send(text).await.is_err() {
            return;
        }
    }
    if !bytes.is_empty() {
        let _ = pieces
            .send(String::from_utf8_lossy(&bytes).into_owned())
            .await;
    }
}

/// Length of the incomplete character at the end.
fn unfinished(bytes: &[u8]) -> usize {
    let tail = bytes
        .utf8_chunks()
        .last()
        .map_or(&[][..], |chunk| chunk.invalid());
    match std::str::from_utf8(tail) {
        Err(error) if error.error_len().is_none() => tail.len(),
        _ => 0,
    }
}

pub(super) fn shell(settings: &Settings) -> String {
    let chosen = Some(settings.shell.trim().to_owned()).filter(|shell| !shell.is_empty());
    chosen
        .or_else(|| {
            std::env::var("SHELL")
                .ok()
                .filter(|shell| !shell.is_empty())
        })
        .unwrap_or_else(|| "/bin/sh".into())
}

/// The name of the remote's branch behind `branch`, e.g. `origin/main` for `main`.
pub(super) async fn remote_base(project: &Project, branch: Option<String>) -> Reply<String> {
    let repo = match Repo::discover(Path::new(&project.path)).await {
        Ok(Some(repo)) => repo,
        Ok(None) => return invalid(format!("{} is not a git repository.", project.name)),
        Err(error) => return super::git_failed(error),
    };
    let branch = match branch {
        Some(branch) => Some(branch),
        None => repo.current_branch().await.or_else(super::git_failed)?,
    };
    let Some(branch) = branch else {
        return invalid("Choose a branch to start from: no branch is checked out in this project.");
    };
    match repo.remote_branch(&branch).await {
        Ok(Some(remote)) => Ok(remote),
        Ok(None) => invalid(format!(
            "The branch {branch} is not on a remote. Start from the local branch instead."
        )),
        Err(error) => super::git_failed(error),
    }
}

impl Engine {
    /// Another thread working in this folder, the busy ones first.
    pub(super) async fn neighbour(&self, app: &Shared, thread: &Thread) -> Reply<Option<Thread>> {
        let mut threads = app.store.threads(false).await.map_err(internal)?;
        threads.extend(app.store.threads(true).await.map_err(internal)?);
        threads
            .retain(|other| other.id != thread.id && other.workspace.path == thread.workspace.path);
        threads.sort_by_key(|other| !other.status.is_busy());
        Ok(threads.into_iter().next())
    }

    /// Remembers what a setup command may leave running in its folder.
    pub(super) fn set_up_by(&self, folder: &Path, group: Pid) {
        let folder = folder.to_string_lossy().into_owned();
        let mut leftovers = super::lock(&self.leftovers);
        leftovers.entry(folder).or_default().push(group);
    }

    /// Ends what setup commands left running in a folder nobody works in any more.
    pub(super) fn end_leftovers(&self, folder: &str) {
        let groups = super::lock(&self.leftovers).remove(folder);
        for group in groups.unwrap_or_default() {
            end_group(group, Path::new(folder));
        }
    }
}

/// Removes what a deleted thread leaves in its repository.
pub(super) struct Cleanup {
    pub project: Option<Project>,
    pub thread: Thread,
    /// The worktree to remove with its uncommitted changes, as the user asked.
    pub worktree: Option<String>,
}

/// Why a worktree cannot go with its thread.
pub(super) fn shared_worktree<T>(other: &Thread) -> Reply<T> {
    conflict(format!(
        "“{}” works in the same worktree. Delete that thread first, or keep the worktree.",
        other.title
    ))
}

impl Cleanup {
    pub async fn run(self, app: &Shared) -> Reply<()> {
        // Asked again: ending the agent and the terminals takes a while.
        match app.engine.neighbour(app, &self.thread).await? {
            Some(other) if self.worktree.is_some() => return shared_worktree(&other),
            Some(_) => {}
            None => app.engine.end_leftovers(&self.thread.workspace.path),
        }
        let repo = match &self.project {
            Some(project) => Repo::discover(Path::new(&project.path)).await,
            None => Ok(None),
        };
        let repo = repo.unwrap_or_else(|error| {
            tracing::warn!("cannot read the repository of a deleted thread: {error}");
            None
        });
        let Some(repo) = repo else {
            return match self.worktree {
                Some(path) => invalid(format!(
                    "The repository of this worktree was not found. Delete the thread without its worktree, then remove {path} yourself."
                )),
                None => Ok(()),
            };
        };
        if let Some(path) = self.worktree
            && let Err(error) = repo.worktree_remove(Path::new(&path), true).await
        {
            return super::git_failed(error);
        }
        let dropped = timeout(
            Duration::from_secs(30),
            repo.drop_checkpoints(&self.thread.id),
        )
        .await;
        if !matches!(dropped, Ok(Ok(()))) {
            tracing::warn!(thread = %self.thread.id, "could not remove the checkpoints of a deleted thread");
        }
        Ok(())
    }
}

impl Actor {
    /// Saves a thread that works in this one's worktree. Done here, so that deleting this
    /// thread with its worktree either sees the other one or comes first.
    pub(super) async fn share_worktree(&mut self, thread: Thread) -> Reply<Thread> {
        self.refuse_if_deleting()?;
        let place = &self.thread.workspace;
        if place.kind != WorkspaceKind::Worktree || place.branch.is_none() {
            return invalid("This thread has no worktree of its own to share.");
        }
        if !Path::new(&place.path).is_dir() {
            return invalid(format!(
                "The worktree {} no longer exists. Choose another workspace.",
                place.path
            ));
        }
        let thread = Thread {
            workspace: place.clone(),
            ..thread
        };
        self.app
            .store
            .thread_save(&thread)
            .await
            .map_err(internal)?;
        Ok(thread)
    }

    /// Setup commands run code of the branch. An agent that starts a thread chooses the
    /// branch, so without full access they would be a way around the user's approval.
    pub(super) fn may_set_up(&self) -> bool {
        let delegated =
            matches!(&self.thread.origin, Some(origin) if origin.kind == OriginKind::Delegate);
        !delegated || self.thread.config.mode == PermissionMode::FullAccess
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pieces(chunks: &[&[u8]]) -> Vec<String> {
        let (mut write, read) = tokio::io::duplex(64);
        let (tx, mut rx) = mpsc::channel(16);
        let reader = tokio::spawn(read_text(read, tx));
        let mut pieces = Vec::new();
        for chunk in chunks {
            tokio::io::AsyncWriteExt::write_all(&mut write, chunk)
                .await
                .unwrap();
            // Lets the reader see each chunk alone.
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop(write);
        while let Some(piece) = rx.recv().await {
            pieces.push(piece);
        }
        reader.await.unwrap();
        pieces
    }

    #[tokio::test]
    async fn characters_split_between_reads_stay_whole() {
        let crab = "🦀".as_bytes();
        assert_eq!(pieces(&[b"a", &crab[..3], &crab[3..]]).await, ["a", "🦀"]);
        assert_eq!(pieces(&[&crab[..2]]).await, ["\u{fffd}"], "never completed");
        assert_eq!(pieces(&[b"\xffb"]).await, ["\u{fffd}b"]);
        let mixed = [b"\xff", &crab[..3]].concat();
        assert_eq!(pieces(&[&mixed, &crab[3..]]).await, ["\u{fffd}", "🦀"]);
        assert!(pieces(&[]).await.is_empty());
    }

    /// Runs a command and forgets what it prints.
    async fn command(command: &str, folder: &Path, limit: Duration) -> (Result<i32, String>, Pid) {
        let (rows, mut seen) = mpsc::channel(64);
        let reader = tokio::spawn(async move { while seen.recv().await.is_some() {} });
        let mut progress = Progress::new(&"t".into(), rows);
        let mut group = None;
        let started = |pid| group = Some(pid);
        let ended = run(command, "/bin/sh", folder, limit, &mut progress, started).await;
        drop(progress);
        reader.await.unwrap();
        (ended, group.unwrap())
    }

    #[tokio::test]
    async fn a_command_that_never_stops_printing_still_meets_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        let ended = |script, limit| {
            let run = command(script, dir.path(), limit);
            async { timeout(Duration::from_secs(20), run).await.expect("ends").0 }
        };
        let short = Duration::from_millis(300);
        let stopped = ended("yes", short).await.unwrap_err();
        assert!(stopped.contains("was stopped"), "{stopped}");
        // The end of the command is seen through the noise of what it leaves behind.
        let long = Duration::from_secs(600);
        assert_eq!(ended("yes & sleep 0.1; exit 3", long).await, Ok(3));
        assert_eq!(ended("true", long).await, Ok(0));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn only_a_group_at_work_in_the_folder_is_ended() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let limit = Duration::from_secs(60);
        let script = "sleep 50 >/dev/null 2>&1 & exit 0";
        let (ended, group) = command(script, &folder, limit).await;
        assert_eq!(ended, Ok(0));
        let alive = || {
            let mut all = std::fs::read_dir("/proc").unwrap().flatten();
            let stat = |path: PathBuf| std::fs::read_to_string(path.join("stat"));
            all.any(|process| {
                group_of(&process.path()) == Some(group.as_raw_nonzero().get())
                    && !stat(process.path()).unwrap_or_default().contains(") Z ")
            })
        };
        assert!(alive());
        end_group(group, &folder.join("elsewhere"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(alive(), "a group of somebody else");
        end_group(group, &folder);
        for _ in 0..200 {
            if !alive() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the group still runs");
    }

    #[test]
    fn the_worktree_folder_must_be_absolute() {
        let root = |text: &str| {
            let settings = Settings {
                worktree_root: text.into(),
                ..Settings::default()
            };
            worktree_root(&settings, "/data/worktrees".into())
        };
        assert_eq!(root(" "), Ok("/data/worktrees".into()));
        assert_eq!(root("/srv/w"), Ok("/srv/w".into()));
        assert!(root("w").is_err());
        assert!(root("~/w").unwrap().is_absolute());
    }
}
