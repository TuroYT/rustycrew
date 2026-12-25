//! Opens a link in the user's browser.

use rustycrew_platform::{group, program};
use std::process::Stdio;
use tokio::process::Command;

/// False when there is no browser to open, e.g. over SSH.
pub fn open(url: &str) -> bool {
    let Some(mut command) = opener() else {
        return false;
    };
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = group::spawn_apart(&mut command) else {
        return false;
    };
    // Some openers stay as long as the browser: reap them whenever they end.
    tokio::spawn(async move { child.wait().await });
    true
}

fn opener() -> Option<Command> {
    if cfg!(target_os = "macos") {
        return Some(Command::new("open"));
    }
    if cfg!(windows) {
        let mut command = Command::new(program::system("rundll32.exe"));
        command.arg("url.dll,FileProtocolHandler");
        return Some(command);
    }
    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let has_screen = set("DISPLAY") || set("WAYLAND_DISPLAY");
    (has_screen && !set("SSH_CONNECTION")).then(|| Command::new("xdg-open"))
}
