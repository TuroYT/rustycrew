//! The shell process, its pty and the three threads around it.

use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use rustycrew_platform::{
    accept_ctrl_c,
    program::{Program, search_path},
    shell::Shell,
};
use tokio::sync::broadcast;

use crate::{
    Attachment, RETAINED_BYTES, TermError, TermEvent, TermSpec, leader::Leader, ring::Ring,
};

/// Events a receiver may fall behind by before it has to attach again.
const EVENT_BACKLOG: usize = 1024;
const READ_CHUNK: usize = 16 * 1024;
/// Input accepted but not yet written to the pty.
const MAX_QUEUED_INPUT: usize = 4 * 1024 * 1024;
/// How long output that is still in flight may take to arrive after the shell exited.
const DRAIN_GRACE: Duration = Duration::from_millis(250);
const KILL_DELAY: Duration = Duration::from_secs(2);
const KILL_POLL: Duration = Duration::from_millis(25);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct State {
    ring: Ring,
    exit: Option<i32>,
}

/// What the reader, the waiter and the attached clients share.
///
/// Output is appended to the ring and broadcast under one lock, and `attach` reads the ring
/// and subscribes under that same lock. That is what makes the hand-over gapless.
pub(crate) struct Shared {
    state: Mutex<State>,
    events: broadcast::Sender<TermEvent>,
}

impl Shared {
    fn new() -> Self {
        Self {
            state: Mutex::new(State {
                ring: Ring::new(RETAINED_BYTES),
                exit: None,
            }),
            events: broadcast::channel(EVENT_BACKLOG).0,
        }
    }

    pub(crate) fn attach(&self) -> Attachment {
        let state = lock(&self.state);
        let (offset, retained) = state.ring.snapshot();
        Attachment {
            offset,
            retained,
            events: self.events.subscribe(),
            exit_code: state.exit,
        }
    }

    pub(crate) fn exit_code(&self) -> Option<i32> {
        lock(&self.state).exit
    }

    /// Returns false once the shell is gone, so the reader can stop.
    fn push_output(&self, data: &[u8]) -> bool {
        let mut state = lock(&self.state);
        if state.exit.is_some() || data.is_empty() {
            return state.exit.is_none();
        }
        let offset = state.ring.push(data);
        // No receiver is not an error: the terminal runs on without anyone watching.
        let _ = self.events.send(TermEvent::Output {
            offset,
            data: data.into(),
        });
        true
    }

    fn finish(&self, code: i32) {
        let mut state = lock(&self.state);
        if state.exit.is_none() {
            state.exit = Some(code);
            let _ = self.events.send(TermEvent::Exited { code });
        }
    }
}

pub(crate) struct Inner {
    pub(crate) shared: Arc<Shared>,
    input: mpsc::Sender<Vec<u8>>,
    queued: Arc<AtomicUsize>,
    /// Gone once the terminal was closed.
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    leader: Arc<Leader>,
    closing: AtomicBool,
}

impl Inner {
    pub(crate) fn start(spec: TermSpec) -> Result<Self, TermError> {
        let shell = Shell::choose(&spec.shell);
        let args = shell.interactive_args().iter().map(Into::into).collect();
        let path = shell.program;
        Self::run(spec, Program { path, args })
    }

    pub(crate) fn run(spec: TermSpec, program: Program) -> Result<Self, TermError> {
        if !spec.cwd.is_dir() {
            return Err(TermError::Spawn(format!(
                "the folder {} does not exist",
                spec.cwd.display()
            )));
        }
        let failed = |reason: &dyn std::fmt::Display| {
            let (program, folder) = (program.path.display(), spec.cwd.display());
            TermError::Spawn(format!("{program} in {folder}: {reason}"))
        };
        accept_ctrl_c();
        let pair = native_pty_system()
            .openpty(pty_size(spec.cols, spec.rows))
            .map_err(|err| TermError::Spawn(format!("no pseudo-terminal available: {err:#}")))?;
        let child = pair
            .slave
            .spawn_command(command(&program, &spec))
            .map_err(|err| failed(&format!("{err:#}")))?;
        drop(pair.slave);
        let leader = Arc::new(Leader::new(child).map_err(|err| failed(&err))?);

        let (input, queue) = mpsc::channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let shared = Arc::new(Shared::new());
        let reader = pair.master.try_clone_reader().map_err(io::Error::other);
        let writer = pair.master.take_writer().map_err(io::Error::other);
        // From here on, dropping `inner` kills the shell, so every early return cleans up.
        let inner = Self {
            shared: Arc::clone(&shared),
            input,
            queued: Arc::clone(&queued),
            master: Mutex::new(Some(pair.master)),
            leader: Arc::clone(&leader),
            closing: AtomicBool::new(false),
        };
        let (reader, writer) = (reader?, writer?);

        let (reader_done, drained) = mpsc::channel();
        let output = Arc::clone(&shared);
        spawn_thread("term-read", move || read_loop(reader, &output, reader_done))?;
        spawn_thread("term-wait", move || wait_loop(&leader, &shared, &drained))?;
        spawn_thread("term-write", move || write_loop(writer, &queue, &queued))?;

        #[cfg(windows)]
        inner.write(crate::handshake::ANSWER.to_vec())?;
        if let Some(command) = &spec.command {
            inner.write(format!("{command}\r").into_bytes())?;
        }
        Ok(inner)
    }

