//! Runs `git`, `gh` and `ssh` with a timeout, bounded output and no way to prompt.

use crate::lines::Lines;
use crate::text;
use crate::{GitError, Result};
use rustycrew_platform::group::{self, Console, Group};
use rustycrew_platform::program::{self, Program};
use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::watch;
use tokio::time::{Instant, sleep_until, timeout};

pub(crate) const QUICK: Duration = Duration::from_secs(60);
pub(crate) const SLOW: Duration = Duration::from_secs(10 * 60);
pub(crate) const CLONE: Duration = Duration::from_secs(60 * 60);

const GIT: &str = "git";
const STDOUT_LIMIT: usize = 512 * 1024 * 1024;
const STDERR_KEPT: usize = 64 * 1024;
/// A hook may leave a daemon behind that keeps the pipes open after git has exited.
const PIPE_GRACE: Duration = Duration::from_millis(500);
const STOP_GRACE: Duration = Duration::from_secs(3);

/// What a long run reports while it goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Update<'a> {
    /// The step that starts, e.g. `Pushing`.
    Step(&'a str),
    /// The latest line a program printed, e.g. `Writing objects:  40% (12/30)`.
    Line(&'a str),
}

type Report = Arc<dyn Fn(Update<'_>) + Send + Sync>;

/// Follows a run and can stop it. The default one does neither.
#[derive(Clone, Default)]
pub struct Watch {
    report: Option<Report>,
    stop: Option<watch::Receiver<bool>>,
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch")
            .field("report", &self.report.is_some())
            .field("stop", &self.stop.is_some())
            .finish()
    }
}

impl Watch {
    /// `stop` turns true to stop the run: its program is ended and the run fails with
    /// [`GitError::Cancelled`].
    pub fn new(
        report: impl Fn(Update<'_>) + Send + Sync + 'static,
        stop: watch::Receiver<bool>,
    ) -> Self {
        Self {
            report: Some(Arc::new(report)),
            stop: Some(stop),
        }
    }

    /// Tells that a new step of the run begins.
    pub fn step(&self, step: &str) {
        if let Some(report) = &self.report {
            report(Update::Step(step));
        }
    }

    /// Returns once a stop was asked, and never when no one can ask.
    async fn stopped(&self) {
        match self.stop.clone() {
            Some(mut stop) => {
                if stop.wait_for(|stopped| *stopped).await.is_ok() {
                    return;
                }
                std::future::pending::<()>().await;
            }
            None => std::future::pending::<()>().await,
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(|stop| *stop.borrow())
    }
}

/// Set when the server is started from a hook, an alias or an editor terminal. They would
/// point git at another repository, change its output, or make `gh` print its tokens.
const UNSET: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_QUARANTINE_PATH",
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
    "GIT_EXTERNAL_DIFF",
    "GIT_DIFF_OPTS",
    "GIT_ATTR_SOURCE",
    "GIT_AUTHOR_DATE",
    "GIT_COMMITTER_DATE",
    "GH_REPO",
    "GH_DEBUG",
    "GH_FORCE_TTY",
    "CLICOLOR_FORCE",
];

pub(crate) struct Run {
    program: OsString,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    dir: PathBuf,
    stdin: Vec<u8>,
    timeout: Duration,
    limit: usize,
    watch: Watch,
}

pub(crate) struct Output {
    /// `None` when a signal ended the process.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
    /// stdout went over the limit and the process was stopped.
    pub truncated: bool,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }
}

impl Run {
    pub fn new(program: impl Into<OsString>, dir: &Path) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            dir: dir.to_owned(),
            stdin: Vec::new(),
            timeout: QUICK,
            limit: STDOUT_LIMIT,
            watch: Watch::default(),
        }
    }

    /// Reports the lines the program prints on stderr, and ends it when asked to.
    pub fn watched(mut self, watch: &Watch) -> Self {
        self.watch = watch.clone();
        self
    }

    pub fn git(dir: &Path) -> Self {
        let run = Self::new(GIT, dir);
        if cfg!(windows) {
            // Paths of any length, and no helper that would stay behind and hold the folder.
            return run
                .args(["-c", "core.longpaths=true"])
                .args(["-c", "core.fsmonitor=false"]);
        }
        run
    }

    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<A: Into<OsString>>(mut self, args: impl IntoIterator<Item = A>) -> Self {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Every `git` that this program starts leaves the hooks alone: with a relative
    /// `core.hooksPath`, a branch brings its own, and they would run while it is checked out.
    /// `git_dir` is absolute.
    pub fn without_hooks(self, git_dir: &Path) -> Self {
        // Nothing can be inside a file. `/dev/null` would be a folder of the drive on Windows.
        let nowhere = git_dir.join("HEAD");
        let mut settings = vec![("core.hooksPath", nowhere.into_os_string())];
        settings.extend(
            [
                "hook.post-checkout.enabled",
                "hook.post-merge.enabled",
                "hook.post-index-change.enabled",
                "hook.reference-transaction.enabled",
            ]
            .map(|key| (key, "false".into())),
        );
        let inherited = std::env::var("GIT_CONFIG_COUNT").ok();
        let added = after_inherited(inherited.as_deref(), settings);
        added
            .into_iter()
            .fold(self, |run, (key, value)| run.env(key, value))
    }

    pub fn stdin(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.stdin = input.into();
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn limit(mut self, bytes: usize) -> Self {
        self.limit = bytes;
        self
    }

    /// stdout of a run that must succeed.
    pub async fn stdout(self) -> Result<Vec<u8>> {
        let command = self.describe();
        let output = self.output().await?;
        if output.ok() {
            Ok(output.stdout)
        } else {
            Err(failure(command, &output))
        }
    }

    /// stdout as one line of text.
    pub async fn line(self) -> Result<String> {
        let stdout = self.stdout().await?;
        Ok(String::from_utf8_lossy(&stdout).trim().to_owned())
    }

    /// One line of text, or `None` when git exits with 1, its way to say "no".
    pub async fn maybe_line(self) -> Result<Option<String>> {
        let command = self.describe();
        let output = self.output().await?;
        match output.code {
            Some(0) => Ok(Some(
                String::from_utf8_lossy(&output.stdout).trim().to_owned(),
            )),
            Some(1) => Ok(None),
            _ => Err(failure(command, &output)),
        }
    }

    /// Whatever the exit code is.
    pub async fn output(self) -> Result<Output> {
        if self.watch.is_stopped() {
            return Err(GitError::Cancelled);
        }
        #[cfg(windows)]
        let started = std::time::SystemTime::now();
        let (mut child, group) = self.spawn().await?;
        let report = self.watch.report.as_deref();
        let work = timeout(
            self.timeout,
            pump(&mut child, &self.stdin, self.limit, report),
        );
        let finished = tokio::select! {
            finished = work => Some(finished),
            () = self.watch.stopped() => None,
        };
        let result = match finished {
            Some(Ok(Ok(mut output))) => {
                if output.truncated {
                    stop(&mut child, &group).await;
                }
                output.stderr = text::redact(&output.stderr);
                Ok(output)
            }
            Some(Ok(Err(error))) => {
                stop(&mut child, &group).await;
                Err(error.into())
            }
            Some(Err(_)) => {
                stop(&mut child, &group).await;
                Err(GitError::Timeout(self.describe()))
            }
            None => {
                stop(&mut child, &group).await;
                Err(GitError::Cancelled)
            }
        };
        #[cfg(windows)]
        if self.program == GIT && matches!(result, Err(GitError::Timeout(_) | GitError::Cancelled))
        {
            drop_lock(&self.dir, started).await;
        }
        result
    }

    async fn spawn(&self) -> Result<(Child, Group)> {
        let program = self.find().ok_or_else(|| self.missing())?;
        let mut command = Command::new(&program.path);
        command
            .args(&program.args)
            .args(&self.args)
            .current_dir(&self.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for key in UNSET {
            command.env_remove(key);
        }
        no_prompts(&mut command);
        if program.is_script() {
            let (name, value) = program::NOT_FROM_FOLDER;
            command.env(name, value);
        }
        // What was installed since this server started is found too.
        #[cfg(windows)]
        command.env("PATH", program::search_path());
        #[cfg(test)]
        command
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command.envs(self.env.iter().map(|(key, value)| (key, value)));

        match group::spawn(&mut command, Console::Shared) {
            Ok(started) => Ok(started),
            // A missing working directory gives the same error as a missing program.
            Err(_) if !tokio::fs::try_exists(&self.dir).await.unwrap_or(true) => {
                Err(GitError::Invalid(format!(
                    "The folder {} no longer exists.",
                    self.dir.display()
                )))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Err(self.missing()),
            Err(error) => Err(error.into()),
        }
    }

    /// On Unix the system looks for the name by itself.
    fn find(&self) -> Option<Program> {
        let own = self.env.iter().find(|(name, _)| name == "PATH");
        if cfg!(windows) && own.is_none() && self.program == GIT {
            return program::resolve(&program::git(), OsStr::new(""));
        }
        let path = own.map_or_else(program::search_path, |(_, path)| path.clone());
        program::resolve(&self.program, &path)
    }

    fn missing(&self) -> GitError {
        if self.program == GIT {
            return GitError::NoGit;
        }
        let name = self.program.to_string_lossy();
        std::io::Error::new(ErrorKind::NotFound, format!("{name} is not installed")).into()
    }

    /// The command for messages and logs, without its `-c` settings.
    pub fn describe(&self) -> String {
        let mut words = vec![self.program.to_string_lossy().into_owned()];
        let mut args = self.args.iter();
        while let Some(arg) = args.next() {
            if arg == "-c" && self.program == GIT {
                args.next();
            } else {
                // One by one: joined, a quote or a space in an address looks like its end.
                words.push(text::redact_url(&arg.to_string_lossy()));
            }
        }
        text::cut(&words.join(" "), 300).to_owned()
    }
}

/// The variables that give settings to git, after those this server was started with.
fn after_inherited(
    count: Option<&str>,
    settings: Vec<(&str, OsString)>,
) -> Vec<(String, OsString)> {
    let first = count
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0usize);
    let total = first + settings.len();
    let mut all = vec![("GIT_CONFIG_COUNT".to_owned(), total.to_string().into())];
    for (at, (key, value)) in (first..).zip(settings) {
        all.push((format!("GIT_CONFIG_KEY_{at}"), key.into()));
        all.push((format!("GIT_CONFIG_VALUE_{at}"), value));
    }
    all
}

pub(crate) fn failure(command: String, output: &Output) -> GitError {
    let mut message = text::useful(&output.stderr);
    if message.is_empty() {
        message = text::useful(&text::redact(&String::from_utf8_lossy(&output.stdout)));
    }
    if message.is_empty() {
        message = match output.code {
            Some(code) => format!("`{command}` failed with exit code {code}."),
            None => format!("`{command}` was killed."),
        };
    }
    GitError::Failed { command, message }
}

fn no_prompts(command: &mut Command) {
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_EDITOR", ":")
        // English messages without touching the character set hooks run with.
        .env("LANGUAGE", "en")
        .env("GCM_INTERACTIVE", "never")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "cat")
        .env("NO_COLOR", "1");
    // Lets a headless machine keep a helper that answers by itself.
    if std::env::var_os("RUSTYCREW_KEEP_ASKPASS").is_none_or(|value| value.is_empty()) {
        // ssh would otherwise ask on the terminal the server was started from.
        command
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "false")
            .env("SSH_ASKPASS_REQUIRE", "force");
    }
}

