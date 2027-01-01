//! Opening a file of a workspace in an editor of the machine the server runs on.
//!
//! Only programs of a fixed list are ever started, found in the `PATH`, with arguments given
//! one by one: nothing is read by a shell, and a path that reaches outside the workspace is
//! refused before anything starts.

use super::{Reply, files, invalid, workspace};
use crate::{Shared, hub::ClientId, util::internal};
use rustycrew_platform::{group, program};
use rustycrew_proto::{Editor, FolderRef, rpc::EditorOpen};
use std::ffi::{OsStr, OsString};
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
    /// Where installers put it on Windows without telling the `PATH`: below the folders of
    /// [`INSTALLED`].
    installed: &'static [&'static str],
    style: Style,
}

/// Folders of programs on Windows, by the variable that names them: those of one user first.
const INSTALLED: &[(&str, &str)] = &[
    ("LOCALAPPDATA", "Programs"),
    ("LOCALAPPDATA", ""),
    ("ProgramFiles", ""),
];

/// What the system calls it.
const FILE_MANAGER: &str = if cfg!(windows) {
    "File Explorer"
} else if cfg!(target_os = "macos") {
    "Finder"
} else {
    "File manager"
};

const KNOWN: &[Known] = &[
    Known {
        id: "vscode",
        name: "Visual Studio Code",
        programs: &["code"],
        installed: &[r"Microsoft VS Code\bin\code.cmd"],
        style: Style::Goto,
    },
    Known {
        id: "cursor",
        name: "Cursor",
        programs: &["cursor"],
        installed: &[r"cursor\resources\app\bin\cursor.cmd"],
        style: Style::Goto,
    },
    Known {
        id: "windsurf",
        name: "Windsurf",
        programs: &["windsurf"],
        installed: &[r"Windsurf\bin\windsurf.cmd"],
        style: Style::Goto,
    },
    Known {
        id: "vscodium",
        name: "VSCodium",
        programs: &["codium", "vscodium"],
        installed: &[r"VSCodium\bin\codium.cmd"],
        style: Style::Goto,
    },
    Known {
        id: "zed",
        name: "Zed",
        programs: &["zed", "zeditor"],
        installed: &[r"Zed\bin\zed.exe"],
        style: Style::Suffix,
    },
    Known {
        id: "sublime",
        name: "Sublime Text",
        programs: &["subl"],
        installed: &[r"Sublime Text\subl.exe"],
        style: Style::Suffix,
    },
    Known {
        id: "idea",
        name: "IntelliJ IDEA",
        programs: &["idea", "idea64"],
        installed: &[r"JetBrains\Toolbox\scripts\idea.cmd"],
        style: Style::Jetbrains,
    },
    Known {
        id: "webstorm",
        name: "WebStorm",
        programs: &["webstorm", "webstorm64"],
        installed: &[r"JetBrains\Toolbox\scripts\webstorm.cmd"],
        style: Style::Jetbrains,
    },
    Known {
        id: "pycharm",
        name: "PyCharm",
        programs: &["pycharm", "pycharm64"],
        installed: &[r"JetBrains\Toolbox\scripts\pycharm.cmd"],
        style: Style::Jetbrains,
    },
    Known {
        id: "rustrover",
        name: "RustRover",
        programs: &["rustrover", "rustrover64"],
        installed: &[r"JetBrains\Toolbox\scripts\rustrover.cmd"],
        style: Style::Jetbrains,
    },
    Known {
        id: "file-manager",
        name: FILE_MANAGER,
        programs: if cfg!(windows) {
            &["explorer"]
        } else {
            &["xdg-open", "open"]
        },
        installed: &[],
        style: Style::Folder,
    },
];

/// The editors found, in the order of the list above. Empty for a browser that is not on
/// the server's machine: opening a file there would show it on someone else's screen.
pub fn list(app: &Shared, client: ClientId) -> Vec<Editor> {
    if !app.hub.is_local(client) {
        return Vec::new();
    }
    let places = Places::of_this_machine();
    detected(&places)
        .into_iter()
        .map(|(known, _)| Editor {
            id: known.id.into(),
            name: known.name.into(),
        })
        .collect()
}

/// Where programs are looked for.
struct Places {
    path: OsString,
    installed: Vec<PathBuf>,
}

impl Places {
    fn of_this_machine() -> Self {
        let folder = |(root, inside): &(&str, &str)| {
            let root = std::env::var_os(root).filter(|_| cfg!(windows))?;
            Some(Path::new(&root).join(inside))
        };
        Self {
            path: program::search_path(),
            installed: INSTALLED.iter().filter_map(folder).collect(),
        }
    }

