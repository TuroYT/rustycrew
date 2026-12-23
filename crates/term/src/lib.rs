//! Terminals that outlive the browser tab.
//!
//! Output is kept in a ring of [`RETAINED_BYTES`], addressed by the count of all bytes
//! ever produced, so a client can attach late, or again, without losing or repeating any.

use std::{collections::BTreeMap, path::PathBuf};
use tokio::sync::broadcast;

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
    /// Empty uses `$SHELL`, then `/bin/sh`.
    pub shell: String,
    pub env: BTreeMap<String, String>,
    pub cols: u16,
    pub rows: u16,
    /// Typed followed by Enter once the shell started.
    pub command: Option<String>,
}

#[derive(Clone, Debug)]
pub enum TermEvent {
    Output {
        offset: u64,
        data: std::sync::Arc<[u8]>,
    },
    Exited {
        code: i32,
    },
}

pub struct Attachment {
    /// Offset of the first byte of `retained`.
    pub offset: u64,
    pub retained: Vec<u8>,
    /// Continues exactly where `retained` ends.
    pub events: broadcast::Receiver<TermEvent>,
    pub exit_code: Option<i32>,
}

/// Dropping the last clone kills the shell and its process group.
#[derive(Clone)]
pub struct Terminal {}

#[allow(unused_variables, clippy::todo)]
impl Terminal {
    /// A login shell with `TERM=xterm-256color` and `COLORTERM=truecolor`.
    pub fn open(spec: TermSpec) -> Result<Self, TermError> {
        todo!()
    }
    pub fn attach(&self) -> Attachment {
        todo!()
    }
    /// Never blocks the caller, even when the shell does not read.
    pub fn write(&self, data: Vec<u8>) -> Result<(), TermError> {
        todo!()
    }
    /// Sizes are clamped to 2..=1000 columns and 1..=1000 rows.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), TermError> {
        todo!()
    }
    pub fn exit_code(&self) -> Option<i32> {
        todo!()
    }
    /// Hangs up, then kills after two seconds.
    pub fn close(&self) {
        todo!()
    }
}
