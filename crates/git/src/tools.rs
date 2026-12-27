//! The programs this crate works with, as found on the machine.

use crate::exec::Run;
use rustycrew_proto::{GhTool, SourceTools};

/// Looks for `git` and `gh`, and whether `gh` is signed in. A program that does not answer
/// in time counts as missing.
pub async fn tools() -> SourceTools {
    let (git, gh) = tokio::join!(version_of("git"), find_gh("gh"));
    SourceTools { git, gh }
}

async fn find_gh(program: &str) -> Option<GhTool> {
    let version = version_of(program).await?;
    // Its text names the account, so only success or failure is used.
    let signed_in = run(program, &["auth", "status"]).await.map(|(ok, _)| ok);
    Some(GhTool { version, signed_in })
}

async fn version_of(program: &str) -> Option<String> {
    let (ok, text) = run(program, &["--version"]).await?;
    ok.then(|| version(&text))
}

/// The first word that starts with a digit.
fn version(text: &str) -> String {
    text.split_whitespace()
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()))
        .unwrap_or("installed")
        .to_owned()
}

/// Whether a program succeeded, and what it wrote. `None` when it is missing or hangs.
async fn run(program: &str, args: &[&str]) -> Option<(bool, String)> {
    let run = Run::new(program, &std::env::temp_dir()).args(args.iter().copied());
    let output = run.output().await.ok()?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    Some((output.ok(), text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_found_in_what_tools_print() {
        assert_eq!(version("git version 2.52.0"), "2.52.0");
        assert_eq!(version("git version 2.52.0.windows.1"), "2.52.0.windows.1");
        assert_eq!(
            version("gh version 2.81.0 (2026-09-30)\nhttps://x"),
            "2.81.0"
        );
        assert_eq!(version(""), "installed");
    }

    /// A program that answers to `--version`, and fails with `code` at anything else.
    fn tool(folder: &std::path::Path, code: u8) -> String {
        let path = folder.join(format!("gh{code}"));
        if cfg!(windows) {
            let body = format!(
                "@if \"%1\"==\"--version\" (echo gh version 2.81.0) else exit /b {code}\r\n"
            );
            std::fs::write(path.with_extension("cmd"), body).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let body = format!(
                "#!/bin/sh\n[ \"$1\" = --version ] && echo gh version 2.81.0 && exit 0\nexit {code}\n"
            );
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            // Another test that forks while the file is open for writing keeps it open for
            // a moment, and Linux refuses to start it until then ("text file busy").
            while std::process::Command::new(&path)
                .arg("--version")
                .output()
                .is_err_and(|error| error.kind() == std::io::ErrorKind::ExecutableFileBusy)
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        path.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn missing_and_failing_tools_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let failing = tool(dir.path(), 3);
        assert_eq!(run("rustycrew-no-such-tool", &[]).await, None);
        assert_eq!(run(&failing, &[]).await, Some((false, String::new())));
        let (ok, text) = run(&failing, &["--version"]).await.unwrap();
        assert!(ok && text.trim_end() == "gh version 2.81.0", "{text:?}");
        assert_eq!(find_gh("rustycrew-no-such-tool").await, None);
    }

    #[tokio::test]
    async fn a_login_is_told_from_none() {
        let dir = tempfile::tempdir().unwrap();
        for (code, signed_in) in [(0, true), (1, false)] {
            let found = find_gh(&tool(dir.path(), code)).await.unwrap();
            assert_eq!(found.version, "2.81.0");
            assert_eq!(found.signed_in, Some(signed_in));
        }
    }
}
