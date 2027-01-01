//! Whether a folder may become a project.
//!
//! A folder that was copied or unpacked can hold a `.git/config` that names programs, and
//! settings that an agent obeys. Everything that starts a program in a folder needs a project,
//! so a folder that nobody vouched for never becomes one: here it is only looked at, by reading
//! files and never by starting git. What is a project already was vouched for before.

use super::{Reply, conflict, invalid, not_found, paths};
use crate::{Shared, util::internal};
use rustycrew_platform::path::{canonicalize, may_enter};
use rustycrew_proto::{ErrorCode, Project, RpcError, Thread, UntrustedFolder, Workspace};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

/// Git refuses a larger `.git` file.
const MAX_GIT_FILE: u64 = 1024 * 1024;

/// Who vouches for a folder.
#[derive(Clone, Copy, Debug)]
pub enum Word<'a> {
    /// RustyCrew made the folder itself.
    Ours,
    /// What a person was asked about and said yes to.
    Person(Option<&'a UntrustedFolder>),
}

/// Refuses a folder that nobody vouched for. `folder` is canonical.
pub fn check(folder: &Path, word: Word<'_>, projects: &[Project]) -> Reply<()> {
    let Word::Person(said) = word else {
        return Ok(());
    };
    match question(folder, projects)? {
        // Compared in full: a link or a `.git` file that leads elsewhere since the question
        // makes it another one.
        Some(asked) if said != Some(&asked) => Err(refusal(asked)),
        _ => Ok(()),
    }
}

/// What to ask a person about a folder that is not a project. `None` for the worktrees of
/// `projects`. `folder` is canonical.
pub fn question(folder: &Path, projects: &[Project]) -> Reply<Option<UntrustedFolder>> {
    let known = |project: &Project| is_worktree_of(folder, Path::new(&project.path));
    if projects.iter().any(known) {
        return Ok(None);
    }
    describe(folder).map(Some)
}

/// A canonical folder as a person has to see it.
pub fn describe(folder: &Path) -> Reply<UntrustedFolder> {
    let repository = outside(folder).map_err(|git| {
        invalid(format!(
            "{} is not a repository in its usual form, so it is unknown what git would use here. Repair or remove it, then try again.",
            git.display()
        ))
    })?;
    Ok(UntrustedFolder {
        path: paths::text(folder)?,
        repository,
    })
}

pub fn refusal(folder: UntrustedFolder) -> RpcError {
    let message = format!(
        "Nobody said yet that {} can be trusted, so it was not opened. If this page did not ask you, update the app and try again.",
        folder.path
    );
    RpcError {
        untrusted: Some(folder),
        ..RpcError::new(ErrorCode::Conflict, message)
    }
}

