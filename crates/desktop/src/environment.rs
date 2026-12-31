//! The `PATH` of a terminal, for a window started from a menu.
//!
//! Desktops start programs without what `~/.profile`, `~/.zshrc` and others add to `PATH`,
//! where agents installed by npm, Homebrew or a version manager are.

use crate::{folder::Folder, instance::Instance};
use anyhow::Context;
use rustycrew_i18n::t;
use std::{
    env,
    ffi::{OsStr, OsString},
    io::Read,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        process::CommandExt,
    },
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

/// A slow profile only delays the window by this much.
const PATIENCE: Duration = Duration::from_secs(5);
const MARK: &str = "__rustycrew_path__";

/// Starts this program again with the `PATH` a terminal has. Returns when there is nothing
/// to change, e.g. because it was started from a terminal.
///
/// A new start, because changing the environment of a running program is not safe.
pub fn restart_with_shell_path(instance: Instance, folder: &Folder) -> anyhow::Result<Instance> {
    if env::var_os("TERM").is_some_and(|term| !term.is_empty() && term != "dumb") {
        return Ok(instance);
    }
    let current = env::var_os("PATH").unwrap_or_default();
    let Some(path) = shell_path().map(|shell| merge(&shell, &current)) else {
        return Ok(instance);
    };
    if path == current {
        return Ok(instance);
    }
    let Ok(program) = env::current_exe() else {
        return Ok(instance);
    };
    // The next start claims the folder again.
    drop(instance);
    let error = Command::new(program)
        .args(env::args_os().skip(1))
        .arg("--environment-ready")
        .env("PATH", path)
        .exec();
    eprintln!("warning: could not start again with the PATH of a terminal: {error}");
    crate::instance::claim(folder)?.context(t!(
        "RustyCrew was opened twice at the same time",
        "RustyCrew a été ouvert deux fois en même temps"
    ))
}

/// What the user's login shell has in `PATH`.
fn shell_path() -> Option<OsString> {
    let shell = env::var_os("SHELL").filter(|shell| !shell.is_empty())?;
    ask(&shell, PATIENCE)
}

fn ask(shell: &OsStr, patience: Duration) -> Option<OsString> {
    let mut child = Command::new(shell)
        .args(["-i", "-l", "-c"])
        .arg(format!(r#"printf '%s%s%s' '{MARK}' "$PATH" '{MARK}'"#))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    let mut output = child.stdout.take()?;
    let (done, answer) = mpsc::channel();
    thread::spawn(move || {
        let mut said = Vec::new();
        let mut part = [0; 4096];
        // Not to the end: a program started by the profile may keep the output open.
        while let Ok(length @ 1..) = output.read(&mut part) {
            said.extend_from_slice(&part[..length]);
            if let Some(path) = between_marks(&said) {
                let _ = done.send(path);
                return;
            }
        }
    });
    let path = answer.recv_timeout(patience).ok();
    let _ = child.kill();
    let _ = child.wait();
    path
}

/// Profiles print greetings before and after.
fn between_marks(output: &[u8]) -> Option<OsString> {
    let find = |text: &[u8]| {
        text.windows(MARK.len())
            .position(|window| window == MARK.as_bytes())
    };
    let rest = &output[find(output)? + MARK.len()..];
    let path = &rest[..find(rest)?];
    (!path.is_empty()).then(|| OsString::from_vec(path.to_vec()))
}

/// The folders of the shell, then those only this program has.
fn merge(shell: &OsStr, current: &OsStr) -> OsString {
    let mut folders: Vec<&[u8]> = Vec::new();
    let all = [shell, current].map(|path| path.as_bytes().split(|byte| *byte == b':'));
    for folder in all.into_iter().flatten() {
        if !folder.is_empty() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    OsString::from_vec(folders.join(&b':'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, time::Instant};

    #[test]
    fn the_shell_goes_first_and_nothing_twice() {
        let merged = |shell: &str, current: &str| merge(shell.as_ref(), current.as_ref());
        assert_eq!(merged("/a:/b", "/b:/c"), "/a:/b:/c");
        assert_eq!(merged("/a::/a", ""), "/a");
        assert_eq!(merged("", "/c"), "/c");
        assert_eq!(merged("", ""), "");
    }

    #[test]
    fn the_path_is_found_among_other_words() {
        let said = format!("Welcome!\n{MARK}/é b:/c{MARK}bye");
        assert_eq!(between_marks(said.as_bytes()).unwrap(), "/é b:/c");
        for nothing in ["", "Welcome", MARK, &format!("{MARK}{MARK}"), "__rusty"] {
            assert_eq!(between_marks(nothing.as_bytes()), None, "{nothing}");
        }
    }

    fn fake_shell(folder: &std::path::Path, script: &str) -> OsString {
        let path = folder.join("shell");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.into()
    }

    #[test]
    fn shells_that_fail_or_hang_change_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let patience = Duration::from_millis(500);
        assert_eq!(ask("/does/not/exist".as_ref(), patience), None);
        let failing = fake_shell(folder.path(), "exit 3");
        assert_eq!(ask(&failing, patience), None);
        let hanging = fake_shell(folder.path(), "exec sleep 20");
        let started = Instant::now();
        assert_eq!(ask(&hanging, patience), None);
        assert!(started.elapsed() < Duration::from_secs(5));
        // As a profile that starts something in the background does.
        let busy = fake_shell(folder.path(), "sleep 20 &\nPATH=/x:/y\neval \"$4\"");
        assert_eq!(ask(&busy, Duration::from_secs(4)).unwrap(), "/x:/y");
    }
}
