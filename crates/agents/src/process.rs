//! Child processes: spawning in their own process group, line framing, stderr
//! tail, killing the whole tree.

use crate::{AgentError, Launch};
use rustix::process::{Pid, Signal, kill_process, kill_process_group};
use std::{
    collections::VecDeque,
    ffi::OsString,
    io,
    path::Path,
    process::{ExitStatus, Stdio},
    sync::{Arc, Mutex, PoisonError},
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

/// A running agent. Dropping it kills the process and its descendants.
pub(crate) struct Process {
    program: String,
    child: Child,
    pid: Option<Pid>,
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
        let mut command = Command::new(&launch.command);
        for name in parent_session_vars(std::env::vars_os().map(|(name, _)| name)) {
            command.env_remove(name);
        }
        let mut child = command
            .args(driver_args)
            .args(&launch.args)
            .envs(&launch.env)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| spawn_error(&launch.command, source))?;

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
            pid: child
                .id()
                .and_then(|id| i32::try_from(id).ok())
                .and_then(Pid::from_raw),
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

    /// Closes stdin, then after `grace` sends SIGTERM, then SIGKILL. Remaining output is dropped.
    pub async fn shutdown(&mut self, grace: Duration) {
        let descendants = self.descendants();
        self.close_stdin.take();
        if !self.exits_within(grace).await {
            if let Some(pid) = self.pid {
                let _ = kill_process_group(pid, Signal::TERM);
            }
            if !self.exits_within(TERM_GRACE).await {
                self.kill();
                self.exits_within(TERM_GRACE).await;
            }
        }
        descendants.iter().for_each(ProcessId::kill);
    }

    /// Kills the process group and every descendant that left it.
    pub fn kill(&self) {
        let descendants = self.descendants();
        if let Some(pid) = self.pid {
            let _ = kill_process_group(pid, Signal::KILL);
        }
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
        if let Some(pid) = self.pid {
            let _ = kill_process_group(pid, Signal::KILL);
        }
    }

    fn descendants(&self) -> Vec<ProcessId> {
        match (self.pid, self.status) {
            (Some(pid), None) => descendants(pid.as_raw_nonzero().get()),
            _ => Vec::new(),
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

fn spawn_error(command: &str, source: io::Error) -> AgentError {
    // A script whose interpreter is missing is "not found" too, though the file is there.
    let missing = source.kind() == io::ErrorKind::NotFound && !Path::new(command).is_file();
    if missing {
        AgentError::NotFound(command.to_owned())
    } else {
        AgentError::Spawn {
            command: command.to_owned(),
            source,
        }
    }
}

fn program_name(command: &str) -> String {
    Path::new(command).file_name().map_or_else(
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

/// A process that cannot be confused with a later one reusing its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ProcessId {
    pid: i32,
    started: u64,
}

impl ProcessId {
    pub fn new(pid: i32, stat: &Stat) -> Self {
        let started = stat.started;
        Self { pid, started }
    }

    pub fn pid(&self) -> i32 {
        self.pid
    }

    pub fn kill(&self) {
        if stat(self.pid).is_some_and(|stat| stat.started == self.started)
            && let Some(pid) = Pid::from_raw(self.pid)
        {
            let _ = kill_process(pid, Signal::KILL);
        }
    }
}

/// Everything started below `root`. Agents run commands in their own sessions, which
/// signals to the process group miss. Empty where there is no `/proc`.
pub(crate) fn descendants(root: i32) -> Vec<ProcessId> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let all: Vec<(ProcessId, i32)> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter_map(|pid| stat(pid).map(|stat| (ProcessId::new(pid, &stat), stat.parent)))
        .collect();
    let mut found = Vec::new();
    let mut parents = vec![root];
    while let Some(wanted) = parents.pop() {
        for &(process, parent) in &all {
            if parent == wanted {
                found.push(process);
                parents.push(process.pid);
            }
        }
    }
    found
}

/// What the system says about a process.
pub(crate) struct Stat {
    pub parent: i32,
    pub session: i32,
    started: u64,
}

pub(crate) fn stat(pid: i32) -> Option<Stat> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name sits between parentheses and may contain anything, spaces included.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    Some(Stat {
        parent: fields.nth(1)?.parse().ok()?,
        session: fields.nth(1)?.parse().ok()?,
        started: fields.nth(15)?.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::Driver;

    fn shell(script: &str) -> Launch {
        Launch {
            driver: Driver::Claude,
            command: "sh".into(),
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
        assert!(text.contains("exit status: 3"), "{text}");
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
        ProcessId {
            pid,
            started: stat(pid).unwrap().started,
        }
        .kill();
    }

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

    #[tokio::test]
    async fn shutdown_escalates() {
        let mut process = spawn("cat; echo bye");
        process.shutdown(Duration::from_secs(5)).await;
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
