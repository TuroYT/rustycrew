//! Finding the programs to start.
//!
//! On Windows a command is often a script, `claude.cmd`, made by npm to start the real
//! program. Going around it keeps the arguments as they are, which a script cannot: every
//! one of them would be read again by `cmd.exe`, and those with a line break are refused.

use std::{
    env,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

/// What to start, and what to give it before any other argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub path: PathBuf,
    pub args: Vec<OsString>,
}

impl Program {
    fn alone(path: PathBuf) -> Self {
        let args = Vec::new();
        Self { path, args }
    }

    /// Whether `cmd.exe` has to read its arguments, which does not allow line breaks.
    pub fn is_script(&self) -> bool {
        cfg!(windows) && has_extension(&self.path, &["cmd", "bat"])
    }
}

/// A variable for programs that Windows starts in the folder of a project. Without it `cmd.exe`,
/// Node.js and others look for a command there first, and run the `git.exe` or `node.cmd` that
/// a project brought along.
pub const NOT_FROM_FOLDER: (&str, &str) = ("NoDefaultCurrentDirectoryInExePath", "1");

/// The folders where commands are found. On Windows, those of the system's settings and the
/// usual ones of agents follow the ones this server was started with: a program installed
/// since then is found without starting the server again. Elsewhere, the folders that the
/// installers of agents use follow: a server started by the system often has a short `PATH`.
pub fn search_path() -> OsString {
    let own = env::var_os("PATH").unwrap_or_default();
    #[cfg(windows)]
    return windows::search_path(own);
    #[cfg(not(windows))]
    with_usual(own, env::home_dir().as_deref())
}

/// Folders of the home folder where the installers of agents put a command.
#[cfg(not(windows))]
const OF_INSTALLERS: [&str; 2] = [".local/bin", ".opencode/bin"];

#[cfg(not(windows))]
fn with_usual(own: OsString, home: Option<&Path>) -> OsString {
    let Some(home) = home.filter(|home| home.is_absolute()) else {
        return own;
    };
    let mut folders: Vec<PathBuf> = env::split_paths(&own).collect();
    if own.is_empty() {
        folders.clear();
    }
    let before = folders.len();
    for folder in OF_INSTALLERS.map(|folder| home.join(folder)) {
        if !folders.contains(&folder) && folder.is_dir() {
            folders.push(folder);
        }
    }
    if folders.len() == before {
        return own;
    }
    env::join_paths(folders).unwrap_or(own)
}

/// The program behind a name or a path, looked for in the folders of `path`. `None` when
/// there is none.
pub fn find(name: &OsStr, path: &OsStr) -> Option<PathBuf> {
    let extensions = extensions();
    let as_path = Path::new(name);
    if as_path.components().count() > 1 || as_path.is_absolute() {
        return with_extension(as_path, &extensions);
    }
    env::split_paths(path)
        // An empty or relative entry would find what a project put there.
        .filter(|folder| folder.is_absolute())
        .find_map(|folder| with_extension(&folder.join(name), &extensions))
}

/// Like [`find`], and past a script that only starts another program. On Unix the name is
/// left as it is: the system looks for it.
pub fn resolve(name: &OsStr, path: &OsStr) -> Option<Program> {
    if cfg!(unix) {
        return Some(Program::alone(name.into()));
    }
    let found = find(name, path)?;
    if has_extension(&found, &["js", "mjs", "cjs"]) {
        let node = find(OsStr::new("node"), path)?;
        return Some(Program {
            path: node,
            args: vec![found.into()],
        });
    }
    let behind = has_extension(&found, &["cmd"])
        .then(|| behind_shim(&found, path))
        .flatten();
    Some(behind.unwrap_or_else(|| Program::alone(found)))
}

fn has_extension(path: &Path, wanted: &[&str]) -> bool {
    let extension = path.extension().and_then(OsStr::to_str);
    extension.is_some_and(|found| wanted.iter().any(|one| one.eq_ignore_ascii_case(found)))
}