/// Feeds stdin and drains both outputs together, so that no pipe can fill up and block.
async fn pump(
    child: &mut Child,
    input: &[u8],
    limit: usize,
    report: Option<&(dyn Fn(Update<'_>) + Send + Sync)>,
) -> std::io::Result<Output> {
    let mut unfinished = Lines::default();
    let mut say = |line: &str| {
        if let Some(report) = report {
            report(Update::Line(line));
        }
    };
    let mut stdin = child.stdin.take();
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let mut written = 0;
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut out_chunk = vec![0; 64 * 1024];
    let mut err_chunk = vec![0; 8 * 1024];
    let mut code = None;
    let mut deadline = None;
    let mut truncated = false;

    while deadline.is_none() || stdout.is_some() || stderr.is_some() {
        if written == input.len() {
            stdin = None;
        }
        tokio::select! {
            // Pipes come first: what the child wrote before exiting is always collected.
            biased;
            count = read_some(&mut stdout, &mut out_chunk), if stdout.is_some() => match count? {
                0 => stdout = None,
                count => {
                    let room = limit - out.len();
                    out.extend_from_slice(&out_chunk[..count.min(room)]);
                    if count > room {
                        truncated = true;
                        break;
                    }
                }
            },
            count = read_some(&mut stderr, &mut err_chunk), if stderr.is_some() => match count? {
                0 => {
                    stderr = None;
                    unfinished.finish(&mut say);
                }
                count => {
                    if report.is_some() {
                        unfinished.push(&err_chunk[..count], &mut say);
                    }
                    err.extend_from_slice(&err_chunk[..count]);
                    if err.len() > 2 * STDERR_KEPT {
                        err.drain(..err.len() - STDERR_KEPT);
                    }
                }
            },
            result = write_some(&mut stdin, &input[written..]), if stdin.is_some() => match result {
                Ok(count) => written += count,
                // The child stopped reading; its exit code tells whether that is a problem.
                Err(_) => stdin = None,
            },
            status = child.wait(), if deadline.is_none() => {
                code = status?.code();
                stdin = None;
                written = input.len();
                deadline = Some(Instant::now() + PIPE_GRACE);
            }
            () = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => break,
        }
    }
    Ok(Output {
        code,
        stdout: out,
        stderr: String::from_utf8_lossy(&err).into_owned(),
        truncated,
    })
}

async fn write_some(
    pipe: &mut Option<tokio::process::ChildStdin>,
    bytes: &[u8],
) -> std::io::Result<usize> {
    match pipe {
        Some(pipe) => pipe.write(bytes).await,
        None => Ok(0),
    }
}

async fn read_some<R: AsyncReadExt + Unpin>(
    pipe: &mut Option<R>,
    chunk: &mut [u8],
) -> std::io::Result<usize> {
    match pipe {
        Some(pipe) => pipe.read(chunk).await,
        None => Ok(0),
    }
}

/// Asks first: git then removes its lock files. Hooks and helpers are in the same group.
async fn stop(child: &mut Child, group: &Group) {
    if group.interrupt() && timeout(STOP_GRACE, child.wait()).await.is_ok() {
        group.kill();
        return;
    }
    group.kill();
    if let Err(error) = child.kill().await {
        tracing::warn!(%error, "could not stop a child process");
    }
}

/// Removes the lock of the index that a stopped git left behind: on Windows it has no time
/// to do so, and every later command would refuse to work. One that was there before it
/// started is not its own, and neither may be one that another git could have made.
#[cfg(windows)]
async fn drop_lock(dir: &Path, started: std::time::SystemTime) {
    let question = ["rev-parse", "--absolute-git-dir"];
    let Ok(folder) = Box::pin(Run::git(dir).args(question).line()).await else {
        return;
    };
    let lock = Path::new(&folder).join("index.lock");
    // Another git may hold it for a moment: what is left after that belongs to nobody.
    for _ in 0..20 {
        // Not when it was created: a file gets the time of the last one of its name.
        let made = lock.metadata().and_then(|found| found.modified());
        let Some(made) = made.ok().filter(|made| *made >= started) else {
            return;
        };
        if !group::runs_since_before("git.exe", made) {
            if let Err(error) = tokio::fs::remove_file(&lock).await {
                tracing::warn!(%error, "could not remove the lock of a stopped git");
            }
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Runs to the end even when the caller goes away, so that a closed browser tab cannot
/// leave a restore or a commit half done.
pub(crate) async fn finish<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    match tokio::spawn(work).await {
        Ok(result) => result,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => Err(GitError::Invalid("The server is shutting down.".into())),
    }
}

/// Runs file system work off the async threads.
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => Err(GitError::Invalid("The server is shutting down.".into())),
    }
}

/// Prefix for commands that must leave no trace: no hook, no maintenance, no reflog, and
/// none of the settings that make git trust stale information about files.
pub(crate) fn silent(dir: &Path) -> Run {
    const SETTINGS: &[&str] = &[
        "core.hooksPath=/dev/null",
        "hook.post-index-change.enabled=false",
        "hook.reference-transaction.enabled=false",
        "gc.auto=0",
        "maintenance.auto=false",
        "core.logAllRefUpdates=false",
        "core.fsmonitor=false",
        "core.splitIndex=false",
        "core.sparseCheckout=false",
        "index.sparse=false",
        if cfg!(windows) {
            // The disk does not know which files are programs.
            "core.fileMode=false"
        } else {
            "core.fileMode=true"
        },
        "core.checkStat=default",
        "core.trustctime=true",
        "core.ignoreStat=false",
        "core.safecrlf=false",
    ];
    SETTINGS.iter().fold(Run::git(dir), |run, setting| {
        run.arg(OsStr::new("-c")).arg(*setting)
    })
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn settings_come_after_the_inherited_ones() {
        let names = |count| {
            let added = after_inherited(count, vec![("a.b", "1".into()), ("c.d", "2".into())]);
            let text = added.into_iter().map(|(key, value)| {
                let value = value.into_string().unwrap();
                format!("{}={value}", key.trim_start_matches("GIT_CONFIG_"))
            });
            text.collect::<Vec<_>>().join(" ")
        };
        let alone = "COUNT=2 KEY_0=a.b VALUE_0=1 KEY_1=c.d VALUE_1=2";
        for count in [None, Some("0"), Some(""), Some("many"), Some("-1")] {
            assert_eq!(names(count), alone, "{count:?}");
        }
        assert_eq!(
            names(Some("3")),
            "COUNT=5 KEY_3=a.b VALUE_3=1 KEY_4=c.d VALUE_4=2"
        );
    }
}
