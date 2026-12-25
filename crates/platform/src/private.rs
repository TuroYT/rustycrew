//! Files and folders that only their owner can read.

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

/// Creates a folder and its parents, those that do not exist yet for their owner only.
/// On Unix, existing ones are left alone. On Windows an empty one is taken over as well:
/// files get the rules of their folder there, and SQLite makes files of its own.
pub fn create_dir(folder: &Path) -> io::Result<()> {
    imp::create_dir(folder)
}

/// A new file, private from its first byte. Fails when there already is one.
pub fn create_new(path: &Path) -> io::Result<File> {
    imp::open(path, true)
}

/// Creates the file if it is missing, keeps what it holds, and makes it private.
pub fn create(path: &Path) -> io::Result<()> {
    imp::open(path, false).map(drop)
}

/// Makes a file private if there is one.
pub fn restrict_if_exists(path: &Path) -> io::Result<()> {
    match imp::restrict(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `folder` and the parents of it that do not exist, the outermost first.
#[cfg_attr(
    unix,
    allow(dead_code, reason = "Unix gives the mode when it creates them")
)]
fn missing(folder: &Path) -> Vec<PathBuf> {
    let mut missing: Vec<PathBuf> = folder
        .ancestors()
        .take_while(|folder| !folder.as_os_str().is_empty() && !folder.exists())
        .map(Path::to_owned)
        .collect();
    missing.reverse();
    missing
}

#[cfg(unix)]
mod imp {
    use std::{
        fs::{self, DirBuilder, File, OpenOptions, Permissions},
        io,
        os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
        path::Path,
    };

    const FILE_MODE: u32 = 0o600;
    const DIR_MODE: u32 = 0o700;

    pub fn create_dir(folder: &Path) -> io::Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(DIR_MODE)
            .create(folder)
    }

    pub fn open(path: &Path, new: bool) -> io::Result<File> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .create_new(new)
            .truncate(false)
            .mode(FILE_MODE)
            .open(path)?;
        if !new {
            restrict(path)?;
        }
        Ok(file)
    }

    pub fn restrict(path: &Path) -> io::Result<()> {
        let mode = fs::metadata(path)?.permissions().mode() & 0o777;
        if mode == FILE_MODE {
            return Ok(());
        }
        fs::set_permissions(path, Permissions::from_mode(FILE_MODE))
    }
}

#[cfg(windows)]
mod imp {
    use super::missing;
    use crate::win32;
    use std::{
        fs::{self, File, OpenOptions},
        io,
        os::windows::fs::OpenOptionsExt,
        path::Path,
    };

    const GENERIC_WRITE: u32 = 0x4000_0000;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    /// Needed to open a folder.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const ERROR_INVALID_FUNCTION: i32 = 1;
    const ERROR_NOT_SUPPORTED: i32 = 50;

    pub fn create_dir(folder: &Path) -> io::Result<()> {
        let empty = fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_none());
        if empty {
            return restrict_folder(folder);
        }
        for folder in missing(folder) {
            match fs::create_dir(&folder) {
                Ok(()) => restrict_folder(&folder)?,
                // Another program was faster.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        // Says what is wrong when something else is there.
        fs::create_dir_all(folder)
    }

    pub fn open(path: &Path, new: bool) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create(true)
            .create_new(new)
            .truncate(false)
            .access_mode(GENERIC_WRITE | READ_CONTROL | WRITE_DAC);
        if new {
            // Nobody opens it before the rules below apply.
            options.share_mode(0);
        }
        let file = options.open(path)?;
        restrict_handle(&file, false)?;
        Ok(file)
    }

    pub fn restrict(path: &Path) -> io::Result<()> {
        let mut options = OpenOptions::new();
        let file = options.access_mode(READ_CONTROL | WRITE_DAC).open(path)?;
        restrict_handle(&file, false)
    }

    fn restrict_folder(path: &Path) -> io::Result<()> {
        let folder = OpenOptions::new()
            .access_mode(READ_CONTROL | WRITE_DAC)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        restrict_handle(&folder, true)
    }

    fn restrict_handle(file: &File, is_folder: bool) -> io::Result<()> {
        match win32::make_private(file, is_folder) {
            // A USB stick, for instance, knows no owners.
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED)
                ) =>
            {
                tracing::warn!("this disk cannot keep files private: {error}");
                Ok(())
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    /// Who may use a file, in the words of the system.
    #[cfg(windows)]
    fn rules(path: &Path) -> Vec<String> {
        let output = std::process::Command::new("icacls")
            .arg(path)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let shown = path.to_str().unwrap();
        text.lines()
            .map(|line| line.trim_start_matches(shown).trim().to_owned())
            .take_while(|line| !line.is_empty())
            .collect()
    }

    #[cfg(windows)]
    #[track_caller]
    fn assert_private(path: &Path) {
        let user = std::env::var("USERNAME").unwrap().to_lowercase();
        let rules = rules(path);
        assert_eq!(rules.len(), 2, "{rules:?}");
        assert!(
            rules.iter().any(|rule| rule.to_lowercase().contains(&user)),
            "{rules:?}"
        );
        assert!(
            rules.iter().any(|rule| rule.contains("SYSTEM")),
            "{rules:?}"
        );
    }

    #[cfg(unix)]
    #[track_caller]
    fn assert_private(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }

    #[test]
    fn new_folders_and_files_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("a/b");
        create_dir(&folder).unwrap();
        create_dir(&folder).unwrap();
        assert_private(&folder);
        assert_private(&dir.path().join("a"));

        let path = folder.join("secret");
        create_new(&path).unwrap().write_all(b"x").unwrap();
        assert_private(&path);
        let error = create_new(&path).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn an_existing_file_keeps_its_content_and_becomes_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        fs::write(&path, "kept").unwrap();
        create(&path).unwrap();
        assert_private(&path);
        assert_eq!(fs::read(&path).unwrap(), b"kept");
        restrict_if_exists(&dir.path().join("missing")).unwrap();
        let other = dir.path().join("other");
        fs::write(&other, "x").unwrap();
        restrict_if_exists(&other).unwrap();
        assert_private(&other);
    }

    #[test]
    fn a_folder_below_a_file_cannot_be_made() {
        let file = tempfile::NamedTempFile::new().unwrap();
        assert!(create_dir(&file.path().join("x")).is_err());
        assert!(create_dir(file.path()).is_err());
    }

    /// What the database makes next to itself is covered by its folder.
    #[cfg(windows)]
    #[test]
    fn plain_files_of_a_private_folder_are_private_too() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("made by the user");
        fs::create_dir(&empty).unwrap();
        create_dir(&empty).unwrap();
        for folder in [empty, dir.path().join("made by us")] {
            create_dir(&folder).unwrap();
            fs::write(folder.join("plain"), "x").unwrap();
            assert_private(&folder.join("plain"));
        }
    }
}
