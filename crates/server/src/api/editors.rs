//! Opening a file of a workspace in an editor of the machine the server runs on.
//!
//! Only programs of a fixed list are ever started, found in the `PATH`, with arguments given
//! one by one: nothing is read by a shell, and a path that reaches outside the workspace is
//! refused before anything starts.

use super::{Reply, files, invalid, workspace};
use crate::{Shared, hub::ClientId, util::internal};
use rustycrew_proto::{Editor, FolderRef, rpc::EditorOpen};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;

/// How the command line of a program wants a file and a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    /// `code <folder> --goto <file>:<line>`
    Goto,
    /// `zed <folder> <file>:<line>`
    Suffix,
    /// `idea --line <line> <file>`
    Jetbrains,
    /// Opens the folder that holds the file.
    Folder,
}

struct Known {
    id: &'static str,
    name: &'static str,
    /// Names looked for in the `PATH`, the first found is used.
    programs: &'static [&'static str],
    style: Style,
}

const KNOWN: &[Known] = &[
    Known {
        id: "vscode",
        name: "Visual Studio Code",
        programs: &["code"],
        style: Style::Goto,
    },
    Known {
        id: "cursor",
        name: "Cursor",
        programs: &["cursor"],
        style: Style::Goto,
    },
    Known {
        id: "windsurf",
        name: "Windsurf",
        programs: &["windsurf"],
        style: Style::Goto,
    },
    Known {
        id: "vscodium",
        name: "VSCodium",
        programs: &["codium", "vscodium"],
        style: Style::Goto,
    },
    Known {
        id: "zed",
        name: "Zed",
        programs: &["zed", "zeditor"],
        style: Style::Suffix,
    },
    Known {
        id: "sublime",
        name: "Sublime Text",
        programs: &["subl"],
        style: Style::Suffix,
    },
    Known {
        id: "idea",
        name: "IntelliJ IDEA",
        programs: &["idea"],
        style: Style::Jetbrains,
    },
    Known {
        id: "webstorm",
        name: "WebStorm",
        programs: &["webstorm"],
        style: Style::Jetbrains,
    },
    Known {
        id: "pycharm",
        name: "PyCharm",
        programs: &["pycharm"],
        style: Style::Jetbrains,
    },
    Known {
        id: "rustrover",
        name: "RustRover",
        programs: &["rustrover"],
        style: Style::Jetbrains,
    },
    Known {
        id: "file-manager",
        name: "File manager",
        programs: &["xdg-open", "open"],
        style: Style::Folder,
    },
];

