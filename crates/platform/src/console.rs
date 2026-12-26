//! The console of a program that Windows starts without one, as it does with the desktop app.

use crate::{program, win32};
use std::{
    fs::File,
    io,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PATIENCE: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(10);

/// Gives this program a console that nobody sees, which the programs it starts from now on
/// share. Only so can they be asked to stop with Ctrl+Break.
///
/// Windows shows the console that a program makes for itself, so this one is taken over
/// from a program that was started without a window.
pub fn share_hidden() -> io::Result<()> {
    let could_write = has_output();
    let mut owner = Command::new(program::system("cmd.exe"))
        .args(["/d", "/c", "pause"])
        // Never written to, so it waits until it is ended.
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let until = Instant::now() + PATIENCE;
    let joined = loop {
        // It has no console yet for a moment.
        match win32::attach_console(Some(owner.id())) {
            Err(_) if Instant::now() < until => sleep(PAUSE),
            done => break done,
        }
    };
    let _ = owner.kill();
    let _ = owner.wait();
    if !could_write {
        // Nobody would read there what `tell` has to say.
        win32::take_error_output();
    }
    joined
}

/// Whether what this program writes goes anywhere, as when a script started it.
pub fn has_output() -> bool {
    win32::has_error_output()
}

/// Writes a line for the user where they started this program, if that was in a terminal.
/// False when nobody would read it.
pub fn tell(text: &str) -> bool {
    if has_output() {
        eprintln!("{text}");
        return true;
    }
    if win32::attach_console(None).is_err() {
        return false;
    }
    let told = File::options().write(true).open("CONOUT$").and_then(|out| {
        // The prompt is already there: the terminal did not wait for this program.
        win32::with_error_output(&out, || eprintln!("\n{text}"))
    });
    // Else closing that terminal would end this program.
    win32::leave_console();
    told.is_ok()
}
