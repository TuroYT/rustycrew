//! Opening a file of a workspace in an editor of the machine the server runs on.
//!
//! Only programs of a fixed list are ever started, found in the `PATH`, with arguments given
//! one by one: nothing is read by a shell, and a path that reaches outside the workspace is
//! refused before anything starts.

use super::{Reply, files, invalid, workspace};
use crate::{Shared, hub::ClientId, util::internal};
use rustycrew_proto::{Editor, rpc::EditorOpen};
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

pub async fn open(app: &Shared, client: ClientId, call: EditorOpen) -> Reply<()> {
    if !app.hub.is_local(client) {
        return Err(invalid(
            "Files can only be opened in an editor from a browser on the server's own machine.",
        ));
    }
    let located = workspace::locate(app, &call.thread_id).await?;
    let root = located.root.clone();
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
        plan(&editor, &dirs, &root, target.as_deref(), line)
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

async fn start(launch: Launch) -> Reply<()> {
    let mut command = Command::new(&launch.program);
    command
        .args(&launch.args)
        .current_dir(&launch.folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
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
