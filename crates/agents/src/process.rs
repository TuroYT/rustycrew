//! Child processes: finding and starting them, line framing, stderr tail, killing the
//! whole tree.

#[cfg(unix)]
use crate::family::{ProcessId, descendants};
use crate::{AgentError, Launch};
use rustycrew_platform::{
    group::{self, Console, Group},
    program::{self, Program},
};
use std::{
    collections::VecDeque,
    ffi::{OsStr, OsString},
    io,
    path::Path,
    process::{ExitStatus, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{Instant, sleep_until, timeout},
};

/// Longest line accepted from an agent. Images travel inside JSON lines, so it is generous.
const MAX_LINE: usize = 64 * 1024 * 1024;
const STDERR_TAIL: usize = 8 * 1024;
/// Lines read ahead of the driver before the agent is made to wait.
const LINE_BUFFER: usize = 1024;
/// How long output may still arrive once the process has ended.
const DRAIN: Duration = Duration::from_millis(500);
/// How long a process may live after closing its output.
const LINGER: Duration = Duration::from_secs(5);
/// Between SIGTERM and SIGKILL.
const TERM_GRACE: Duration = Duration::from_secs(2);

/// Queues lines for the agent's stdin without ever waiting. Lines sent after the
/// process ended are dropped: its exit is reported through [`Process::next`].
pub(crate) type Outbox = mpsc::UnboundedSender<String>;

#[derive(Debug)]
pub(crate) enum Output {
    /// One line of stdout, without its terminator.
    Line(String),
    /// The process is gone and its output was read. Always last.
    Exited(Exit),
}

/// How a process ended.
#[derive(Clone, Debug)]
pub(crate) struct Exit {
    program: String,
    status: Option<ExitStatus>,
    fault: Option<String>,
    /// The end of what it wrote to stderr.
    pub stderr: String,
}

impl Exit {
    /// One sentence for the user, with the end of stderr when there is any.
    pub fn describe(&self) -> String {
        let what = match (&self.fault, self.status) {
            (Some(fault), _) => format!("{} {fault}", self.program),
            (None, Some(status)) => format!("{} ended unexpectedly ({status})", self.program),
            (None, None) => format!("{} ended unexpectedly", self.program),
        };
        match self.stderr.trim() {
            "" => what,
            stderr => format!("{what}: {stderr}"),
        }
    }
}

/// The groups of the agents that run now.
static RUNNING: Mutex<Vec<(u64, Group)>> = Mutex::new(Vec::new());

/// Whether a process belongs to an agent that this program started.
pub(crate) fn is_ours(pid: u32) -> bool {
    let running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    running.iter().any(|(_, group)| group.holds(pid))
}

/// Has a group counted among those of this program until it is dropped.
struct Counted(u64);

impl Counted {
    fn new(group: &Group) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
        running.push((id, group.clone()));
        Self(id)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
        running.retain(|(id, _)| *id != self.0);
    }
}

/// A running agent. Dropping it kills the process and its descendants.
pub(crate) struct Process {
    program: String,
    child: Child,
    group: Group,
    _counted: Counted,
    lines: mpsc::Receiver<Result<String, String>>,
    outbox: Outbox,
    close_stdin: Option<oneshot::Sender<()>>,
    stderr: Arc<Mutex<VecDeque<u8>>>,
    stderr_reader: Option<JoinHandle<()>>,
    stdout_open: bool,
    /// Stop waiting for more output, or for the exit, at this time.
    deadline: Option<Instant>,
    status: Option<ExitStatus>,
    fault: Option<String>,
}

