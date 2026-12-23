//! Opens a link in the user's browser.

use std::process::{Command, Stdio};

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
    // Its own process group, so Ctrl+C on the server does not close the browser.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    // Some openers stay as long as the browser: reap them whenever they end.
    std::thread::spawn(move || child.wait());
    true
}

fn opener() -> Option<Command> {
    if cfg!(target_os = "macos") {
        return Some(Command::new("open"));
    }
    if cfg!(windows) {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        return Some(command);
    }
    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let has_screen = set("DISPLAY") || set("WAYLAND_DISPLAY");
    (has_screen && !set("SSH_CONNECTION")).then(|| Command::new("xdg-open"))
}
