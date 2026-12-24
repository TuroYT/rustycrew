//! Where a thread works: the project folder, or a git worktree made for it.

use super::{Engine, Reply, actor::Actor, invalid};
use crate::{
    Shared,
    util::{internal, now},
};
use rustix::process::{Pid, Signal, kill_process_group};
use rustycrew_agents::AgentEvent;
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
const SETUP_LIMIT: Duration = Duration::from_secs(20 * 60);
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
}

/// Creates the worktree of a thread, on a new branch named after its title.
pub(super) async fn create(app: &Shared, thread: &Thread) -> Result<Created, String> {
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

    // Two threads with the same title must not choose the same free name.
    let lock = app.engine.worktrees.get(&project.path);
    let _alone = lock.lock().await;
    let name = slug(&thread.title);
    let mut taken = Taken::read(&repo).await?;
    for number in 1..=MAX_SUFFIX {
        let name = match number {
            1 => name.clone(),
            _ => format!("{name}-{number}"),
        };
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

/// Runs setup commands one after the other, each shown as a tool row. A failure is told
/// and does not stop the next one.
pub(super) async fn set_up(
    turn: TurnId,
    commands: Vec<ProjectAction>,
    shell: String,
    folder: PathBuf,
    rows: mpsc::Sender<AgentEvent>,
) {
    for (index, action) in commands.into_iter().enumerate() {
        let key = format!("setup:{turn}:{index}");
        let mut call = ToolCall {
            name: "Setup".into(),
            kind: ToolKind::Command,
            title: action.command.clone(),
            status: ToolStatus::Running,
            input: serde_json::json!({ "command": action.command, "description": action.name }),
            output: String::new(),
            output_truncated: false,
            exit_code: None,
            changes: Vec::new(),
            ended_at: None,
        };
        // Sending fails only when the thread is gone, and this future with it.
        let _ = rows.send(row(&key, &call)).await;
        let ended = run(&action.command, &shell, &folder, &key, &mut call, &rows).await;
        call.ended_at = Some(now());
        call.exit_code = ended.as_ref().ok().copied();
        let problem = match ended {
            Ok(0) => None,
            Ok(code) => Some(format!("ended with code {code}")),
            Err(problem) => Some(problem),
        };
        call.status = match problem {
            None => ToolStatus::Completed,
            Some(_) => ToolStatus::Failed,
        };
        let _ = rows.send(row(&key, &call)).await;
        if let Some(problem) = problem {
            let body = ItemBody::Notice {
                level: NoticeLevel::Warning,
                text: format!("The setup command “{}” {problem}.", action.name),
            };
            let _ = rows
                .send(AgentEvent::Item {
                    key: format!("{key}:problem"),
                    parent: None,
                    body,
                })
                .await;
        }
    }
}

fn row(key: &str, call: &ToolCall) -> AgentEvent {
    AgentEvent::Item {
        key: key.to_owned(),
        parent: None,
        body: ItemBody::Tool(call.clone()),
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

/// Returns the exit code, or what went wrong.
async fn run(
    command: &str,
    shell: &str,
    folder: &Path,
    key: &str,
    call: &mut ToolCall,
    rows: &mpsc::Sender<AgentEvent>,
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
    let (pieces, mut output) = mpsc::channel(64);
    if let Some(pipe) = child.stdout.take() {
        tokio::spawn(read_text(pipe, pieces.clone()));
    }
    if let Some(pipe) = child.stderr.take() {
        tokio::spawn(read_text(pipe, pieces));
    }

    let mut deadline = Instant::now() + SETUP_LIMIT;
    let mut status = None;
    loop {
        tokio::select! {
            biased;
            piece = output.recv() => match piece {
                Some(text) => {
                    call.output.push_str(&text);
                    super::limits::output(call);
                    let _ = rows.send(AgentEvent::Append { key: key.to_owned(), text }).await;
                }
                None => break,
            },
            ended = child.wait(), if status.is_none() => {
                status = Some(ended);
                // A process left in the background may hold the pipes open.
                deadline = Instant::now() + DRAIN;
            }
            () = tokio::time::sleep_until(deadline) => break,
        }
    }
    let ended = match status {
        Some(ended) => ended,
        None => timeout_at(deadline, child.wait())
            .await
            .map_err(|_| format!("was stopped after {} minutes", SETUP_LIMIT.as_secs() / 60))?,
    };
    group.0 = None;
    let ended = ended.map_err(|error| format!("could not be waited for ({error})"))?;
    ended.code().ok_or_else(|| "was killed".to_owned())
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
}

/// Removes what a deleted thread leaves in its repository.
pub(super) struct Cleanup {
    pub project: Option<Project>,
    pub thread: ThreadId,
    /// The worktree to remove with its uncommitted changes, as the user asked.
    pub worktree: Option<String>,
}

impl Cleanup {
    pub async fn run(self) -> Reply<()> {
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
        let dropped = timeout(Duration::from_secs(30), repo.drop_checkpoints(&self.thread)).await;
        if !matches!(dropped, Ok(Ok(()))) {
            tracing::warn!(thread = %self.thread, "could not remove the checkpoints of a deleted thread");
        }
        Ok(())
    }
}

impl Actor {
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
