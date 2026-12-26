//! What differs between Unix and Windows, one module per concern, so that the other crates
//! hold as few conditions on the system as possible.

pub mod files;
pub mod group;
pub mod path;
#[cfg(windows)]
pub mod pipe;
pub mod ports;
pub mod private;
pub mod program;
pub mod shell;
pub mod stop;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(windows)]
mod win32;

/// Lets Ctrl+C reach the programs started from now on. Windows takes it away from
/// everything below a process that was started as the head of its own group, which is how
/// a server is often started. Nothing to do elsewhere.
pub fn accept_ctrl_c() {
    #[cfg(windows)]
    win32::accept_ctrl_c();
}