    /// The first of `names` that is a program of the `PATH`.
    fn in_path(&self, names: &[&str]) -> Option<PathBuf> {
        names
            .iter()
            .find_map(|name| program::find(OsStr::new(name), &self.path))
    }

    fn find(&self, known: &Known) -> Option<PathBuf> {
        self.in_path(known.programs).or_else(|| {
            let folders = self.installed.iter();
            folders
                .flat_map(|folder| known.installed.iter().map(move |file| folder.join(file)))
                .find(|candidate| candidate.is_file())
        })
    }
}

fn detected(places: &Places) -> Vec<(&'static Known, PathBuf)> {
    KNOWN
        .iter()
        .filter_map(|known| Some((known, places.find(known)?)))
        .collect()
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
        let places = Places::of_this_machine();
        let launch = match (editor == SYSTEM, &target) {
            (true, Some(file)) => system(&places, &root, file)?,
            _ => plan(&editor, &places, &root, target.as_deref(), line)?,
        };
        Ok(match in_own_scope() {
            true => launch.scoped(&places),
            false => launch,
        })
    })
    .await
    .map_err(internal)??;
    start(launch).await
}

/// The id that asks for the system's own program for a file. It is in no list of editors.
const SYSTEM: &str = "system";

/// Opens a picture, video, sound or PDF with what the system uses for it. Nothing else: for other
/// files that would be to run them.
fn system(places: &Places, folder: &Path, file: &Path) -> Reply<Launch> {
    let refused = || invalid("Only pictures, videos, sounds and PDF files can be opened this way.");
    let path = file.to_str().ok_or_else(refused)?;
    // The name decides which program starts, so it must say what the content is.
    if rustycrew_proto::is_pdf(path) {
        crate::pdf::open(folder, path)?;
    } else if rustycrew_proto::media_kind(path).is_none()
        || files::open_media(folder, path)?.1.mime.is_none()
    {
        return Err(refused());
    }
    let names: &[&str] = if cfg!(windows) {
        &["explorer"]
    } else {
        &["xdg-open", "open"]
    };
    let program = places
        .in_path(names)
        .filter(|_| !(cfg!(windows) && has_comma(file)))
        .ok_or_else(|| invalid("This machine has no way to open this file from here."))?;
    Ok(Launch {
        program,
        args: vec![file.as_os_str().to_owned()],
        folder: folder.to_owned(),
    })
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
    places: &Places,
    folder: &Path,
    file: Option<&Path>,
    line: Option<u32>,
) -> Reply<Launch> {
    let Some(known) = KNOWN.iter().find(|known| known.id == id) else {
        return Err(invalid(format!("“{id}” is not an editor RustyCrew knows.")));
    };
    let Some(program) = places.find(known) else {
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
        // A comma ends the name for the Explorer.
        (Style::Folder, Some(file)) if cfg!(windows) && !has_comma(file) => {
            // Two arguments: a space in the path has it quoted, and with the option inside the
            // quotes the Explorer opens another folder.
            vec!["/select,".into(), file.as_os_str().to_owned()]
        }
        (Style::Folder, Some(file)) => vec![file.parent().unwrap_or(file).as_os_str().to_owned()],
        (_, None) => vec![folder],
    }
}

fn has_comma(file: &Path) -> bool {
    file.to_string_lossy().contains(',')
}

