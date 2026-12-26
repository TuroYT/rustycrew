//! Ending everything a terminal started, on Windows: the shell and all below it are in one
//! job, which also ends when this program does.

use portable_pty::{Child, MasterPty};
use rustycrew_platform::group::Group;
use std::{
    io,
    sync::{Mutex, PoisonError},
};

pub(crate) struct Leader {
    group: Group,
    child: Mutex<Box<dyn Child + Send + Sync>>,
}

impl Leader {
    pub(crate) fn new(mut child: Box<dyn Child + Send + Sync>) -> io::Result<Self> {
        let group = child
            .process_id()
            .ok_or_else(|| io::Error::other("it ended at once"))
            .and_then(Group::around);
        match group {
            Ok(group) => Ok(Self {
                group,
                child: Mutex::new(child),
            }),
            Err(error) => {
                let _ = child.kill();
                Err(error)
            }
        }
    }

    /// Blocks until the shell exits and returns its code.
    pub(crate) fn wait_exit(&self) -> io::Result<i32> {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(child.wait()?.exit_code().cast_signed())
    }

    /// Closing the console tells every program in it, as closing a window does. That is
    /// done by the session, which holds the console.
    pub(crate) fn hang_up(&self) {}

    pub(crate) fn kill(&self) {
        self.group.kill();
    }

    pub(crate) fn session_alive(&self) -> bool {
        self.group.is_running()
    }

    pub(crate) fn holds(&self, pid: u32) -> bool {
        self.group.holds(pid)
    }

    pub(crate) fn foreground(&self, _: &dyn MasterPty) -> Option<String> {
        self.group.foreground()
    }
}