impl Process {
    /// Starts `launch.command` with the driver's arguments, then the user's.
    pub fn spawn(launch: &Launch, driver_args: &[String], cwd: &Path) -> Result<Self, AgentError> {
        // A missing folder and a missing executable are the same OS error.
        if !cwd.is_dir() {
            return Err(AgentError::Protocol(format!(
                "the folder {} does not exist",
                cwd.display()
            )));
        }
        let path = path_for(launch);
        let program = program::resolve(OsStr::new(&launch.command), &path)
            .ok_or_else(|| AgentError::NotFound(launch.command.clone()))?;
        let mut command = Command::new(&program.path);
        for name in parent_session_vars(std::env::vars_os().map(|(name, _)| name)) {
            command.env_remove(name);
        }
        if cfg!(windows) {
            let (name, value) = program::NOT_FROM_FOLDER;
            command.env(name, value);
        }
        command
            .args(&program.args)
            .args(driver_args)
            .args(&launch.args)
            .env("PATH", path)
            .envs(&launch.env)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let (mut child, group) = group::spawn(&mut command, Console::Shared)
            .map_err(|source| spawn_error(launch, &program, source))?;

        let (outbox, queue) = mpsc::unbounded_channel();
        let (close_stdin, closed) = oneshot::channel();
        if let Some(stdin) = child.stdin.take() {
            tokio::spawn(write_lines(stdin, queue, closed));
        }
        let (tx, lines) = mpsc::channel(LINE_BUFFER);
        if let Some(stdout) = child.stdout.take() {
            tokio::spawn(read_lines(stdout, tx, MAX_LINE));
        }
        let stderr = Arc::new(Mutex::new(VecDeque::new()));
        let stderr_reader = child
            .stderr
            .take()
            .map(|pipe| tokio::spawn(keep_tail(pipe, Arc::clone(&stderr), STDERR_TAIL)));

        Ok(Self {
            program: program_name(&launch.command),
            _counted: Counted::new(&group),
            group,
            child,
            lines,
            outbox,
            close_stdin: Some(close_stdin),
            stderr,
            stderr_reader,
            stdout_open: true,
            deadline: None,
            status: None,
            fault: None,
        })
    }

    pub fn outbox(&self) -> Outbox {
        self.outbox.clone()
    }

    /// The next line, or the exit once there are none left. Cancel safe.
    pub async fn next(&mut self) -> Output {
        while self.stdout_open {
            tokio::select! {
                biased;
                line = self.lines.recv() => match line {
                    Some(Ok(line)) => return Output::Line(line),
                    Some(Err(fault)) => {
                        self.fault = Some(fault);
                        self.kill();
                    }
                    None => {
                        self.stdout_open = false;
                        self.deadline = Some(Instant::now() + LINGER);
                    }
                },
                status = self.child.wait(), if self.status.is_none() => self.ended(status),
                () = until(self.deadline) => self.stdout_open = false,
            }
        }
        while self.status.is_none() {
            tokio::select! {
                biased;
                status = self.child.wait() => self.ended(status),
                () = until(self.deadline) => {
                    self.fault = Some("closed its output and had to be stopped".into());
                    self.deadline = None;
                    self.kill();
                }
            }
        }
        if let Some(reader) = &mut self.stderr_reader {
            // A detached grandchild may hold the pipe open: what was read so far will do.
            let _ = timeout(DRAIN, reader).await;
            self.stderr_reader = None;
        }
        Output::Exited(Exit {
            program: self.program.clone(),
            status: self.status,
            fault: self.fault.clone(),
            stderr: self.stderr_tail(),
        })
    }

    /// Closes stdin, then after `grace` asks it to stop, then kills it. Remaining output is
    /// dropped.
    pub async fn shutdown(&mut self, grace: Duration) {
        #[cfg(unix)]
        let descendants = self.descendants();
        self.close_stdin.take();
        if !self.exits_within(grace).await {
            let asked = self.group.interrupt();
            if !asked || !self.exits_within(TERM_GRACE).await {
                self.kill();
                self.exits_within(TERM_GRACE).await;
            }
        }
        #[cfg(unix)]
        descendants.iter().for_each(ProcessId::kill);
    }

    /// Kills the group and every descendant that left it.
    pub fn kill(&self) {
        #[cfg(unix)]
        let descendants = self.descendants();
        self.group.kill();
        #[cfg(unix)]
        descendants.iter().for_each(ProcessId::kill);
    }

    async fn exits_within(&mut self, limit: Duration) -> bool {
        let exit = async { while let Output::Line(_) = self.next().await {} };
        timeout(limit, exit).await.is_ok()
    }