impl Launch {
    /// The same program outside the service this server runs as. Left as it is without
    /// `systemd-run`.
    fn scoped(self, places: &Places) -> Self {
        let Some(systemd_run) = places.in_path(&["systemd-run"]) else {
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
        .stderr(Stdio::null());
    let mut child = group::spawn_apart(&mut command).map_err(|error| {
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

    /// A file with a name of a program, which is one or not.
    #[cfg(unix)]
    fn program(dir: &Path, name: &str, is_one: bool) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, "#!/bin/sh\n").unwrap();
        let mode = if is_one { 0o755 } else { 0o644 };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    #[cfg(windows)]
    fn program(dir: &Path, name: &str, is_one: bool) -> PathBuf {
        let ending = if is_one { "cmd" } else { "txt" };
        let path = dir.join(name).with_extension(ending);
        std::fs::write(&path, "").unwrap();
        path
    }

    fn only(dir: &Path) -> Places {
        Places {
            path: dir.into(),
            installed: Vec::new(),
        }
    }

    fn os(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn only_executables_of_the_list_are_found_in_the_order_of_the_list() {
        let dir = tempfile::tempdir().unwrap();
        program(dir.path(), "code", true);
        program(dir.path(), "zed", false);
        program(dir.path(), "rm", true);
        let found = detected(&only(dir.path()));
        let ids: Vec<_> = found.iter().map(|(known, _)| known.id).collect();
        assert_eq!(ids, ["vscode"]);
        assert!(detected(&only(Path::new(""))).is_empty());
        assert!(detected(&only(&dir.path().join("missing"))).is_empty());
    }

    #[test]
    fn one_that_the_path_does_not_name_is_found_where_it_was_installed() {
        let dir = tempfile::tempdir().unwrap();
        let known = &KNOWN[0];
        let path = dir.path().join(known.installed[0]);
        let places = Places {
            path: OsString::new(),
            installed: vec!["/nowhere".into(), dir.path().to_owned()],
        };
        assert_eq!(places.find(known), None);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        assert_eq!(places.find(known), Some(path));
    }

    #[test]
    fn an_unknown_editor_and_a_missing_one_are_refused_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        program(dir.path(), "code", true);
        let places = only(dir.path());
        let folder = Path::new("/work");
        for unknown in ["rm", "../code", "/bin/sh", "code", "", "vscode --x"] {
            let error = plan(unknown, &places, folder, None, None).unwrap_err();
            assert!(error.message.contains("not an editor"), "{unknown}");
        }
        let error = plan("zed", &places, folder, None, None).unwrap_err();
        assert!(error.message.contains("Zed was not found"));
        assert!(plan("vscode", &places, folder, None, None).is_ok());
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
        let shown: &[&str] = match cfg!(windows) {
            true => &["/select,", "/work/src/a b.rs"],
            false => &["/work/src"],
        };
        assert_eq!(args(Style::Folder, Some(file), Some(3)), shown);
        let comma = Path::new("/work/a,b/c.rs");
        assert_eq!(args(Style::Folder, Some(comma), None), ["/work/a,b"]);
        for style in [Style::Goto, Style::Suffix, Style::Jetbrains, Style::Folder] {
            assert_eq!(args(style, None, Some(3)), ["/work"]);
        }
    }

    #[test]
    fn a_service_starts_editors_outside_of_itself_when_it_can() {
        let dir = tempfile::tempdir().unwrap();
        let code = program(dir.path(), "code", true);
        let places = only(dir.path());
        let launch = || plan("vscode", &places, Path::new("/work"), None, None).unwrap();
        assert_eq!(launch().scoped(&places), launch(), "no systemd-run");
        let systemd_run = program(dir.path(), "systemd-run", true);
        let scoped = launch().scoped(&places);
        assert_eq!(scoped.program, systemd_run);
        assert_eq!(scoped.folder, Path::new("/work"));
        let code = code.to_string_lossy().into_owned();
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

    /// So that Ctrl+C in the terminal of the server does not reach it. On Windows it gets no
    /// console at all, and a process does not tell its group.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn an_editor_leads_a_process_group_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("editor");
        let script = "#!/bin/sh\ncut -d' ' -f1,5 /proc/$$/stat > new && mv new stat\n";
        std::fs::write(&path, script).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&path, mode).unwrap();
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

    #[test]
    fn the_system_opens_only_media_and_never_a_program() {
        let dir = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) {
            "explorer"
        } else {
            "xdg-open"
        };
        let opener = program(bin.path(), name, true);
        let root = rustycrew_platform::path::canonicalize(dir.path()).unwrap();
        let put = |name: &str, bytes: &[u8]| {
            std::fs::write(root.join(name), bytes).unwrap();
            root.join(name)
        };
        let image = put("a.png", b"\x89PNG\r\n\x1a\nrest");
        let launch = system(&only(bin.path()), &root, &image).unwrap();
        assert_eq!(launch.program, opener);
        assert_eq!(launch.args, [image.into_os_string()]);
        for file in [
            put("run.sh", b"#!/bin/sh\n"),
            // A picture under the name of a program, and the reverse.
            put("a.desktop", b"\x89PNG\r\n\x1a\nrest"),
            put("b.png", b"[Desktop Entry]\n"),
        ] {
            assert!(system(&only(bin.path()), &root, &file).is_err(), "{file:?}");
        }
        system(&only(bin.path()), &root, &put("a.PDF", b"%PDF-1.7")).unwrap();
        for file in [put("b.pdf", b"<html>"), put("c.sh", b"%PDF-1.7")] {
            assert!(system(&only(bin.path()), &root, &file).is_err(), "{file:?}");
        }
        assert!(system(&only(Path::new("")), &root, &put("c.gif", b"GIF89a")).is_err());
    }
}
