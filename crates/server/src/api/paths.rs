//! Paths typed by a person: `~` expansion, canonical form and readable file system errors.

use rustycrew_platform::path;
use rustycrew_proto::{ErrorCode, RpcError};
use std::{
    io,
    path::{Path, PathBuf},
};

/// `~` and `~/folder` stand for the home folder of the user running the server.
pub fn expand(input: &str) -> Result<PathBuf, RpcError> {
    let invalid = |message: String| Err(RpcError::new(ErrorCode::Invalid, message));
    let input = input.trim();
    if input.is_empty() {
        return invalid("Enter a folder.".into());
    }
    if input.contains('\0') {
        return invalid("A path cannot contain a null character.".into());
    }
    let path = match input.strip_prefix('~') {
        Some("") => home()?,
        Some(rest) if rest.starts_with(std::path::is_separator) => {
            home()?.join(rest.trim_start_matches(std::path::is_separator))
        }
        Some(_) => return invalid("Only ~ and ~/folder are understood, not ~user.".into()),
        None => PathBuf::from(input),
    };
    if !path.is_absolute() {
        let start = if cfg!(windows) { r"C:\" } else { "/" };
        return invalid(format!(
            "{input} is not an absolute path. Start with {start} or ~."
        ));
    }
    Ok(path::plain(path))
}

pub fn home() -> Result<PathBuf, RpcError> {
    std::env::home_dir().ok_or_else(|| {
        RpcError::new(
            ErrorCode::Internal,
            "The home folder of this server is unknown.",
        )
    })
}

/// The path with every link resolved. Fails when it does not exist.
pub fn canonical(path: &Path) -> Result<PathBuf, RpcError> {
    path::canonicalize(path).map_err(|error| explain(path, &error))
}

/// UTF-8 text for the clients, which only deal in strings.
pub fn text(path: &Path) -> Result<String, RpcError> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        RpcError::new(
            ErrorCode::Invalid,
            format!("The path {} is not valid UTF-8.", path.display()),
        )
    })
}

/// What happened to `path`, in words for the person who picked it.
pub fn explain(path: &Path, error: &io::Error) -> RpcError {
    let shown = path.display();
    let (code, message) = match error.kind() {
        io::ErrorKind::NotFound => (ErrorCode::NotFound, format!("{shown} does not exist.")),
        io::ErrorKind::PermissionDenied => (
            ErrorCode::Invalid,
            format!("RustyCrew is not allowed to open {shown}. Check its permissions."),
        ),
        io::ErrorKind::NotADirectory => (ErrorCode::Invalid, format!("{shown} is not a folder.")),
        io::ErrorKind::IsADirectory => (ErrorCode::Invalid, format!("{shown} is a folder.")),
        io::ErrorKind::StorageFull => (ErrorCode::External, "The disk is full.".into()),
        io::ErrorKind::ReadOnlyFilesystem => (
            ErrorCode::External,
            format!("{shown} is on a read-only file system."),
        ),
        _ => (ErrorCode::External, format!("Cannot use {shown}: {error}.")),
    };
    RpcError::new(code, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_and_absolute_paths_are_understood() {
        let home = home().unwrap();
        assert_eq!(expand("~").unwrap(), home);
        assert_eq!(expand("  ~/work/app ").unwrap(), home.join("work/app"));
        assert_eq!(expand("~//x").unwrap(), home.join("x"));
        #[cfg(unix)]
        assert_eq!(expand("/tmp/a").unwrap(), PathBuf::from("/tmp/a"));
        #[cfg(windows)]
        for (typed, meant) in [
            (r"C:\a b", r"C:\a b"),
            (r"\\?\C:\a", r"C:\a"),
            ("c:/a", r"c:\a"),
            (r"\\nas\share\a", r"\\nas\share\a"),
        ] {
            assert_eq!(expand(typed).unwrap(), PathBuf::from(meant), "{typed}");
        }
        #[cfg(windows)]
        assert_eq!(expand(r"~\a").unwrap(), home.join("a"));
    }

    #[test]
    fn other_input_is_refused_with_a_reason() {
        let of_windows: &[&str] = if cfg!(windows) {
            &["C:", "C:a", r"\a", "/a"]
        } else {
            &[]
        };
        let everywhere = ["", "   ", "relative/dir", "~root/x", "a\0b", "."];
        for bad in everywhere.iter().chain(of_windows) {
            let error = expand(bad).unwrap_err();
            assert_eq!(error.code, ErrorCode::Invalid, "{bad:?}");
            assert!(!error.message.is_empty());
        }
    }

    #[test]
    fn errors_name_the_path() {
        let nowhere = std::env::temp_dir().join("rustycrew-not-here");
        let missing = canonical(&nowhere).unwrap_err();
        assert_eq!(missing.code, ErrorCode::NotFound);
        assert!(missing.message.contains(nowhere.to_str().unwrap()));
        let denied = explain(
            Path::new("/root/secret"),
            &io::Error::from(io::ErrorKind::PermissionDenied),
        );
        assert!(denied.message.contains("not allowed"));
    }

    #[cfg(unix)]
    #[test]
    fn paths_that_are_not_utf8_are_refused() {
        use std::os::unix::ffi::OsStrExt;
        let odd = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/\xff"));
        assert_eq!(text(odd).unwrap_err().code, ErrorCode::Invalid);
        assert_eq!(text(Path::new("/tmp/é")).unwrap(), "/tmp/é");
    }
}
