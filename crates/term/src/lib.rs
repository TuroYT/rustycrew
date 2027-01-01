//! Terminals that outlive the browser tab.
//!
//! Output is kept in a ring of [`RETAINED_BYTES`], addressed by the count of all bytes
//! ever produced, so a client can attach late, or again, without losing or repeating any.

#[cfg(windows)]
mod handshake;
#[cfg_attr(unix, path = "leader_unix.rs")]
#[cfg_attr(windows, path = "leader_windows.rs")]
mod leader;
mod ring;
mod session;

use rustycrew_platform::program::Program;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
use tokio::sync::broadcast;

use session::Inner;

pub const RETAINED_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum TermError {
    #[error("could not start the shell: {0}")]
    Spawn(String),
    #[error("the terminal is closed")]
    Closed,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Debug)]
pub struct TermSpec {
    pub cwd: PathBuf,
    /// A name or a path. Empty uses that of the system: see [`rustycrew_platform::shell`].
    pub shell: String,
    pub env: BTreeMap<String, String>,
    pub cols: u16,
    pub rows: u16,
    /// Typed followed by Enter once the shell started.
    pub command: Option<String>,
}

#[derive(Clone, Debug)]
pub enum TermEvent {
    Output { offset: u64, data: Arc<[u8]> },
    Exited { code: i32 },
}

pub struct Attachment {
    /// Offset of the first byte of `retained`.
    pub offset: u64,
    pub retained: Vec<u8>,
    /// Continues exactly where `retained` ends. A receiver that reports
    /// [`broadcast::error::RecvError::Lagged`] recovers by calling [`Terminal::attach`] again.
    pub events: broadcast::Receiver<TermEvent>,
    pub exit_code: Option<i32>,
}

/// Dropping the last clone kills the shell and its process group.
#[derive(Clone)]
pub struct Terminal {
    inner: Arc<Inner>,
}

impl Terminal {
    /// A login shell with `TERM=xterm-256color` and `COLORTERM=truecolor`.
    pub fn open(spec: TermSpec) -> Result<Self, TermError> {
        Ok(Self {
            inner: Arc::new(Inner::start(spec)?),
        })
    }

    /// One program with these arguments instead of a shell, which reads none of them. `shell` and
    /// `command` are not used. The terminal ends with the program.
    pub fn run(spec: TermSpec, program: Program) -> Result<Self, TermError> {
        let spec = TermSpec {
            command: None,
            ..spec
        };
        Ok(Self {
            inner: Arc::new(Inner::run(spec, program)?),
        })
    }

    /// Takes the retained output and subscribes to what follows in one step, so the two
    /// meet exactly: no byte is missing and none is delivered twice.
    pub fn attach(&self) -> Attachment {
        self.inner.shared.attach()
    }

    /// Never blocks the caller, even when the shell does not read. Fails with
    /// [`std::io::ErrorKind::WouldBlock`] once more than a few MiB wait unread.
    pub fn write(&self, data: Vec<u8>) -> Result<(), TermError> {
        self.inner.write(data)
    }

    /// Sizes are clamped to 2..=1000 columns and 1..=1000 rows.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), TermError> {
        self.inner.resize(cols, rows)
    }

    /// The program in front of the shell, e.g. `cargo` while it builds. `None` while the
    /// shell itself is in front, and `Some("")` when a program runs whose name is unknown.
    pub fn foreground(&self) -> Option<String> {
        self.inner.foreground()
    }

    /// Whether this process belongs to the terminal.
    pub fn holds(&self, pid: u32) -> bool {
        self.inner.holds(pid)
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.inner.shared.exit_code()
    }

    /// Whether nothing the shell started runs any more. A program may outlive its shell.
    pub fn is_over(&self) -> bool {
        self.inner.is_over()
    }

    /// Hangs up, then kills after two seconds. Dropping the last handle kills at once.
    pub fn close(&self) {
        self.inner.close();
    }
}