/// Endings that make a file a program: none to add on Unix, `PATHEXT` on Windows.
fn extensions() -> Vec<String> {
    if cfg!(unix) {
        return Vec::new();
    }
    let known = env::var("PATHEXT").unwrap_or_default();
    let known: Vec<String> = known
        .split(';')
        .map(|one| one.trim().to_lowercase())
        .filter(|one| one.len() > 1 && one.starts_with('.'))
        .collect();
    match known.is_empty() {
        true => [".com", ".exe", ".bat", ".cmd"].map(Into::into).into(),
        false => known,
    }
}

fn with_extension(path: &Path, extensions: &[String]) -> Option<PathBuf> {
    if extensions.is_empty() {
        return is_executable(path).then(|| path.to_owned());
    }
    // npm puts a script for Unix shells next to `claude.cmd`, named `claude`.
    let has_one = path.extension().and_then(OsStr::to_str).is_some_and(|own| {
        let is_own = |one: &String| one[1..].eq_ignore_ascii_case(own);
        extensions.iter().any(is_own) || has_extension(path, &["js", "mjs", "cjs"])
    });
    if has_one && path.is_file() {
        return Some(path.to_owned());
    }
    extensions.iter().find_map(|extension| {
        let mut full = path.as_os_str().to_owned();
        full.push(extension);
        Some(PathBuf::from(full)).filter(|full| full.is_file())
    })
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// What an npm script starts: a program, or Node.js with a file.
fn behind_shim(shim: &Path, path: &OsStr) -> Option<Program> {
    let text = std::fs::read_to_string(shim).ok()?;
    let folder = shim.parent()?;
    let (needs_node, args, target) = parse_shim(&text)?;
    let target = target.split(['\\', '/']);
    let target = target.fold(folder.to_owned(), |at, part| match part {
        "" | "." => at,
        ".." => at.parent().map(Path::to_owned).unwrap_or(at),
        part => at.join(part),
    });
    if !target.is_file() {
        return None;
    }
    if !needs_node {
        return Some(Program::alone(target));
    }
    let own = folder.join("node.exe");
    let node = match own.is_file() {
        true => own,
        false => find(OsStr::new("node"), path)?,
    };
    let mut args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    args.push(target.into());
    Some(Program { path: node, args })
}

/// The last line of a script made by npm's `cmd-shim`, which is all it does:
/// `… "%_prog%" --flag "%dp0%\node_modules\x\cli.js" %*` or `"%dp0%\x.exe" %*`.
/// Returns whether Node.js runs it, the flags of Node.js, and the target below the script's
/// folder. `None` for any other script.
fn parse_shim(text: &str) -> Option<(bool, Vec<&str>, &str)> {
    const FOLDERS: [&str; 2] = [r"%dp0%\", r"%~dp0\"];
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("%*"));
    let line = lines.next()?.strip_suffix("%*")?.trim_end();
    if lines.next().is_some() {
        return None;
    }
    let (before, target) = line.strip_suffix('"')?.rsplit_once('"')?;
    let target = FOLDERS
        .iter()
        .find_map(|folder| target.strip_prefix(folder))?;
    if target.contains(['%', '^', '!']) {
        return None;
    }
    if let Some((_, flags)) = before.split_once("\"%_prog%\"") {
        let flags: Vec<&str> = flags.split_whitespace().collect();
        let simple = |flag: &&str| flag.starts_with('-') && !flag.contains(['%', '"', '^']);
        return flags.iter().all(simple).then_some((true, flags, target));
    }
    let is_program = target.to_ascii_lowercase().ends_with(".exe");
    (before.trim().trim_start_matches('@').is_empty() && is_program)
        .then(|| (false, Vec::new(), target))
}

/// The git to run. On Windows the real program instead of the launcher in front of it,
/// which would be one more process each time.
pub fn git() -> OsString {
    #[cfg(windows)]
    if let Some(git) = windows::git() {
        return git.into();
    }
    "git".into()
}

/// The Bash that comes with Git for Windows. Never the one of the Windows Subsystem for
/// Linux, which sees another file system. `None` where there is no such thing.
pub fn git_bash() -> Option<PathBuf> {
    #[cfg(windows)]
    return windows::git_bash();
    #[cfg(not(windows))]
    None
}

/// A program of Windows itself, whatever `PATH` says.
pub fn system(name: &str) -> PathBuf {
    let root = env::var_os("SystemRoot").map(PathBuf::from);
    let root = root.filter(|root| root.is_absolute());
    root.unwrap_or_else(|| r"C:\Windows".into())
        .join("System32")
        .join(name)
}

/// The folders of a `PATH`, joined without repeating any.
#[cfg_attr(unix, allow(dead_code, reason = "only Windows has several sources"))]
fn merge(sources: impl IntoIterator<Item = OsString>) -> OsString {
    let mut seen = Vec::new();
    let mut merged = Vec::new();
    for source in &sources.into_iter().collect::<Vec<_>>() {
        for folder in env::split_paths(source) {
            let text = folder.to_string_lossy();
            let key = text.trim_end_matches(['\\', '/']).to_lowercase();
            if !text.is_empty() && !seen.contains(&key) {
                seen.push(key);
                merged.push(folder);
            }
        }
    }
    // Fails for a folder with a quote in its name, which no entry can hold.
    env::join_paths(merged).unwrap_or_default()
}

#[cfg(windows)]
mod windows {
    use super::{OsStr, OsString, Path, PathBuf, env, find, merge};
    use std::{
        sync::{Mutex, PoisonError},
        time::{Duration, Instant},
    };
    use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

    const MACHINE: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
    const USER: &str = "Environment";
    /// Every git command asks: the settings are read again after this long.
    const FRESH: Duration = Duration::from_secs(5);

    type Known<K, V> = Mutex<Option<(Instant, K, V)>>;

    pub fn search_path(own: OsString) -> OsString {
        static KNOWN: Known<OsString, OsString> = Mutex::new(None);
        let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, from, path)) = &*known
            && at.elapsed() < FRESH
            && *from == own
        {
            return path.clone();
        }
        let settings = [(LOCAL_MACHINE, MACHINE), (CURRENT_USER, USER)]
            .into_iter()
            .filter_map(|(root, key)| setting(root, key, "Path"));
        let path = merge([own.clone()].into_iter().chain(settings).chain([usual()]));
        *known = Some((Instant::now(), own, path.clone()));
        path
    }

    fn setting(root: &Key, key: &str, name: &str) -> Option<OsString> {
        let text = root.open(key).ok()?.get_string(name).ok()?;
        Some(expand(&text, |name| env::var(name).ok()).into())
    }

    /// `%SystemRoot%\x` with the variable replaced. An unknown one stays as it is.
    pub fn expand(text: &str, value: impl Fn(&str) -> Option<String>) -> String {
        let mut done = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('%') {
            done.push_str(before);
            let known = after
                .split_once('%')
                .and_then(|(name, after)| Some((value(name)?, after)));
            match known {
                Some((value, after)) => {
                    done.push_str(&value);
                    rest = after;
                }
                None => {
                    done.push('%');
                    rest = after;
                }
            }
        }
        done + rest
    }

    /// Where agents and package managers put commands, on `PATH` or not.
    fn usual() -> OsString {
        const FOLDERS: &[(&str, &str)] = &[
            ("APPDATA", "npm"),
            ("LOCALAPPDATA", r"Programs\nodejs"),
            ("LOCALAPPDATA", r"Volta\bin"),
            ("LOCALAPPDATA", "pnpm"),
            ("LOCALAPPDATA", r"Microsoft\WindowsApps"),
            ("USERPROFILE", r".local\bin"),
            ("USERPROFILE", r".bun\bin"),
            ("USERPROFILE", r"scoop\shims"),
            ("ProgramFiles", r"Git\cmd"),
            ("LOCALAPPDATA", r"Programs\Git\cmd"),
        ];
        let folders = FOLDERS.iter().filter_map(|(root, folder)| {
            let root = env::var_os(root).filter(|root| !root.is_empty())?;
            Some(Path::new(&root).join(folder))
        });
        env::join_paths(folders).unwrap_or_default()
    }

    pub fn git() -> Option<PathBuf> {
        static KNOWN: Known<OsString, PathBuf> = Mutex::new(None);
        let path = super::search_path();
        let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, from, git)) = &*known
            && *from == path
            && git.is_file()
        {
            return Some(git.clone());
        }
        let git = past_launcher(find(OsStr::new("git"), &path)?);
        *known = Some((Instant::now(), path, git.clone()));
        Some(git)
    }

    /// `Git\mingw64\bin\git.exe` for `Git\cmd\git.exe`. In a Git Bash the launcher is
    /// needed: git would not find its own helpers for a hook.
    pub fn past_launcher(git: PathBuf) -> PathBuf {
        const BUILDS: [&str; 3] = ["mingw64", "clangarm64", "mingw32"];
        if env::var_os("MSYSTEM").is_some() {
            return git;
        }
        let is_launcher = git.parent().is_some_and(|folder| {
            ["cmd", "bin"].iter().any(|name| {
                folder
                    .file_name()
                    .is_some_and(|own| own.eq_ignore_ascii_case(name))
            })
        });
        let Some(root) = git.ancestors().nth(2).filter(|_| is_launcher) else {
            return git;
        };
        let real = BUILDS
            .iter()
            .map(|build| root.join(build).join(r"bin\git.exe"))
            .find(|real| real.is_file());
        real.unwrap_or(git)
    }

    pub fn git_bash() -> Option<PathBuf> {
        // `Git\cmd\git.exe`, or `Git\mingw64\bin\git.exe`.
        let git = git()?;
        git.ancestors()
            .skip(2)
            .take(2)
            .map(|root| root.join(r"bin\bash.exe"))
            .find(|bash| bash.is_file())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const START: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\n";
    const NODE: &str = "IF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  ";

    #[test]
    fn npm_scripts_are_understood_and_others_are_not() {
        let native = format!("{START}\"%dp0%\\node_modules\\a b\\bin\\claude.exe\"   %*\r\n");
        assert_eq!(
            parse_shim(&native),
            Some((false, vec![], r"node_modules\a b\bin\claude.exe"))
        );
        let node = format!("{START}{NODE}--no-warnings \"%dp0%\\..\\x\\cli.js\" %*\r\n");
        assert_eq!(
            parse_shim(&node),
            Some((true, vec!["--no-warnings"], r"..\x\cli.js"))
        );
        let old = "@\"%~dp0\\tool.exe\" %*";
        assert_eq!(parse_shim(old), Some((false, vec![], "tool.exe")));
        for other in [
            "",
            "@echo off\r\nnode x.js %*",
            "@echo off\r\ncall \"%dp0%\\a.cmd\" %*",
            "\"%dp0%\\a.cmd\" %*",
            "\"%dp0%\\%NAME%.exe\" %*",
            "\"%dp0%\\a.exe\" %*\r\n\"%dp0%\\b.exe\" %*",
            "\"%dp0%\\a.exe\" --with %1",
            "\"%_prog%\" %FLAGS% \"%dp0%\\a.js\" %*",
        ] {
            assert_eq!(parse_shim(other), None, "{other}");
        }
    }

    #[test]
    fn the_program_behind_a_script_must_exist() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("npm");
        fs::create_dir_all(bin.join("node_modules/x")).unwrap();
        let shim = bin.join("claude.cmd");
        fs::write(
            &shim,
            format!("{START}\"%dp0%\\node_modules\\x\\c.exe\" %*"),
        )
        .unwrap();
        assert_eq!(behind_shim(&shim, OsStr::new("")), None);
        let real = bin.join("node_modules").join("x").join("c.exe");
        fs::write(&real, "").unwrap();
        assert_eq!(
            behind_shim(&shim, OsStr::new("")),
            Some(Program::alone(real.clone()))
        );
        fs::write(
            &shim,
            format!("{START}{NODE}\"%dp0%\\node_modules\\x\\c.exe\" %*"),
        )
        .unwrap();
        assert_eq!(behind_shim(&shim, OsStr::new("")), None, "no Node.js");
        fs::write(bin.join("node.exe"), "").unwrap();
        let program = behind_shim(&shim, OsStr::new("")).unwrap();
        assert_eq!(program.path, bin.join("node.exe"));
        assert_eq!(program.args, [real.into_os_string()]);
    }

    #[test]
    fn folders_are_joined_once_in_their_order() {
        let join = |folders: &[&str]| env::join_paths(folders).unwrap();
        let merged = merge([join(&["/b", "/a"]), join(&["/A/", "/c", ""]), join(&["/b"])]);
        assert_eq!(merged, join(&["/b", "/a", "/c"]));
        assert_eq!(merge([]), "");
    }

    #[cfg(unix)]
    #[test]
    fn only_executables_in_absolute_folders_are_found() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        for (name, mode) in [("yes", 0o755), ("no", 0o644)] {
            fs::write(dir.path().join(name), "").unwrap();
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(dir.path().join(name), mode).unwrap();
        }
        let path = env::join_paths([Path::new("."), dir.path()]).unwrap();
        let found = |name: &str| find(OsStr::new(name), &path);
        assert_eq!(found("yes"), Some(dir.path().join("yes")));
        assert_eq!(found("no"), None);
        assert_eq!(found("missing"), None);
        assert_eq!(found("Cargo.toml"), None);
    }

    #[cfg(windows)]
    mod windows_tests {
        use super::super::{windows, *};
        use std::fs;

        #[test]
        fn commands_are_found_by_their_endings() {
            let dir = tempfile::tempdir().unwrap();
            for name in [
                "claude",
                "claude.cmd",
                "claude.ps1",
                "tool.exe",
                "tool.cmd",
                "x.js",
            ] {
                fs::write(dir.path().join(name), "").unwrap();
            }
            let path = dir.path().as_os_str();
            let found = |name: &str| {
                let found = find(OsStr::new(name), path)?;
                Some(found.file_name()?.to_str()?.to_lowercase())
            };
            assert_eq!(found("claude").as_deref(), Some("claude.cmd"));
            assert_eq!(found("tool").as_deref(), Some("tool.exe"));
            assert_eq!(found("tool.cmd").as_deref(), Some("tool.cmd"));
            assert_eq!(found("claude.ps1"), None);
            assert_eq!(found("missing"), None);
            let whole = dir.path().join("claude");
            assert_eq!(
                found(whole.to_str().unwrap()).as_deref(),
                Some("claude.cmd")
            );
            let program = resolve(OsStr::new("claude"), path).unwrap();
            assert!(program.is_script(), "not one of npm");
        }

        #[test]
        fn variables_in_settings_are_replaced() {
            let value = |name: &str| (name == "ROOT").then(|| r"C:\W".to_owned());
            for (text, expected) in [
                (r"%ROOT%\x;%ROOT%", r"C:\W\x;C:\W"),
                ("%NO%;%ROOT%", r"%NO%;C:\W"),
                ("100%", "100%"),
                ("%", "%"),
                ("", ""),
            ] {
                assert_eq!(windows::expand(text, value), expected);
            }
        }

        #[test]
        fn the_search_path_has_the_folders_of_windows() {
            let folders: Vec<_> = env::split_paths(&search_path()).collect();
            let system = system("cmd.exe");
            assert!(
                folders
                    .iter()
                    .any(|one| { crate::path::is_same(one, system.parent().unwrap()) })
            );
        }

        #[test]
        fn the_launcher_of_git_is_passed() {
            let dir = tempfile::tempdir().unwrap();
            let git = dir.path().join(r"Git\cmd\git.exe");
            assert_eq!(windows::past_launcher(git.clone()), git);
            let real = dir.path().join(r"Git\mingw64\bin\git.exe");
            fs::create_dir_all(real.parent().unwrap()).unwrap();
            fs::write(&real, "").unwrap();
            if env::var_os("MSYSTEM").is_none() {
                assert_eq!(windows::past_launcher(git), real);
                assert_eq!(windows::past_launcher(real.clone()), real);
            }
        }
    }
}