/// The bytes of a file that git reads whole. `None` when there is none, or no plain one: a pipe
/// could keep the reader waiting.
fn read(file: &Path, limit: u64) -> Option<Vec<u8>> {
    if !file.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let head = File::open(file).ok()?.take(limit);
    { head }.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// A path as git takes it from a file: without the line ends, and up to the first NUL.
fn path_in(bytes: &[u8]) -> Option<PathBuf> {
    let end = bytes.iter().rposition(|byte| !b"\n\r".contains(byte))?;
    let path = bytes[..=end].split(|byte| *byte == 0).next()?;
    if path.is_empty() {
        return None;
    }
    #[cfg(unix)]
    let path = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(path);
    #[cfg(not(unix))]
    let path = std::str::from_utf8(path).ok()?;
    Some(path.into())
}

/// Where a `.git` file leads. `None` for one that git refuses.
fn git_file(file: &Path) -> Option<PathBuf> {
    let bytes = read(file, MAX_GIT_FILE + 1).filter(|bytes| bytes.len() as u64 <= MAX_GIT_FILE)?;
    Some(
        file.parent()?
            .join(path_in(bytes.strip_prefix(b"gitdir: ")?)?),
    )
}

/// Whether `folder` is a linked worktree of the repository in `project`. The `.git` file of the
/// folder can claim anything: the repository must name the folder too.
pub fn is_worktree_of(folder: &Path, project: &Path) -> bool {
    let linked = || {
        let entry = canonicalize(git_file(&folder.join(".git"))?).ok()?;
        let all = canonicalize(project.join(".git/worktrees")).ok()?;
        if entry.parent()? != all {
            return None;
        }
        let named = entry.join(path_in(&read(&entry.join("gitdir"), MAX_GIT_FILE)?)?);
        Some(canonicalize(named.parent()?).ok()? == canonicalize(folder).ok()?)
    };
    linked() == Some(true)
}

/// The folder that holds the settings and the objects of a git folder: another one for a
/// worktree. `None` when it names one that cannot be read.
fn common_dir(git: &Path) -> Option<PathBuf> {
    let file = git.join("commondir");
    if file.symlink_metadata().is_err() {
        return Some(git.to_owned());
    }
    Some(git.join(path_in(&read(&file, MAX_GIT_FILE)?)?))
}

/// The folder that holds the `.git` around `folder`, and the main folder of that repository, which
/// is another one for a worktree. Only good for finding settings: a `.git` file can claim anything.
pub(crate) fn repository_of(folder: &Path) -> Option<(PathBuf, PathBuf)> {
    let root = folder.ancestors().find(|at| at.join(".git").exists())?;
    let main = || {
        let common = canonicalize(common_dir(&git_file(&root.join(".git"))?)?).ok()?;
        // That of a submodule or of a bare repository has no folder around it to work in.
        (common.file_name()? == ".git").then(|| common.parent().map(Path::to_owned))?
    };
    Some((root.to_owned(), main().unwrap_or_else(|| root.to_owned())))
}

/// What git takes for a `HEAD`: a link or a line that names a reference, or a commit.
fn is_head(head: &Path) -> bool {
    if let Ok(target) = head.read_link() {
        return target.as_os_str().as_encoded_bytes().starts_with(b"refs/");
    }
    let Some(line) = read(head, 255) else {
        return false;
    };
    if let Some(name) = line.strip_prefix(b"ref:") {
        let blank = |byte: &u8| b" \t\n\r".contains(byte);
        let start = name.iter().position(|byte| !blank(byte));
        return start.is_some_and(|start| name[start..].starts_with(b"refs/"));
    }
    line.len() >= 40 && line[..40].iter().all(u8::is_ascii_hexdigit)
}

/// Something that git may read in another way than this file does.
struct Unusual;

/// Whether git takes `dir` for a repository. Its rules have many corners, and what is taken for
/// no repository here must be none for git: only what is plainly one, or plainly none, is
/// answered.
fn is_git_dir(dir: &Path) -> Result<bool, Unusual> {
    if !is_there(&dir.join("HEAD"))? {
        return Ok(false);
    }
    let common = common_dir(dir).ok_or(Unusual)?;
    let whole = ["objects", "refs"]
        .iter()
        .all(|name| may_enter(&common.join(name)));
    if whole && is_head(&dir.join("HEAD")) {
        return Ok(true);
    }
    Err(Unusual)
}

/// The same for a folder that is not called `.git`, where a file called `HEAD` alone means nothing.
fn is_bare(dir: &Path) -> Result<bool, Unusual> {
    let there = |name: &str| is_there(&dir.join(name));
    Ok((there("commondir")? || (there("objects")? && there("refs")?)) && is_git_dir(dir)?)
}

fn is_there(path: &Path) -> Result<bool, Unusual> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Unusual),
    }
}

/// The git folder that git finds from `folder`. An error names what keeps this from being known.
/// Git itself is not asked: nothing turns off the settings of a repository. Limits that git has,
/// such as another disk, are left out: they could only make it find less.
fn find_git_dir(folder: &Path) -> Result<Option<PathBuf>, PathBuf> {
    for folder in folder.ancestors() {
        let git = folder.join(".git");
        let unusual = |_| git.clone();
        if git.is_dir() {
            if is_git_dir(&git).map_err(unusual)? {
                return Ok(Some(git));
            }
        } else if is_there(&git).map_err(unusual)? {
            let target = git_file(&git).filter(|target| matches!(is_git_dir(target), Ok(true)));
            return target.map(Some).ok_or(git);
        }
        if is_bare(folder).map_err(|_| folder.to_owned())? {
            return Ok(Some(folder.to_owned()));
        }
    }
    Ok(None)
}

/// The repository that git would use for `folder`, when any of it is not inside of it.
fn outside(folder: &Path) -> Result<Option<String>, PathBuf> {
    let Some(git) = find_git_dir(folder)? else {
        return Ok(None);
    };
    let real = |path: Option<PathBuf>| {
        path.and_then(|path| canonicalize(path).ok())
            .ok_or_else(|| git.clone())
    };
    // The settings come from the common one.
    let places = [real(common_dir(&git))?, real(Some(git.clone()))?];
    let Some(place) = places.iter().find(|place| !place.starts_with(folder)) else {
        return Ok(None);
    };
    let shown = match place.parent() {
        Some(parent) if place.ends_with(".git") => parent,
        _ => place,
    };
    // Shown as it is or not at all.
    let shown = shown.to_str().ok_or_else(|| git.clone())?;
    Ok(Some(shown.to_owned()))
}

