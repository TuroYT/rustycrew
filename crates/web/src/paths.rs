//! Paths of the server, which may run on Windows whatever this browser runs on.

/// Whether a path is written as on Windows, from its start: `C:\folder`, `c:/folder` or
/// `\\server\share`.
pub fn is_windows(path: &str) -> bool {
    match path.as_bytes() {
        [drive, b':', b'/' | b'\\', ..] => drive.is_ascii_alphabetic(),
        [b'\\', b'\\', ..] => true,
        _ => false,
    }
}

pub fn is_absolute(path: &str) -> bool {
    path.starts_with('/') || is_windows(path)
}

/// Where the last slash of a path is. Elsewhere than on Windows a name may hold a `\`.
pub fn last_slash(path: &str) -> Option<usize> {
    if is_windows(path) {
        path.rfind(['/', '\\'])
    } else {
        path.rfind('/')
    }
}

/// `folder` followed by one slash, of the kind it has.
pub fn slashed(folder: &str) -> String {
    let end = folder.len().checked_sub(1);
    if end.is_none() || last_slash(folder) == end {
        folder.to_owned()
    } else if is_windows(folder) && !folder.contains('/') {
        format!("{folder}\\")
    } else {
        format!("{folder}/")
    }
}

/// The whole path of what a folder calls `path`, which always has plain slashes.
pub fn join(folder: &str, path: &str) -> String {
    let start = slashed(folder);
    match start.ends_with('\\') && is_windows(folder) {
        true => start + &path.replace('/', r"\"),
        false => start + path,
    }
}

/// The last name in a path.
pub fn file_name(path: &str) -> &str {
    let path = match last_slash(path) {
        Some(at) if at + 1 == path.len() => &path[..at],
        _ => path,
    };
    &path[last_slash(path).map_or(0, |at| at + 1)..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_are_known_by_their_start() {
        for path in [r"C:\", "c:/x", r"Z:\é", r"\\server\share"] {
            assert!(is_windows(path) && is_absolute(path), "{path}");
        }
        for path in ["", "C:", "C:x", "/c/x", r"a\b", "é:/x", "http://x"] {
            assert!(!is_windows(path), "{path}");
        }
        assert!(is_absolute("/x") && !is_absolute("x"));
    }

    #[test]
    fn a_folder_gets_one_slash_of_its_kind() {
        for (folder, wanted) in [
            ("", ""),
            ("/", "/"),
            ("/a", "/a/"),
            (r"/a\", r"/a\/"),
            (r"C:\", r"C:\"),
            (r"C:\é", r"C:\é\"),
            ("C:/a", "C:/a/"),
            ("~", "~/"),
        ] {
            assert_eq!(slashed(folder), wanted, "{folder}");
        }
    }

    #[test]
    fn whole_paths_have_the_slashes_of_their_system() {
        for (folder, path, wanted) in [
            ("/a", "b/c", "/a/b/c"),
            ("/a/", "b", "/a/b"),
            ("/", "é", "/é"),
            (r"/a\", "b/c", r"/a\/b/c"),
            (r"C:\a", "b/é", r"C:\a\b\é"),
            (r"C:\", "b/c", r"C:\b\c"),
            ("C:/a", "b/c", "C:/a/b/c"),
        ] {
            assert_eq!(join(folder, path), wanted, "{folder} {path}");
        }
    }

    #[test]
    fn names_end_paths() {
        for (path, name) in [
            ("", ""),
            ("/", ""),
            ("/a/é", "é"),
            ("/a/b/", "b"),
            (r"/a/b\c", r"b\c"),
            (r"C:\a\é", "é"),
            (r"C:\a/b\", "b"),
            ("x", "x"),
        ] {
            assert_eq!(file_name(path), name, "{path}");
        }
    }
}
