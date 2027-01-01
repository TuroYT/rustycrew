//! What differs between Unix and Windows, one module per concern, so that the other crates
//! hold as few conditions on the system as possible.

pub mod awake;
#[cfg(windows)]
pub mod console;
pub mod files;
pub mod group;
pub mod memory;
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

/// Sets the name under which Windows groups the windows and the notifications of this
/// program. It is the one of the entry in the Start menu.
#[cfg(windows)]
pub fn set_app_id(id: &str) -> std::io::Result<()> {
    win32::set_app_id(id)
}

/// Lets another program put its window in front, as only the one the user just started may.
#[cfg(windows)]
pub fn give_focus_away() {
    win32::give_focus_away();
}
