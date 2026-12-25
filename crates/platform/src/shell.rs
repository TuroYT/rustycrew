//! The shell of the user: which one, and how it takes a command.

use crate::program;
use std::{
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Everything that understands `-l` and `-c`.
    Posix,
    PowerShell,
    Cmd,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shell {
    pub program: PathBuf,
    kind: Kind,
}

/// Runs what follows and ends with its code. Windows PowerShell writes in the characters of
/// an old code page unless told otherwise.
const POWERSHELL_START: &str =
    "[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); $LASTEXITCODE = 0;\n";
const POWERSHELL_END: &str =
    "\nif (-not $?) { if ($LASTEXITCODE) { exit $LASTEXITCODE }; exit 1 }; exit 0";

impl Shell {
    /// The one that was chosen, by name or by path, or that of the system when it is empty:
    /// `$SHELL`, and on Windows the newest PowerShell. There, `bash` is that of Git.
    pub fn choose(wanted: &str) -> Self {
        let wanted = wanted.trim();
        if cfg!(windows) {
            return Self::choose_on_windows(wanted);
        }
        let own = || env::var("SHELL").ok().filter(|shell| !shell.is_empty());
        let program = match wanted {
            "" => own().unwrap_or_else(|| "/bin/sh".into()),
            wanted => wanted.to_owned(),
        };
        Self {
            kind: kind_of(&program),
            program: program.into(),
        }
    }

    fn choose_on_windows(wanted: &str) -> Self {
        let path = program::search_path();
        let find = |name: &str| program::find(OsStr::new(name), &path);
        let lower = wanted.to_lowercase();
        let found = match lower.trim_end_matches(".exe") {
            "" => find("pwsh")
                .or_else(|| find("powershell"))
                .unwrap_or_else(|| program::system("cmd.exe")),
            "bash" | "sh" | "git-bash" | "git bash" => {
                program::git_bash().unwrap_or_else(|| wanted.into())
            }
            _ => find(wanted).unwrap_or_else(|| wanted.into()),
        };
        Self {
            kind: kind_of(&found.to_string_lossy()),
            program: found,
        }
    }

    /// For a terminal that the user types in.
    pub fn interactive_args(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Posix if cfg!(windows) => &["--login", "-i"],
            Kind::Posix => &["-l"],
            Kind::PowerShell => &["-NoLogo"],
            Kind::Cmd => &[],
        }
    }

    /// A command that runs alone and gives its exit code.
    pub fn run(&self, command: &str) -> tokio::process::Command {
        let mut run = tokio::process::Command::new(&self.program);
        match self.kind {
            Kind::Posix => {
                run.args(["-l", "-c", command]);
            }
            Kind::PowerShell => {
                let script = format!("{POWERSHELL_START}{command}{POWERSHELL_END}");
                run.args(["-NoLogo", "-NonInteractive", "-Command", &script]);
            }
            Kind::Cmd => {
                run.args(["/d", "/s", "/c"]);
                // `cmd.exe` takes off the outer quotes and reads the rest as it was typed.
                #[cfg(windows)]
                run.raw_arg(format!("\"{command}\""));
                #[cfg(not(windows))]
                run.arg(command);
            }
        }
        run
    }
}

fn kind_of(program: &str) -> Kind {
    let name = Path::new(program).file_stem().and_then(OsStr::to_str);
    match name.unwrap_or_default().to_lowercase().as_str() {
        "pwsh" | "powershell" => Kind::PowerShell,
        "cmd" => Kind::Cmd,
        _ => Kind::Posix,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shells_are_told_apart_by_their_name() {
        for (program, kind) in [
            ("/usr/bin/fish", Kind::Posix),
            ("/opt/pwsh", Kind::PowerShell),
            ("powershell.exe", Kind::PowerShell),
            ("CMD.exe", Kind::Cmd),
            ("", Kind::Posix),
        ] {
            assert_eq!(kind_of(program), kind, "{program}");
        }
    }

    async fn run(shell: &Shell, command: &str) -> (Option<i32>, String) {
        let output = shell.run(command).output().await.unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        (output.status.code(), text.trim_end().replace('\r', ""))
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_gives_its_text_and_its_code() {
        let shell = Shell::choose("/bin/sh");
        assert_eq!(run(&shell, "echo é; exit 3").await, (Some(3), "é".into()));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn every_shell_gives_text_and_code() {
        if program::find(OsStr::new("powershell"), &program::search_path()).is_some() {
            for name in ["", "powershell"] {
                let shell = Shell::choose(name);
                assert_eq!(shell.kind, Kind::PowerShell);
                let said = run(&shell, "Write-Output 'é \"a b\" 100%'").await;
                assert_eq!(said, (Some(0), "é \"a b\" 100%".into()), "{name}");
                assert_eq!(run(&shell, "cmd /c exit 3").await.0, Some(3), "{name}");
                assert_eq!(run(&shell, "exit 4").await.0, Some(4), "{name}");
                assert_eq!(run(&shell, "nothing-like-this").await.0, Some(1), "{name}");
            }
        }
        let cmd = Shell::choose("cmd");
        assert_eq!(cmd.kind, Kind::Cmd);
        let said = run(&cmd, "echo \"a b\"& exit 3").await;
        assert_eq!(said, (Some(3), "\"a b\"".into()));
        if program::git_bash().is_some() {
            let bash = Shell::choose("bash");
            assert!(bash.program.ends_with(r"bin\bash.exe"));
            assert_eq!(run(&bash, "echo 'é'; exit 5").await, (Some(5), "é".into()));
        }
    }
}