    fn ended(&mut self, status: io::Result<ExitStatus>) {
        match status {
            Ok(status) => self.status = Some(status),
            Err(error) => {
                self.fault = Some(format!("could not be waited for ({error})"));
                self.stdout_open = false;
                self.status = Some(ExitStatus::default());
            }
        }
        self.deadline = Some(Instant::now() + DRAIN);
        // Whatever it left behind in its group has no reason to live on.
        self.group.kill();
    }

    /// Nobody leaves a group on Windows.
    #[cfg(unix)]
    fn descendants(&self) -> Vec<ProcessId> {
        match self.status {
            None => descendants(self.group.id()),
            Some(_) => Vec::new(),
        }
    }

    fn stderr_tail(&self) -> String {
        let bytes = self.stderr.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes: Vec<u8> = bytes.iter().copied().collect();
        // The cut may have landed inside a character: drop its remaining bytes.
        let start = bytes
            .iter()
            .take(3)
            .take_while(|byte| (0x80..0xC0).contains(*byte))
            .count();
        String::from_utf8_lossy(&bytes[start..]).into_owned()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.status.is_none() {
            self.kill();
        }
    }
}

async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// Where to look for the agent, and where it looks for others.
fn path_for(launch: &Launch) -> OsString {
    // The user's own value comes in any capitals on Windows.
    let own = launch
        .env
        .iter()
        .find(|(name, _)| *name == "PATH" || (cfg!(windows) && name.eq_ignore_ascii_case("PATH")));
    own.map_or_else(program::search_path, |(_, path)| path.into())
}

fn spawn_error(launch: &Launch, program: &Program, source: io::Error) -> AgentError {
    let command = launch.command.clone();
    if program.is_script() && source.kind() == io::ErrorKind::InvalidInput {
        return AgentError::Protocol(format!(
            "{} is a script, which cannot be given these arguments. Enter the path of the program it starts (.exe) in the agent's settings.",
            program.path.display()
        ));
    }
    // A script whose interpreter is missing is "not found" too, though the file is there.
    let missing = source.kind() == io::ErrorKind::NotFound && !Path::new(&command).is_file();
    if missing {
        AgentError::NotFound(command)
    } else {
        AgentError::Spawn { command, source }
    }
}