/// Refuses to start anything in a worktree that somebody else made and that is not one of its
/// project any more: other files may be at its place, and nobody was asked about them.
pub fn check_borrowed(workspace: &Workspace, project: &Project) -> Reply<()> {
    let folder = Path::new(&workspace.path);
    // A folder that is gone is reported as such by what needs it.
    if !workspace.borrowed
        || workspace.path == project.path
        || !folder.exists()
        || is_worktree_of(folder, Path::new(&project.path))
    {
        return Ok(());
    }
    Err(conflict(format!(
        "{} is not a worktree of the project {} any more, so nothing is started there. If you moved it, run `git worktree repair` in the project.",
        workspace.path, project.name
    )))
}

/// The same for a thread, whose project is looked up when it matters.
pub async fn check_place(app: &Shared, thread: &Thread) -> Reply<()> {
    if !thread.workspace.borrowed {
        return Ok(());
    }
    let project = app.store.project(&thread.project_id).await;
    match project.map_err(internal)? {
        Some(project) => check_borrowed(&thread.workspace, &project),
        None => Err(not_found("The project of this thread no longer exists.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    fn world() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = canonicalize(dir.path()).unwrap();
        for repository in ["app", "zip"] {
            for folder in ["objects", "refs"] {
                fs::create_dir_all(root.join(repository).join(".git").join(folder)).unwrap();
            }
            let head = root.join(repository).join(".git/HEAD");
            fs::write(head, "ref: refs/heads/main\n").unwrap();
        }
        for folder in [
            "app/.git/worktrees/fix",
            "trees/fix",
            "copy",
            "zip/.git",
            "zip/sub/deep",
            "plain",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let entry = root.join("app/.git/worktrees/fix");
        fs::write(entry.join("HEAD"), "ref: refs/heads/fix\n").unwrap();
        fs::write(entry.join("commondir"), "../..\n").unwrap();
        let link = format!("gitdir: {}\n", entry.display());
        fs::write(root.join("trees/fix/.git"), &link).unwrap();
        fs::write(root.join("copy/.git"), &link).unwrap();
        let named = format!("{}\n", root.join("trees/fix/.git").display());
        fs::write(entry.join("gitdir"), named).unwrap();
        (dir, root)
    }

    fn asked(folder: &Path, said: Option<&str>) -> Option<UntrustedFolder> {
        let said = said.map(|path| UntrustedFolder {
            path: path.into(),
            repository: None,
        });
        let refused = check(folder, Word::Person(said.as_ref()), &[]).err()?;
        assert_eq!(refused.code, ErrorCode::Conflict);
        Some(refused.untrusted.unwrap())
    }

    #[test]
    fn only_the_very_folder_that_was_asked_about_is_trusted() {
        let (_dir, root) = world();
        let folder = root.join("zip");
        let path = folder.to_str().unwrap();
        assert_eq!(asked(&folder, None).unwrap().path, path);
        assert_eq!(asked(&folder, Some(path)), None);
        let parent = root.to_str().unwrap();
        for other in ["", ".", parent, &format!("{path}/"), &format!("{path}/sub")] {
            assert!(asked(&folder, Some(other)).is_some(), "{other}");
        }
        // Neither the folder above nor the one below comes along.
        assert!(asked(&folder.join("sub"), Some(path)).is_some());
        assert!(asked(&root, Some(path)).is_some());
        assert!(check(&folder, Word::Ours, &[]).is_ok());
    }

    #[test]
    fn a_yes_must_name_the_repository_outside() {
        let (_dir, root) = world();
        let folder = root.join("zip/sub");
        let path = folder.to_str().unwrap();
        // A question that did not show it was not about this.
        let told = asked(&folder, Some(path)).unwrap();
        assert_eq!(told.repository.as_deref(), root.join("zip").to_str());
        assert!(check(&folder, Word::Person(Some(&told)), &[]).is_ok());
        // It leads elsewhere since.
        let git = format!("gitdir: {}\n", root.join("app/.git").display());
        fs::write(folder.join(".git"), git).unwrap();
        let now = check(&folder, Word::Person(Some(&told)), &[]).unwrap_err();
        let now = now.untrusted.unwrap().repository;
        assert_eq!(now.as_deref(), root.join("app").to_str());
    }

    #[test]
    fn a_worktree_counts_only_when_its_repository_names_it() {
        let (_dir, root) = world();
        let app = root.join("app");
        assert!(is_worktree_of(&root.join("trees/fix"), &app));
        assert!(!is_worktree_of(&root.join("trees/fix"), &root.join("zip")));
        assert!(!is_worktree_of(&root.join("copy"), &app), "it only claims");
        assert!(!is_worktree_of(&root.join("plain"), &app));
        assert!(!is_worktree_of(&app, &app));
        #[cfg(unix)]
        {
            let linked = root.join("plain/.git");
            std::os::unix::fs::symlink(root.join("trees/fix/.git"), linked).unwrap();
            assert!(!is_worktree_of(&root.join("plain"), &app));
        }
    }

    /// The repository git itself uses, as [`outside`] shows it. `None` when it refuses or finds none.
    fn git_says(folder: &Path) -> Option<PathBuf> {
        let ask = |question: &str| {
            let output = Command::new("git")
                .args(["-c", "safe.directory=*", "rev-parse", question])
                .current_dir(folder)
                .env_remove("GIT_DIR")
                .output()
                .unwrap();
            let text = String::from_utf8(output.stdout).unwrap();
            let place = folder.join(text.trim_end());
            output
                .status
                .success()
                .then(|| canonicalize(place).unwrap())
        };
        let places = [ask("--git-common-dir")?, ask("--absolute-git-dir")?];
        let place = places.iter().find(|place| !place.starts_with(folder))?;
        let shown = place.ends_with(".git").then(|| place.parent().unwrap());
        Some(shown.unwrap_or(place).to_owned())
    }

    #[cfg(unix)]
    fn git_dir_of(folder: &Path) -> Option<PathBuf> {
        let output = Command::new("git")
            .args(["-c", "safe.directory=*", "rev-parse", "--absolute-git-dir"])
            .current_dir(folder)
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        output.status.success().then(|| text.trim_end().into())
    }

    #[test]
    fn a_repository_somewhere_else_is_the_one_git_uses() {
        let (_dir, root) = world();
        let is = |folder: &str, expected: Option<&str>, why: &str| {
            let folder = root.join(folder);
            let expected = expected.map(|path| root.join(path));
            let found = outside(&folder).unwrap().map(PathBuf::from);
            assert_eq!(found, expected, "{why}");
            assert_eq!(git_says(&folder), expected, "git: {why}");
        };
        is("zip", None, "its own");
        is("zip/sub/deep", Some("zip"), "around it");
        is(
            "copy",
            Some("app"),
            "a worktree uses the settings of its repository",
        );

        // What git may walk past or not is refused.
        let refused = |folder: &str, why: &str| {
            assert!(outside(&root.join(folder)).is_err(), "{why}");
        };
        let git = root.join("zip/sub/.git");
        fs::create_dir(&git).unwrap();
        is("zip/sub", Some("zip"), "an empty .git");
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::create_dir(git.join("objects")).unwrap();
        refused("zip/sub", "a .git without refs");
        fs::create_dir(git.join("refs")).unwrap();
        is("zip/sub", None, "a whole one");
        for (head, whole) in [
            ("ref:refs/x", true),
            ("ref: \t\r\n refs/x", true),
            ("0123456789012345678901234567890123456789", true),
            ("012345678901234567890123456789012345678", false),
            ("ref: heads/x", false),
            ("ref: \u{b}refs/x", false),
            ("ref:", false),
            ("", false),
        ] {
            fs::write(git.join("HEAD"), head).unwrap();
            let why = format!("HEAD {head:?}");
            if whole {
                is("zip/sub", None, &why);
            } else {
                refused("zip/sub", &why);
                refused("zip/sub/deep", &why);
            }
        }

        // A whole one whose settings are elsewhere.
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        for common in [
            "../../../app/.git\n",
            "../../../app/.git\r\n",
            "../../../app/.git\0/no",
        ] {
            fs::write(git.join("commondir"), common).unwrap();
            is("zip/sub", Some("app"), &format!("commondir {common:?}"));
        }
        fs::write(git.join("commondir"), "../../../plain").unwrap();
        refused("zip/sub", "a commondir without a repository");

        for link in [
            "gitdir: ../app/.git",
            "gitdir: ../app/.git\n\r\n",
            "gitdir: ../app/.git\0/../../plain\n",
        ] {
            fs::write(root.join("plain/.git"), link).unwrap();
            is("plain", Some("app"), &format!(".git {link:?}"));
        }

        // A bare one: the folder itself is the repository.
        for folder in ["bare/objects", "bare/refs", "bare/hooks"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        fs::write(root.join("bare/HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(outside(&root.join("bare")), Ok(None));
        let bare = outside(&root.join("bare/hooks")).unwrap().unwrap();
        assert_eq!(Path::new(&bare), root.join("bare"));
        fs::write(root.join("bare/HEAD"), "x").unwrap();
        refused("bare/hooks", "a broken one");
        fs::remove_dir(root.join("bare/refs")).unwrap();
        is("bare/hooks", None, "a folder with a file called HEAD");
    }

    #[test]
    fn a_git_file_that_leads_nowhere_is_refused() {
        let (_dir, root) = world();
        fs::create_dir(root.join("plain/below")).unwrap();
        let file = root.join("plain/.git");
        let large = format!("gitdir: ../app/.git\0{}", "x".repeat(MAX_GIT_FILE as usize));
        for text in [
            "",
            "gitdir: ",
            "gitdir: \n",
            "gitdir:../app/.git",
            "gitdir: ../none",
            "gitdir: ../copy",
            "gitdir: ../app/.git\n\0",
            &large,
        ] {
            fs::write(&file, text).unwrap();
            let shown: String = text.chars().take(40).collect();
            for folder in ["plain", "plain/below"] {
                let folder = root.join(folder);
                assert_eq!(outside(&folder), Err(file.clone()), "{shown:?}");
                assert_eq!(git_says(&folder), None, "git: {shown:?}");
                let path = folder.to_str().unwrap().to_owned();
                let said = UntrustedFolder {
                    path,
                    repository: None,
                };
                let refused = check(&folder, Word::Person(Some(&said)), &[]).unwrap_err();
                assert_eq!(
                    (refused.code, refused.untrusted),
                    (ErrorCode::Invalid, None)
                );
            }
        }
        // One byte less than too large.
        fs::write(&file, &large[..MAX_GIT_FILE as usize]).unwrap();
        let app = root.join("app").to_str().map(str::to_owned);
        assert_eq!(outside(&root.join("plain")), Ok(app));
    }

    #[cfg(unix)]
    #[test]
    fn links_and_closed_folders_are_taken_as_git_does() {
        use std::os::unix::{
            ffi::OsStrExt,
            fs::{PermissionsExt, symlink},
        };
        let (_dir, root) = world();
        symlink(root.join("app/.git"), root.join("plain/.git")).unwrap();
        let app = Some(root.join("app"));
        let found = |folder: &str| outside(&root.join(folder)).unwrap().map(PathBuf::from);
        assert_eq!(
            (found("plain"), git_says(&root.join("plain"))),
            (app.clone(), app)
        );
        // A link to nothing is no repository, and git may walk past it or stop.
        fs::remove_file(root.join("plain/.git")).unwrap();
        symlink(root.join("none"), root.join("plain/.git")).unwrap();
        assert!(outside(&root.join("plain")).is_err());

        let git = root.join("zip/sub/.git");
        for folder in ["objects", "refs"] {
            fs::create_dir_all(git.join(folder)).unwrap();
        }
        let sub = root.join("zip/sub");
        let mut names = vec![
            (&b"refs/heads/main"[..], true),
            (b"nowhere", false),
            (b"refs", false),
        ];
        if cfg!(target_os = "linux") {
            names.extend([(&b"refs/heads/\xff"[..], true), (b"\xff/refs/", false)]);
        }
        for (target, whole) in names {
            let _ = fs::remove_file(git.join("HEAD"));
            symlink(std::ffi::OsStr::from_bytes(target), git.join("HEAD")).unwrap();
            if whole {
                assert_eq!(
                    (outside(&sub), git_says(&sub)),
                    (Ok(None), None),
                    "{target:?}"
                );
                // Not walked past: git itself names this one.
                assert_eq!(git_dir_of(&sub), Some(git.clone()), "{target:?}");
            } else {
                assert!(outside(&sub).is_err(), "{target:?}");
            }
        }
        fs::remove_file(git.join("HEAD")).unwrap();
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        // Closed to its owner alone. Nothing is closed to root.
        let refs = |mode| fs::set_permissions(git.join("refs"), fs::Permissions::from_mode(mode));
        refs(0o011).unwrap();
        let both = (outside(&sub).is_err(), git_says(&sub));
        // Else the test folder cannot be removed.
        refs(0o755).unwrap();
        assert_eq!(both.0, both.1.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_place_of_a_file_does_not_block() {
        let (_dir, root) = world();
        let pipe = root.join("plain/.git");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        assert_eq!(git_file(&pipe), None);
        assert_eq!(outside(&root.join("plain")), Err(pipe));
    }
}
