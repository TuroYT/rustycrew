//! Paths in the form people, git and agents use.
//!
//! Windows has a second form, `\\?\C:\folder`, that few programs understand. The standard
//! library returns it when it resolves a path, and uses it by itself for long ones, so it
//! never has to be shown or passed on.

use std::{
    io,
    path::{Component, Path, PathBuf, Prefix},
};

/// The path with every link resolved, in the form of the system: `C:\folder`, never
/// `\\?\C:\folder`. On Windows it also has the capitals and the long names of the disk.
pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let path = path.as_ref();
    let real = plain(path.canonicalize()?);
    if is_on_drive(path) && !is_on_drive(&real) {
        // A network folder with a letter: programs cannot start in `\\server\share`.
        return std::path::absolute(path);
    }
    Ok(real)
}

fn is_on_drive(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    )
}

/// `\\?\C:\x` as `C:\x`, and `\\?\UNC\server\share` as `\\server\share`. A name that only
/// exists in the long form keeps it: the short one would lead somewhere else.
pub fn plain(path: PathBuf) -> PathBuf {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return path;
    };
    let mut plain = match prefix.kind() {
        Prefix::VerbatimDisk(drive) => format!("{}:\\", char::from(drive)).into(),
        Prefix::VerbatimUNC(server, share) => {
            let mut root = std::ffi::OsString::from(r"\\");
            root.push(server);
            root.push("\\");
            root.push(share);
            root.push("\\");
            PathBuf::from(root)
        }
        _ => return path,
    };
    for component in components {
        match component {
            Component::RootDir => {}
            Component::Normal(name) if name.to_str().is_none_or(is_plain_name) => plain.push(name),
            _ => return path,
        }
    }
    plain
}

/// Whether Windows takes a name as it is. It gives special meaning to some, such as `NUL`,
/// `file:stream` and `name.`, wherever they stand in a path.
pub fn is_plain_name(name: &str) -> bool {
    const DEVICES: &[&str] = &["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let numbered = |device: &str| {
        let number = stem
            .get(..3)
            .filter(|start| start.eq_ignore_ascii_case(device));
        let number = number.and_then(|_| stem.get(3..));
        number.is_some_and(|rest| {
            let mut rest = rest.chars();
            matches!(rest.next(), Some('0'..='9' | '¹' | '²' | '³')) && rest.next().is_none()
        })
    };
    let is_device = DEVICES
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
        || numbered("COM")
        || numbered("LPT");
    let forbidden =
        |c: char| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c < ' ';
    !name.is_empty() && !is_device && !name.ends_with(['.', ' ']) && !name.contains(forbidden)
}

/// The rest of `path` below `root`. On Windows capitals make no difference, and neither
/// does the direction of the slashes, nor the long form of `path`.
pub fn strip_prefix(path: &Path, root: &Path) -> Option<PathBuf> {
    let path = plain(path.to_owned());
    let mut rest = path.components();
    for wanted in root.components() {
        if !same_component(rest.next()?, wanted) {
            return None;
        }
    }
    Some(rest.as_path().to_owned())
}

/// Whether both name the same place, read as [`strip_prefix`] does.
pub fn is_same(a: &Path, b: &Path) -> bool {
    strip_prefix(a, b).is_some_and(|rest| rest.as_os_str().is_empty())
}

fn same_component(a: Component<'_>, b: Component<'_>) -> bool {
    if a == b {
        return true;
    }
    let lower = |one: Component<'_>| one.as_os_str().to_string_lossy().to_lowercase();
    // A component is a prefix, the root or a name: only equal kinds can have equal texts.
    cfg!(windows) && lower(a) == lower(b)
}

/// Whether both begin on the same drive or network folder. Always true on Unix. Nothing is
/// looked up, so another machine never hears of it.
pub fn is_same_disk(a: &Path, b: &Path) -> bool {
    let disk = |path: &Path| match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                Some(char::from(drive.to_ascii_uppercase()).to_string())
            }
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                let [server, share] = [server, share].map(|name| name.to_string_lossy());
                Some(format!("{server}\\{share}").to_lowercase())
            }
            _ => Some(prefix.as_os_str().to_string_lossy().into_owned()),
        },
        _ => None,
    };
    disk(a) == disk(b)
}

/// How to show a path of an agent: relative inside one of `roots`, which are forms of the
/// same folder, untouched outside.
pub fn shorten<'a>(path: &str, roots: impl IntoIterator<Item = &'a PathBuf>) -> String {
    let inside = roots
        .into_iter()
        .find_map(|root| strip_prefix(Path::new(path), root));
    match inside {
        Some(inside) if inside.as_os_str().is_empty() => ".".to_owned(),
        Some(inside) => with_slashes(&inside.to_string_lossy()),
        None => path.to_owned(),
    }
}

/// `a/b` for what Windows writes `a\b`: how git and the clients name files.
pub fn with_slashes(path: &str) -> String {
    match cfg!(windows) {
        true => path.replace('\\', "/"),
        false => path.to_owned(),
    }
}

/// What tells a folder or file that exists from every other, however its path is spelled: disks
/// can take several spellings for one name, and only they know which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity(#[cfg(unix)] (u64, u64), #[cfg(not(unix))] PathBuf);

impl Identity {
    /// Links are followed. `None` when nothing is there, an error when that cannot be known.
    pub fn of(path: &Path) -> std::io::Result<Option<Self>> {
        #[cfg(unix)]
        let found = {
            use std::os::unix::fs::MetadataExt;
            path.metadata().map(|meta| Self((meta.dev(), meta.ino())))
        };
        // The path as the disk has it, never as it was typed.
        #[cfg(not(unix))]
        let found = std::fs::canonicalize(path).map(Self);
        match found {
            Ok(found) => Ok(Some(found)),
            Err(error) => match error.kind() {
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => Ok(None),
                _ => Err(error),
            },
        }
    }
}

