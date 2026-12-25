//! `FoldersBrowse`: folders of the server, to pick a project.

use super::{Reply, invalid, paths};
use crate::util::internal;
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::{rpc::*, *};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// A folder with more entries than this shows its first ones, in the order shown.
const MAX_FOLDERS: usize = 5_000;

/// What stands above the drives of Windows, and lists them.
const DRIVES: &str = "/";

pub async fn folders(call: FoldersBrowse) -> Reply<FolderListing> {
    let start = match call.path {
        Some(path) if cfg!(windows) && path.trim() == DRIVES => {
            return tokio::task::spawn_blocking(drives).await.map_err(internal);
        }
        Some(path) => paths::expand(&path)?,
        None => paths::home()?,
    };
    tokio::task::spawn_blocking(move || listing(&start))
        .await
        .map_err(internal)?
}

fn drives() -> FolderListing {
    let found = ('A'..='Z')
        .map(|letter| format!("{letter}:\\"))
        .filter(|drive| Path::new(drive).is_dir());
    let folders = found.map(|drive| DirEntry {
        name: drive.clone(),
        is_git: Path::new(&drive).join(".git").exists(),
        path: drive,
        is_dir: true,
    });
    FolderListing {
        path: DRIVES.into(),
        parent: None,
        folders: folders.collect(),
    }
}

fn listing(start: &Path) -> Reply<FolderListing> {
    let path = paths::canonical(start)?;
    if !path.is_dir() {
        return Err(invalid(format!("{} is not a folder.", path.display())));
    }
    let read = fs::read_dir(&path).map_err(|error| paths::explain(&path, &error))?;
    let mut folders: Vec<DirEntry> = read
        .filter_map(Result::ok)
        .filter_map(|entry| folder_entry(&entry.path()))
        .collect();
    folders.sort_by(|a, b| {
        hidden(&a.name)
            .cmp(&hidden(&b.name))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    folders.truncate(MAX_FOLDERS);
    Ok(FolderListing {
        path: paths::text(&path)?,
        parent: match path.parent() {
            Some(parent) => paths::text(parent).ok(),
            None => cfg!(windows).then(|| DRIVES.into()),
        },
        folders,
    })
}

fn hidden(name: &str) -> bool {
    name.starts_with('.')
}

/// A folder, or a link to one. Anything the server cannot look at is not offered.
fn folder_entry(path: &Path) -> Option<DirEntry> {
    let name = path.file_name()?.to_str()?.to_owned();
    // Follows links: a link to a folder is a folder to a person.
    if !fs::metadata(path).ok()?.is_dir() {
        return None;
    }
    let resolved: PathBuf = canonicalize(path).unwrap_or_else(|_| path.to_owned());
    Some(DirEntry {
        name,
        path: paths::text(path).ok()?,
        is_dir: true,
        is_git: resolved.join(".git").exists(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::ErrorCode;

    #[test]
    fn folders_come_alone_with_hidden_ones_last() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize(dir.path()).unwrap();
        for folder in ["beta", "Alpha", ".config", "repo/.git"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        fs::write(root.join("file.txt"), "x").unwrap();
        let shown = listing(&root).unwrap();
        let names: Vec<_> = shown.folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta", "repo", ".config"]);
        assert_eq!(shown.path, root.to_str().unwrap());
        assert_eq!(
            shown.parent.as_deref(),
            root.parent().and_then(|parent| parent.to_str())
        );
        let git: Vec<_> = shown.folders.iter().filter(|f| f.is_git).collect();
        assert_eq!(git.len(), 1);
        assert_eq!(git[0].name, "repo");
        assert_eq!(git[0].path, root.join("repo").to_str().unwrap());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn drives_stand_above_their_folders() {
        let root = listing(Path::new(r"C:\")).unwrap();
        assert_eq!(root.path, r"C:\");
        let path = root.parent.clone();
        let above = folders(FoldersBrowse { path }).await.unwrap();
        assert_eq!(above.parent, None);
        assert!(above.folders.iter().any(|drive| drive.path == r"C:\"));
    }

    #[test]
    fn the_root_has_no_parent_and_an_empty_folder_lists_nothing() {
        #[cfg(unix)]
        assert_eq!(listing(Path::new("/")).unwrap().parent, None);
        let dir = tempfile::tempdir().unwrap();
        assert!(listing(dir.path()).unwrap().folders.is_empty());
    }

    #[test]
    fn links_to_folders_are_folders_and_broken_links_are_left_out() {
        use rustycrew_platform::testing::link_folder;
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize(dir.path()).unwrap();
        fs::create_dir(root.join("real")).unwrap();
        fs::create_dir(root.join("gone")).unwrap();
        link_folder(&root.join("real"), &root.join("link"));
        link_folder(&root.join("gone"), &root.join("broken"));
        fs::remove_dir(root.join("gone")).unwrap();
        let names: Vec<_> = listing(&root)
            .unwrap()
            .folders
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(names, ["link", "real"]);
    }

    #[test]
    fn mistakes_are_explained() {
        let dir = tempfile::tempdir().unwrap();
        let missing = listing(&dir.path().join("not/here")).unwrap_err();
        assert_eq!(missing.code, ErrorCode::NotFound);
        let file = dir.path().join("file");
        fs::write(&file, "x").unwrap();
        let error = listing(&file).unwrap_err();
        assert_eq!(error.code, ErrorCode::Invalid);
        assert!(
            error.message.contains("is not a folder"),
            "{}",
            error.message
        );
    }

    // Windows words the same error, for folders nobody can make by hand here.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_opened_says_so() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let result = listing(&locked);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        // Running as root can open anything.
        if let Err(error) = result {
            assert!(error.message.contains("not allowed"), "{}", error.message);
        }
    }
}