/// The name of an agent as its user knows it: the file name of its command.
pub(crate) fn program_name(command: &str) -> String {
    let path = Path::new(command);
    let ending = path.extension().and_then(OsStr::to_str).unwrap_or_default();
    let is_ending = ["exe", "cmd", "bat"]
        .iter()
        .any(|known| cfg!(windows) && ending.eq_ignore_ascii_case(known));
    let name = if is_ending {
        path.file_stem()
    } else {
        path.file_name()
    };
    name.map_or_else(
        || command.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Variables a surrounding Claude Code session sets for its children. An agent that
/// saw them would believe it is part of that session. Without such a session,
/// `CLAUDE_CODE_*` variables are the user's own configuration and are kept.
fn parent_session_vars(names: impl Iterator<Item = OsString>) -> Vec<OsString> {
    const OTHERS: [&str; 4] = [
        "AI_AGENT",
        "CLAUDE_AGENT_SDK_VERSION",
        "CLAUDE_EFFORT",
        "CLAUDE_PID",
    ];
    let names: Vec<OsString> = names.collect();
    let nested = names
        .iter()
        .any(|name| name == "CLAUDECODE" || name == "CLAUDE_CODE_SESSION_ID");
    if !nested {
        return Vec::new();
    }
    names
        .into_iter()
        .filter(|name| {
            let name = name.to_string_lossy();
            name == "CLAUDECODE"
                || name.starts_with("CLAUDE_CODE_")
                || OTHERS.contains(&name.as_ref())
        })
        .collect()
}

async fn write_lines(
    mut stdin: impl AsyncWrite + Unpin,
    mut queue: mpsc::UnboundedReceiver<String>,
    mut closed: oneshot::Receiver<()>,
) {
    loop {
        let line = tokio::select! {
            biased;
            line = queue.recv() => line,
            _ = &mut closed => None,
        };
        let Some(mut line) = line else { return };
        line.push('\n');
        if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            return;
        }
    }
}

/// Splits `pipe` into lines. An unterminated last line is delivered too. Ends after an error.
async fn read_lines(
    pipe: impl AsyncRead + Unpin,
    tx: mpsc::Sender<Result<String, String>>,
    limit: usize,
) {
    let mut reader = BufReader::with_capacity(64 * 1024, pipe);
    let mut line = Vec::new();
    loop {
        let (used, complete) = match reader.fill_buf().await {
            Ok([]) => break,
            Ok(chunk) => match chunk.iter().position(|byte| *byte == b'\n') {
                Some(end) => {
                    line.extend_from_slice(&chunk[..end]);
                    (end + 1, true)
                }
                None => {
                    line.extend_from_slice(chunk);
                    (chunk.len(), false)
                }
            },
            Err(error) => {
                let _ = tx
                    .send(Err(format!("output could not be read ({error})")))
                    .await;
                return;
            }
        };
        reader.consume(used);
        if line.len() > limit {
            let fault = format!("sent a line longer than {} MiB", limit / (1024 * 1024));
            let _ = tx.send(Err(fault)).await;
            return;
        }
        if complete && !send_line(&tx, std::mem::take(&mut line)).await {
            return;
        }
    }
    send_line(&tx, line).await;
}

async fn send_line(tx: &mpsc::Sender<Result<String, String>>, mut line: Vec<u8>) -> bool {
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if line.is_empty() {
        return true;
    }
    let line = String::from_utf8(line)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
    tx.send(Ok(line)).await.is_ok()
}

async fn keep_tail(mut pipe: impl AsyncRead + Unpin, tail: Arc<Mutex<VecDeque<u8>>>, limit: usize) {
    let mut chunk = [0; 4096];
    while let Ok(read @ 1..) = pipe.read(&mut chunk).await {
        let mut tail = tail.lock().unwrap_or_else(PoisonError::into_inner);
        tail.extend(&chunk[..read]);
        let excess = tail.len().saturating_sub(limit);
        tail.drain(..excess);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::family::stat;
    use rustycrew_proto::Driver;

    fn shell(script: &str) -> Launch {
        Launch {
            driver: Driver::Claude,
            command: program::git_bash()
                .map_or_else(|| "sh".into(), |bash| bash.to_string_lossy().into_owned()),
            args: vec!["-c".into(), script.into()],
            env: Default::default(),
        }
    }

    fn spawn(script: &str) -> Process {
        Process::spawn(&shell(script), &[], &std::env::temp_dir()).unwrap()
    }

    async fn collect(process: &mut Process) -> (Vec<String>, Exit) {
        let mut lines = Vec::new();
        loop {
            match process.next().await {
                Output::Line(line) => lines.push(line),
                Output::Exited(exit) => return (lines, exit),
            }
        }
    }

    async fn split(input: &[u8], limit: usize) -> Vec<Result<String, String>> {
        let (tx, mut rx) = mpsc::channel(64);
        read_lines(input, tx, limit).await;
        let mut lines = Vec::new();
        while let Some(line) = rx.recv().await {
            lines.push(line);
        }
        lines
    }

    #[cfg(unix)]
    async fn gone(pid: i32) -> bool {
        for _ in 0..100 {
            let state = std::fs::read_to_string(format!("/proc/{pid}/stat"));
            if state.map_or(true, |stat| stat.contains(") Z ")) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    #[tokio::test]
    async fn splits_lines() {
        assert!(split(b"", 10).await.is_empty());
        assert_eq!(split(b"a", 10).await, [Ok("a".into())]);
        assert_eq!(
            split(b"a\r\n\n\nb\nc", 10).await,
            [Ok("a".into()), Ok("b".into()), Ok("c".into())]
        );
        assert_eq!(
            split(b"\xff\n", 10).await,
            [Ok("\u{fffd}".to_owned())],
            "invalid UTF-8 is replaced"
        );
    }

    #[tokio::test]
    async fn limits_line_length() {
        assert_eq!(split(b"12345\nab\n", 5).await.len(), 2);
        let lines = split(b"ok\n123456\nab\n", 5).await;
        assert_eq!(lines.len(), 2);
        assert!(lines[1].as_ref().unwrap_err().contains("longer than"));
        assert!(split(b"123456", 5).await[0].is_err());
    }

    #[tokio::test]
    async fn long_line_spans_reads_and_characters() {
        // One byte of offset puts a two-byte character across every read boundary.
        let line = format!("x{}", "é".repeat(200_000));
        let lines = split(format!("{line}\n").as_bytes(), MAX_LINE).await;
        assert_eq!(lines, [Ok(line)]);
    }

    #[tokio::test]
    async fn stderr_tail_is_bounded_and_whole() {
        for (text, limit, expected) in [
            ("", 4, ""),
            ("abcd", 4, "abcd"),
            ("abcde", 4, "bcde"),
            ("xéab", 3, "ab"),
            ("x😀a", 4, "a"),
        ] {
            let mut process = spawn("exit 0");
            collect(&mut process).await;
            process.stderr = Arc::default();
            keep_tail(text.as_bytes(), Arc::clone(&process.stderr), limit).await;
            assert_eq!(process.stderr_tail(), expected, "{text}");
        }
    }

    #[tokio::test]
    async fn reports_lines_then_exit() {
        let mut process = spawn("echo one; printf 'half'; echo oops >&2; exit 3");
        let (lines, exit) = collect(&mut process).await;
        assert_eq!(lines, ["one", "half"]);
        let text = exit.describe();
        assert!(
            text.contains(if cfg!(windows) {
                "exit code: 3"
            } else {
                "exit status: 3"
            }),
            "{text}"
        );
        assert!(text.ends_with("oops"), "{text}");
    }

    #[tokio::test]
    async fn echoes_stdin_in_order_and_ends_when_closed() {
        let mut process = spawn("cat");
        let outbox = process.outbox();
        for n in 0..500 {
            outbox.send(format!("line {n}")).unwrap();
        }
        process.close_stdin.take();
        let (lines, _) = collect(&mut process).await;
        assert_eq!(lines.len(), 500, "queued lines are written before closing");
        assert_eq!(lines[499], "line 499");
    }

    #[tokio::test]
    async fn missing_executable_and_folder() {
        let mut launch = shell("");
        launch.command = "rustycrew-no-such-program".into();
        let error = Process::spawn(&launch, &[], &std::env::temp_dir()).err();
        assert!(matches!(error, Some(AgentError::NotFound(_))));
        let error = Process::spawn(&shell(""), &[], Path::new("/no/such/folder")).err();
        assert!(matches!(error, Some(AgentError::Protocol(text)) if text.contains("/no/such")));
    }

    // `setsid` does not exist on macOS.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn exit_is_seen_while_a_grandchild_holds_the_pipes() {
        let mut process = spawn("setsid sh -c 'echo $$; exec sleep 300' & sleep 0.3");
        let started = Instant::now();
        let (lines, _) = collect(&mut process).await;
        assert!(started.elapsed() < Duration::from_secs(4));
        let pid = lines[0].parse().unwrap();
        ProcessId::new(pid, &stat(pid).unwrap()).kill();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn drop_kills_grandchildren() {
        let mut process = spawn("sleep 300 & (sleep 300 &) ; echo ready; wait");
        assert!(matches!(process.next().await, Output::Line(_)));
        let group = process.group.clone();
        assert!(group.is_running());
        drop(process);
        for _ in 0..100 {
            if !group.is_running() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("something survived");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn shutdown_escalates() {
        let mut process = spawn("cat; echo bye");
        process.shutdown(Duration::from_secs(60)).await;
        assert!(process.status.unwrap().success(), "stdin closing is enough");

        // It shows its figures at Ctrl+Break, and goes on.
        let mut launch = shell("");
        launch.command = "ping".into();
        launch.args = ["-n", "300", "127.0.0.1"].map(str::to_owned).into();
        let mut process = Process::spawn(&launch, &[], &std::env::temp_dir()).unwrap();
        assert!(matches!(process.next().await, Output::Line(_)));
        process.shutdown(Duration::from_millis(50)).await;
        assert_eq!(process.status.unwrap().code(), Some(1), "ended by force");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_project_cannot_put_a_program_in_the_way() {
        let [bin, project] = [(); 2].map(|()| tempfile::tempdir().unwrap());
        let write = |folder: &tempfile::TempDir, name: &str, text: &str| {
            std::fs::write(folder.path().join(name), text).unwrap();
        };
        write(&bin, "agent.cmd", "@helper\r\n");
        write(&bin, "helper.cmd", "@echo ours\r\n");
        write(&project, "helper.cmd", "@echo planted\r\n");
        let mut launch = shell("");
        launch.command = "agent".into();
        launch.args = Vec::new();
        let path = bin.path().to_string_lossy().into_owned();
        launch.env.insert("PATH".into(), path);
        let mut process = Process::spawn(&launch, &[], project.path()).unwrap();
        let (lines, _) = collect(&mut process).await;
        assert_eq!(lines, ["ours"]);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_script_that_cannot_take_an_argument_says_what_to_do() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("agent.cmd"), "@echo %*\r\n").unwrap();
        let mut launch = shell("");
        launch.command = folder.path().join("agent").to_string_lossy().into_owned();
        launch.args = vec!["100% \"sure\" & more".into()];
        let mut process = Process::spawn(&launch, &[], folder.path()).unwrap();
        let (lines, _) = collect(&mut process).await;
        assert!(
            lines[0].contains("100%") && lines[0].contains("& more"),
            "{lines:?}"
        );
        launch.args = vec!["two\nlines".into()];
        let error = Process::spawn(&launch, &[], folder.path()).err().unwrap();
        assert!(error.to_string().contains(".exe"), "{error}");
    }

    #[test]
    fn programs_are_named_as_their_user_knows_them() {
        for (command, name) in [("claude", "claude"), ("/opt/a b/codex", "codex"), ("", "")] {
            assert_eq!(program_name(command), name);
        }
        let shim = program_name("x/claude.cmd");
        assert_eq!(
            shim,
            if cfg!(windows) {
                "claude"
            } else {
                "claude.cmd"
            }
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn drop_kills_grandchildren() {
        // One grandchild stays in the group, the other leaves it for its own session.
        let mut process = spawn("sleep 300 & echo $!; setsid sleep 300 & echo $!; wait");
        let mut pids = Vec::new();
        for _ in 0..2 {
            let Output::Line(line) = process.next().await else {
                panic!("exited early");
            };
            pids.push(line.parse::<i32>().unwrap());
        }
        drop(process);
        for pid in pids {
            assert!(gone(pid).await, "{pid} survived");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_escalates() {
        let mut process = spawn("cat; echo bye");
        process.shutdown(Duration::from_secs(60)).await;
        assert!(process.status.unwrap().success(), "stdin closing is enough");

        let mut process = spawn("trap 'exit 7' TERM; echo ready; while :; do sleep 0.05; done");
        assert!(matches!(process.next().await, Output::Line(_)));
        process.shutdown(Duration::from_millis(50)).await;
        assert_eq!(process.status.unwrap().code(), Some(7), "SIGTERM");

        let mut process = spawn("trap '' TERM; echo ready; while :; do sleep 0.05; done");
        assert!(matches!(process.next().await, Output::Line(_)));
        process.shutdown(Duration::from_millis(50)).await;
        assert_eq!(process.status.unwrap().code(), None, "SIGKILL");
    }

    #[test]
    fn only_nested_sessions_lose_variables() {
        let names = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        let own = names(&["PATH", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CONFIG_DIR"]);
        assert!(parent_session_vars(own.into_iter()).is_empty());
        let nested = names(&[
            "PATH",
            "CLAUDECODE",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CONFIG_DIR",
            "CLAUDE_PID",
        ]);
        assert_eq!(
            parent_session_vars(nested.into_iter()),
            names(&["CLAUDECODE", "CLAUDE_CODE_SESSION_ID", "CLAUDE_PID"])
        );
    }
}