/// Whether this user may look things up in a folder. Windows only tells whether it is there.
pub fn may_enter(folder: &Path) -> bool {
    #[cfg(unix)]
    return rustix::fs::access(folder, rustix::fs::Access::EXEC_OK).is_ok();
    #[cfg(not(unix))]
    folder.exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_a_meaning_of_their_own_are_known() {
        for odd in [
            "",
            "NUL",
            "nul",
            "nul.txt",
            "Con",
            "aux.",
            "COM1",
            "lpt9.log",
            "com¹",
            "nul .txt",
            "file:stream",
            "C:",
            "name.",
            "name ",
            "a?b",
            "a*",
            "a\\b",
            "a/b",
            "CONIN$",
            "a\u{1}",
        ] {
            assert!(!is_plain_name(odd), "{odd:?}");
        }
        for plain in [
            "a",
            ".git",
            "console",
            "com",
            "COM10",
            "com¹0",
            "nulls",
            "é.txt",
            "a b",
            "...a",
            "lpt",
            "auxiliary.rs",
            "~",
        ] {
            assert!(is_plain_name(plain), "{plain:?}");
        }
    }

    #[test]
    fn a_folder_is_taken_off_only_as_a_whole() {
        let strip = |path: &str, root: &str| {
            strip_prefix(Path::new(path), Path::new(root)).map(|rest| rest.display().to_string())
        };
        assert_eq!(strip("/work/a", "/work").as_deref(), Some("a"));
        assert_eq!(strip("/work", "/work").as_deref(), Some(""));
        assert_eq!(strip("/workshop/a", "/work"), None);
        assert_eq!(strip("/", "/work"), None);
        assert!(is_same(Path::new("/work/"), Path::new("/work")));
        assert!(!is_same(Path::new("/work/a"), Path::new("/work")));
        let other_case = is_same(Path::new("/Work"), Path::new("/work"));
        assert_eq!(other_case, cfg!(windows));
    }

    #[test]
    fn disks_are_told_apart_without_a_look() {
        assert!(is_same_disk(Path::new("/a"), Path::new("/b/c")));
        #[cfg(windows)]
        for (a, b, same) in [
            (r"C:\a", r"c:\b", true),
            (r"\\?\C:\a", r"C:\", true),
            (r"C:\a", r"D:\a", false),
            (r"\\s\x\a", r"C:\a", false),
            (r"\\s\x\a", r"\\?\UNC\S\X\b", true),
            (r"\\s\x\a", r"\\s\y\a", false),
            (r"\\.\pipe\a", r"C:\a", false),
        ] {
            assert_eq!(is_same_disk(Path::new(a), Path::new(b)), same, "{a} {b}");
        }
    }

    #[test]
    fn paths_are_shortened_inside_only() {
        let roots = [PathBuf::from("/link"), "/work".into()];
        let short = |path: &str| shorten(path, &roots);
        assert_eq!(short("/work/src/a.rs"), "src/a.rs");
        assert_eq!(short("/link/a.rs"), "a.rs");
        assert_eq!(short("/work"), ".");
        assert_eq!(short("/workshop/a"), "/workshop/a");
        assert_eq!(short("a.rs"), "a.rs");
        assert_eq!(short(""), "");
        #[cfg(windows)]
        {
            let roots = [PathBuf::from(r"C:\Work")];
            assert_eq!(shorten(r"c:\work\src\a.rs", &roots), "src/a.rs");
            assert_eq!(shorten(r"D:\Work\a.rs", &roots), r"D:\Work\a.rs");
        }
    }

    #[cfg(windows)]
    #[test]
    fn long_forms_become_plain_unless_that_changes_the_place() {
        for (long, short) in [
            (r"\\?\C:\Users\é", r"C:\Users\é"),
            (r"\\?\C:\", r"C:\"),
            (r"\\?\UNC\server\share\x", r"\\server\share\x"),
            (r"C:\already", r"C:\already"),
            (r"\\?\C:\a\nul", r"\\?\C:\a\nul"),
            (r"\\?\C:\a.\b", r"\\?\C:\a.\b"),
        ] {
            assert_eq!(plain(long.into()), PathBuf::from(short), "{long}");
        }
        let long = format!(r"\\?\C:\{}", "long\\".repeat(80));
        assert!(!plain(long.into()).to_str().unwrap().starts_with(r"\\?"));
        assert!(is_same(Path::new(r"c:\WORK/a"), Path::new(r"C:\work\A")));
        assert_eq!(with_slashes(r"a\b"), "a/b");
    }

    #[test]
    fn a_real_folder_keeps_a_form_that_works() {
        let dir = tempfile::tempdir().unwrap();
        let deep = dir.path().join("Some Folder").join("d".repeat(120));
        let deep = deep.join("e".repeat(120));
        std::fs::create_dir_all(&deep).unwrap();
        let real = canonicalize(&deep).unwrap();
        assert!(!real.to_str().unwrap().contains('?'));
        std::fs::write(real.join("file"), "x").unwrap();
        assert!(deep.join("file").exists());
        assert!(canonicalize(dir.path().join("missing")).is_err());
        #[cfg(windows)]
        {
            let other = dir.path().join("SOME folder");
            assert!(canonicalize(other).unwrap().ends_with("Some Folder"));
        }
    }
}