/// The editors found, in the order of the list above. Empty for a browser that is not on
/// the server's machine: opening a file there would show it on someone else's screen.
pub fn list(app: &Shared, client: ClientId) -> Vec<Editor> {
    if !app.hub.is_local(client) {
        return Vec::new();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    detected(&dirs)
        .into_iter()
        .map(|(known, _)| Editor {
            id: known.id.into(),
            name: known.name.into(),
        })
        .collect()
}

fn detected(dirs: &[PathBuf]) -> Vec<(&'static Known, PathBuf)> {
    KNOWN
        .iter()
        .filter_map(|known| Some((known, find_program(known.programs, dirs)?)))
        .collect()
}

/// The first of `names` that is an executable file in one of `dirs`.
fn find_program(names: &[&str], dirs: &[PathBuf]) -> Option<PathBuf> {
    names
        .iter()
        .flat_map(|name| dirs.iter().map(move |dir| dir.join(name)))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

async fn root_of(app: &Shared, folder: &FolderRef) -> Reply<PathBuf> {
    match folder {
        FolderRef::Thread(id) => {
            let located = workspace::locate(app, id).await?;
            located.refuse_if_pending()?;
            Ok(located.root)
        }
        FolderRef::Project(id) => super::search::search_root(app, id, None).await,
    }
}

pub async fn open(app: &Shared, client: ClientId, call: EditorOpen) -> Reply<()> {
    if !app.hub.is_local(client) {
        return Err(invalid(
            "Files can only be opened in an editor from a browser on the server's own machine.",
        ));
    }
    let root = root_of(app, &call.folder).await?;
    let wanted = call.path.filter(|path| !path.trim().is_empty());
    let line = call.line.filter(|line| *line > 0);
    let editor = call.editor;
    let launch = tokio::task::spawn_blocking(move || {
        let target = match wanted {
            Some(path) => {
                let at = files::locate(&root, &path)?;
                let Some(real) = at.existing() else {
                    return Err(invalid(format!("{path} does not exist in this workspace.")));
                };
                Some(real.to_owned())
            }
            None => None,
        };
        let path = std::env::var_os("PATH").unwrap_or_default();
        let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
        let launch = plan(&editor, &dirs, &root, target.as_deref(), line)?;
        Ok(match in_own_scope() {
            true => launch.scoped(&dirs),
            false => launch,
        })
    })
    .await
    .map_err(internal)??;
    start(launch).await
}

/// A program and its arguments, chosen and checked, not yet started.
#[derive(Debug, PartialEq, Eq)]
struct Launch {
    program: PathBuf,
    args: Vec<OsString>,
    folder: PathBuf,
}

fn plan(
    id: &str,
    dirs: &[PathBuf],
    folder: &Path,
    file: Option<&Path>,
    line: Option<u32>,
) -> Reply<Launch> {
    let Some(known) = KNOWN.iter().find(|known| known.id == id) else {
        return Err(invalid(format!("“{id}” is not an editor RustyCrew knows.")));
    };
    let Some(program) = find_program(known.programs, dirs) else {
        return Err(invalid(format!(
            "{} was not found on this machine.",
            known.name
        )));
    };
    Ok(Launch {
        program,
        args: arguments(known.style, folder, file, line),
        folder: folder.to_owned(),
    })
}

fn arguments(style: Style, folder: &Path, file: Option<&Path>, line: Option<u32>) -> Vec<OsString> {
    let with_line = |file: &Path| {
        let mut text = file.as_os_str().to_owned();
        if let Some(line) = line {
            text.push(format!(":{line}"));
        }
        text
    };
    let folder = folder.as_os_str().to_owned();
    match (style, file) {
        (Style::Goto, Some(file)) => vec![folder, "--goto".into(), with_line(file)],
        (Style::Suffix, Some(file)) => vec![folder, with_line(file)],
        (Style::Jetbrains, Some(file)) => match line {
            Some(line) => vec![
                "--line".into(),
                line.to_string().into(),
                file.as_os_str().to_owned(),
            ],
            None => vec![file.as_os_str().to_owned()],
        },
        (Style::Folder, Some(file)) => vec![file.parent().unwrap_or(file).as_os_str().to_owned()],
        (_, None) => vec![folder],
    }
}

impl Launch {
    /// The same program outside the service this server runs as. Left as it is without
    /// `systemd-run`.
    fn scoped(self, dirs: &[PathBuf]) -> Self {
        let Some(systemd_run) = find_program(&["systemd-run"], dirs) else {
            return self;
        };
        let options = ["--user", "--scope", "--collect", "--quiet", "--"];
        let mut args: Vec<OsString> = options.map(Into::into).into();
        args.push(self.program.into());
        args.extend(self.args);
        Self {
            program: systemd_run,
            args,
            folder: self.folder,
        }
    }
}

/// Whether editors need a systemd scope of their own: when a service is stopped, systemd
/// ends everything it started. Only the user's running service manager can make one.
fn in_own_scope() -> bool {
    let manager = std::env::var_os("XDG_RUNTIME_DIR")
        .is_some_and(|dir| Path::new(&dir).join("systemd/private").exists());
    std::env::var_os("INVOCATION_ID").is_some() && manager
}

async fn start(launch: Launch) -> Reply<()> {
    let mut command = Command::new(&launch.program);
    command
        .args(&launch.args)
        .current_dir(&launch.folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Ctrl+C in the terminal of the server is not for the editor.
        .process_group(0);
    let mut child = command.spawn().map_err(|error| {
        invalid(format!(
            "{} could not be started: {error}",
            launch.program.display()
        ))
    })?;
    // Editors hand the work to a running instance and exit; reaping keeps no zombie behind.
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn program(dir: &Path, name: &str, mode: u32) {
        let path = dir.join(name);
        std::fs::write(&path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn os(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn only_executables_of_the_list_are_found_in_the_order_of_the_list() {
        let dir = tempfile::tempdir().unwrap();
        program(dir.path(), "code", 0o755);
        program(dir.path(), "zed", 0o644);
        program(dir.path(), "rm", 0o755);
        let found = detected(&[dir.path().to_owned()]);
        let ids: Vec<_> = found.iter().map(|(known, _)| known.id).collect();
        assert_eq!(ids, ["vscode"]);
        assert!(detected(&[]).is_empty());
        assert!(detected(&[dir.path().join("missing")]).is_empty());
    }

    #[test]
    fn an_unknown_editor_and_a_missing_one_are_refused_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        program(dir.path(), "code", 0o755);
        let dirs = [dir.path().to_owned()];
        let folder = Path::new("/work");
        for unknown in ["rm", "../code", "/bin/sh", "code", "", "vscode --x"] {
            let error = plan(unknown, &dirs, folder, None, None).unwrap_err();
            assert!(error.message.contains("not an editor"), "{unknown}");
        }
        let error = plan("zed", &dirs, folder, None, None).unwrap_err();
        assert!(error.message.contains("Zed was not found"));
        assert!(plan("vscode", &dirs, folder, None, None).is_ok());
    }

    #[test]
    fn arguments_follow_the_style_of_each_editor() {
        let folder = Path::new("/work");
        let file = Path::new("/work/src/a b.rs");
        let args = |style, file, line| os(&arguments(style, folder, file, line));
        assert_eq!(
            args(Style::Goto, Some(file), Some(7)),
            ["/work", "--goto", "/work/src/a b.rs:7"]
        );
        assert_eq!(
            args(Style::Goto, Some(file), None),
            ["/work", "--goto", "/work/src/a b.rs"]
        );
        assert_eq!(
            args(Style::Suffix, Some(file), Some(1)),
            ["/work", "/work/src/a b.rs:1"]
        );
        assert_eq!(
            args(Style::Jetbrains, Some(file), Some(9)),
            ["--line", "9", "/work/src/a b.rs"]
        );
        assert_eq!(
            args(Style::Jetbrains, Some(file), None),
            ["/work/src/a b.rs"]
        );
        assert_eq!(args(Style::Folder, Some(file), Some(3)), ["/work/src"]);
        for style in [Style::Goto, Style::Suffix, Style::Jetbrains, Style::Folder] {
            assert_eq!(args(style, None, Some(3)), ["/work"]);
        }
    }

    #[test]
    fn a_service_starts_editors_outside_of_itself_when_it_can() {
        let dir = tempfile::tempdir().unwrap();
        program(dir.path(), "code", 0o755);
        let dirs = [dir.path().to_owned()];
        let launch = || plan("vscode", &dirs, Path::new("/work"), None, None).unwrap();
        assert_eq!(launch().scoped(&dirs), launch(), "no systemd-run");
        program(dir.path(), "systemd-run", 0o755);
        let scoped = launch().scoped(&dirs);
        assert_eq!(scoped.program, dir.path().join("systemd-run"));
        assert_eq!(scoped.folder, Path::new("/work"));
        let code = dir.path().join("code").to_string_lossy().into_owned();
        assert_eq!(
            os(&scoped.args),
            [
                "--user",
                "--scope",
                "--collect",
                "--quiet",
                "--",
                &code,
                "/work"
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn an_editor_leads_a_process_group_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("editor");
        let script = "#!/bin/sh\ncut -d' ' -f1,5 /proc/$$/stat > new && mv new stat\n";
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let launch = Launch {
            program: path,
            args: Vec::new(),
            folder: dir.path().to_owned(),
        };
        start(launch).await.unwrap();
        let mut seen = String::new();
        for _ in 0..500 {
            seen = std::fs::read_to_string(dir.path().join("stat")).unwrap_or_default();
            if !seen.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let (pid, group) = seen.trim().split_once(' ').expect("the editor ran");
        assert_eq!(pid, group);
    }

    #[test]
    fn a_name_that_looks_like_an_option_stays_one_argument() {
        let file = Path::new("/work/--version; rm -rf x");
        let args = os(&arguments(
            Style::Goto,
            Path::new("/work"),
            Some(file),
            Some(2),
        ));
        assert_eq!(args, ["/work", "--goto", "/work/--version; rm -rf x:2"]);
    }
}