    pub(crate) fn write(&self, data: Vec<u8>) -> Result<(), TermError> {
        if self.closing.load(Ordering::Acquire) || self.shared.exit_code().is_some() {
            return Err(TermError::Closed);
        }
        if data.is_empty() {
            return Ok(());
        }
        let len = data.len();
        if self.queued.fetch_add(len, Ordering::AcqRel) + len > MAX_QUEUED_INPUT {
            self.queued.fetch_sub(len, Ordering::AcqRel);
            return Err(TermError::Io(io::Error::new(
                io::ErrorKind::WouldBlock,
                "the shell is not reading its input; too much is waiting",
            )));
        }
        self.input.send(data).map_err(|_| {
            self.queued.fetch_sub(len, Ordering::AcqRel);
            TermError::Closed
        })
    }

    pub(crate) fn resize(&self, cols: u16, rows: u16) -> Result<(), TermError> {
        if self.closing.load(Ordering::Acquire) || self.shared.exit_code().is_some() {
            return Err(TermError::Closed);
        }
        lock(&self.master)
            .as_ref()
            .ok_or(TermError::Closed)?
            .resize(pty_size(cols, rows))
            .map_err(|err| TermError::Io(io::Error::other(err)))
    }

    /// What runs in front of the shell: `Some(name)` for a program the shell started and
    /// waits for, `Some("")` when its name cannot be read, `None` when the shell is in front.
    pub(crate) fn foreground(&self) -> Option<String> {
        let master = lock(&self.master);
        self.leader.foreground(master.as_deref()?)
    }

    pub(crate) fn holds(&self, pid: u32) -> bool {
        self.leader.holds(pid)
    }

    pub(crate) fn is_over(&self) -> bool {
        !self.leader.session_alive()
    }

    pub(crate) fn close(&self) {
        if self.closing.swap(true, Ordering::AcqRel) {
            return;
        }
        self.leader.hang_up();
        let console = lock(&self.master).take();
        let leader = Arc::clone(&self.leader);
        let end = move || {
            // On Windows this is what tells the programs, and it may take a while.
            drop(console);
            kill_after_delay(&leader);
        };
        // Without the thread the grace period cannot be honoured, so do not wait at all.
        if spawn_thread("term-kill", end).is_err() {
            self.leader.kill();
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.leader.kill();
        if cfg!(windows) {
            // Closing a console waits for what it has yet to say.
            let console = lock(&self.master).take();
            let _ = spawn_thread("term-close", move || drop(console));
        }
    }
}

/// Gives the session time to leave on its own, then kills what remains.
fn kill_after_delay(leader: &Leader) {
    let deadline = Instant::now() + KILL_DELAY;
    while Instant::now() < deadline {
        if !leader.session_alive() {
            return;
        }
        thread::sleep(KILL_POLL);
    }
    leader.kill();
}

fn spawn_thread(name: &str, body: impl FnOnce() + Send + 'static) -> Result<(), TermError> {
    thread::Builder::new().name(name.to_owned()).spawn(body)?;
    Ok(())
}

fn read_loop(mut reader: Box<dyn Read + Send>, shared: &Shared, _done: mpsc::Sender<()>) {
    let mut buffer = vec![0u8; READ_CHUNK];
    #[cfg(windows)]
    let mut handshake = crate::handshake::Handshake::default();
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            #[cfg(windows)]
            Ok(len) => {
                // Read to the end in any case: a console that cannot write does not close.
                shared.push_output(&handshake.without_question(&buffer[..len]));
            }
            #[cfg(unix)]
            Ok(len) => {
                if !shared.push_output(&buffer[..len]) {
                    break;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            // Linux reports the hang-up of the last slave as EIO: that is the normal end.
            Err(_) => break,
        }
    }
}

/// Publishes the exit as soon as the shell is gone, even if a background job still holds the
/// pty open and the reader never sees the end of the stream.
fn wait_loop(leader: &Leader, shared: &Shared, drained: &mpsc::Receiver<()>) {
    let code = leader.wait_exit().unwrap_or_else(|err| {
        tracing::warn!("could not wait for the shell: {err}");
        1
    });
    // Disconnected means the reader reached the end of the stream: everything is read.
    let _ = drained.recv_timeout(DRAIN_GRACE);
    shared.finish(code);
}

fn write_loop(
    mut writer: Box<dyn Write + Send>,
    queue: &mpsc::Receiver<Vec<u8>>,
    queued: &AtomicUsize,
) {
    for chunk in queue {
        let result = writer.write_all(&chunk).and_then(|()| writer.flush());
        queued.fetch_sub(chunk.len(), Ordering::AcqRel);
        if result.is_err() {
            // The receiver is dropped with the thread, so later writes fail with `Closed`.
            break;
        }
    }
}

fn pty_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.clamp(1, 1000),
        cols: cols.clamp(2, 1000),
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn command(program: &Program, spec: &TermSpec) -> CommandBuilder {
    let mut command = CommandBuilder::new(&program.path);
    command.args(&program.args);
    command.cwd(&spec.cwd);
    if cfg!(windows) {
        command.env("PATH", search_path());
    }
    for (key, value) in &spec.env {
        command.env(key, value);
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    // fish waits for a terminal query reply that a browser terminal may never send.
    let is_fish = program.path.file_name() == Some(OsStr::new("fish"));
    if is_fish && !spec.env.contains_key("fish_features") {
        command.env("fish_features", "no-query-term");
    }
    command
}
