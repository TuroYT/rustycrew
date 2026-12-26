//! Which project a session belongs to, from the folder it ran in.

use rustycrew_git::slug;
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::{Project, ProjectId};
use std::{
    collections::{BTreeSet, HashMap},
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

/// Where the sessions of a folder are listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    /// The project, or the folder that would become one.
    pub folder: PathBuf,
    pub project: Option<ProjectId>,
    /// The folder is gone, and nothing tells which project it was of.
    pub missing: bool,
    /// The session ran in a worktree of it, which still exists.
    pub worktree: Option<PathBuf>,
}

pub(super) struct Places {
    projects: Vec<(PathBuf, ProjectId)>,
    /// Repositories that are no project yet.
    repositories: BTreeSet<PathBuf>,
    /// Data folder of this server.
    own: PathBuf,
    known: HashMap<PathBuf, Option<Place>>,
}

impl Places {
    pub fn new(projects: &[Project], own: &Path) -> Self {
        Self {
            projects: projects
                .iter()
                .filter(|project| !project.scratch)
                .map(|project| (resolved(Path::new(&project.path)), project.id.clone()))
                .collect(),
            repositories: BTreeSet::new(),
            own: resolved(own),
            known: HashMap::new(),
        }
    }

    /// Learns of the repositories that sessions ran in, for those whose folder is gone.
    pub fn learn<'a>(&mut self, folders: impl IntoIterator<Item = &'a Path>) {
        let found: Vec<PathBuf> = folders
            .into_iter()
            .filter_map(|folder| self.find(folder))
            .filter(|place| place.project.is_none() && place.folder.join(".git").exists())
            .map(|place| place.folder)
            .collect();
        self.repositories.extend(found);
        self.known
            .retain(|_, place| place.as_ref().is_none_or(|place| !place.missing));
    }

    /// `None` for folders of this server itself: the threads they belong to are gone.
    pub fn find(&mut self, folder: &Path) -> Option<Place> {
        if let Some(known) = self.known.get(folder) {
            return known.clone();
        }
        let place = self.look_up(folder);
        self.known.insert(folder.to_owned(), place.clone());
        place
    }

    fn look_up(&self, folder: &Path) -> Option<Place> {
        let place = resolved(folder);
        let real = Some(&place).filter(|place| place.is_dir()).cloned();
        if place.starts_with(&self.own) {
            return None;
        }
        let found = place.ancestors().find_map(|folder| self.at(folder));
        // The root of the disk is a folder like any other, but never holds what was in one.
        let found = found.filter(|found| real.is_some() || found.folder.parent().is_some());
        Some(found.unwrap_or_else(|| match real {
            Some(real) => Place {
                folder: real,
                project: None,
                missing: false,
                worktree: None,
            },
            None => self.moved(folder),
        }))
    }

    fn project(&self, folder: &Path) -> Option<ProjectId> {
        let found = self.projects.iter().find(|(path, _)| path == folder);
        found.map(|(_, id)| id.clone())
    }

    /// The project or the repository whose top is this very folder.
    fn at(&self, folder: &Path) -> Option<Place> {
        let place = |folder: &Path, worktree| Place {
            folder: folder.to_owned(),
            project: self.project(folder),
            missing: false,
            worktree,
        };
        if self.project(folder).is_some() {
            return Some(place(folder, None));
        }
        let git = folder.join(".git");
        if !git.exists() {
            return None;
        }
        Some(match main_checkout(&git) {
            Some(main) => place(&main, Some(folder.to_owned())),
            None => place(folder, None),
        })
    }

    /// The only project or repository of the same name, for a folder that is gone.
    fn moved(&self, folder: &Path) -> Place {
        let around = folder.ancestors().take(2).filter_map(Path::file_name);
        let mut names = project_of_worktree(folder).into_iter().chain(around);
        let found = names.find_map(|name| {
            let projects = self.projects.iter().map(|(path, id)| (path, Some(id)));
            let repositories = self.repositories.iter().map(|path| (path, None));
            only(projects, name).or_else(|| only(repositories, name))
        });
        Place {
            folder: found.map_or_else(|| folder.to_owned(), |(path, _)| path.clone()),
            project: found.and_then(|(_, id)| id.cloned()),
            missing: found.is_none(),
            worktree: None,
        }
    }
}

/// The path in the form of the disk, as far as it still exists: agents write down the links and,
/// on Windows, the capitals that they were given.
fn resolved(path: &Path) -> PathBuf {
    let found = path.ancestors().find_map(|folder| {
        let real = canonicalize(folder).ok()?;
        let gone = path.strip_prefix(folder).ok()?;
        // Joining nothing would add a slash.
        Some(real.components().chain(gone.components()).collect())
    });
    found.unwrap_or_else(|| path.to_owned())
}

/// The one whose folder has this name, if there is a single one.
fn only<'a, T>(
    mut places: impl Iterator<Item = (&'a PathBuf, T)>,
    name: &OsStr,
) -> Option<(&'a PathBuf, T)> {
    let has_name = |path: &Path| {
        path.file_name().is_some_and(|own| {
            own == name || own.to_str().is_some_and(|own| name == slug(own).as_str())
        })
    };
    let found = places.find(|(path, _)| has_name(path))?;
    (!places.any(|(path, _)| has_name(path))).then_some(found)
}

/// The project that a worktree was made of, from the usual places for them:
/// `worktrees/<project>/<name>`, and `<project>/.claude/worktrees/<name>`.
fn project_of_worktree(folder: &Path) -> Option<&OsStr> {
    let names: Vec<&OsStr> = folder.iter().collect();
    let at = names.iter().rposition(|name| *name == "worktrees")?;
    let holder = at.checked_sub(1).map(|holder| names[holder]);
    if holder.is_some_and(|name| name == ".claude") {
        return at.checked_sub(2).map(|project| names[project]);
    }
    (names.len() > at + 2).then(|| names[at + 1])
}

/// The main checkout of a linked worktree, from its `.git` file.
fn main_checkout(git: &Path) -> Option<PathBuf> {
    if !git.is_file() {
        return None;
    }
    let text = fs::read_to_string(git).ok()?;
    // Relative to the worktree, unless it is absolute.
    let linked = git
        .parent()?
        .join(text.lines().next()?.strip_prefix("gitdir:")?.trim());
    let all = linked.parent()?;
    let repository = all.parent()?;
    let is_linked = all.file_name()? == "worktrees" && repository.file_name()? == ".git";
    let main = canonicalize(repository.parent()?).ok()?;
    is_linked.then_some(main)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct World {
        _dir: tempfile::TempDir,
        root: PathBuf,
        places: Places,
    }

    impl World {
        /// With the project `code/app`, and `code/tool`, which is a repository only.
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = canonicalize(dir.path()).unwrap();
            for folder in [
                "code/app/.git/worktrees/fix",
                "code/app/src",
                "code/tool/.git",
                "code/tool/docs",
                "plain/deep",
                "data/worktrees/x",
            ] {
                fs::create_dir_all(root.join(folder)).unwrap();
            }
            let places = Places {
                projects: vec![(root.join("code/app"), "app".into())],
                repositories: BTreeSet::new(),
                own: root.join("data"),
                known: HashMap::new(),
            };
            Self {
                _dir: dir,
                root,
                places,
            }
        }

        fn worktree(&self, folder: &str, gitdir: &str) {
            let folder = self.root.join(folder);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(".git"), format!("gitdir: {gitdir}\n")).unwrap();
        }

        /// The folder found, the project, and whether it is missing.
        fn find(&mut self, folder: &str) -> Option<(String, Option<String>, bool)> {
            let place = self.places.find(&self.root.join(folder))?;
            let folder = place.folder.strip_prefix(&self.root).unwrap();
            let folder = folder.to_str().unwrap().replace('\\', "/");
            Some((
                folder,
                place.project.map(|id| id.to_string()),
                place.missing,
            ))
        }
    }

    fn app() -> Option<(String, Option<String>, bool)> {
        Some(("code/app".into(), Some("app".into()), false))
    }

    #[test]
    fn folders_belong_to_the_project_or_repository_around_them() {
        let mut world = World::new();
        assert_eq!(world.find("code/app"), app());
        assert_eq!(world.find("code/app/src"), app());
        let tool = Some(("code/tool".into(), None, false));
        assert_eq!(world.find("code/tool"), tool);
        assert_eq!(world.find("code/tool/docs"), tool);
        assert_eq!(
            world.find("plain/deep"),
            Some(("plain/deep".into(), None, false))
        );
        assert_eq!(world.find("data"), None);
        assert_eq!(world.find("data/worktrees/gone"), None);
    }

    #[test]
    fn the_same_folder_can_be_written_in_other_ways() {
        let mut world = World::new();
        #[cfg(unix)]
        std::os::unix::fs::symlink(world.root.join("code"), world.root.join("other")).unwrap();
        let other = if cfg!(windows) { "CODE" } else { "other" };
        assert_eq!(world.find(&format!("{other}/app/src")), app());
        assert_eq!(world.find(&format!("{other}/app/deleted/x")), app());
        let tool = Some(("code/tool".into(), None, false));
        assert_eq!(world.find(&format!("{other}/tool/deleted")), tool);
        #[cfg(windows)]
        {
            assert_eq!(world.find("DATA/worktrees/gone"), None);
            let text = world.root.to_str().unwrap();
            let long = PathBuf::from(format!(r"\\?\{text}\code\app\deleted"));
            let place = world.places.find(&long).unwrap();
            assert_eq!(place.project, Some("app".into()));
            let small = format!("{}{}", text[..1].to_lowercase(), &text[1..]);
            let place = world.places.find(&Path::new(&small).join("data/gone"));
            assert_eq!(place, None);
        }
    }

    #[test]
    fn worktrees_belong_to_their_main_checkout() {
        let mut world = World::new();
        let git = world.root.join("code/app/.git/worktrees/fix");
        world.worktree("trees/fix", git.to_str().unwrap());
        world.worktree("trees/near", "../../code/app/.git/worktrees/fix");
        world.worktree("code/app/sub", "../.git/modules/sub");
        assert_eq!(world.find("trees/fix"), app());
        assert_eq!(world.find("trees/near"), app());
        let place = world.places.find(&world.root.join("trees/fix")).unwrap();
        assert_eq!(place.worktree, Some(world.root.join("trees/fix")));
        // A submodule is a repository of its own.
        assert_eq!(
            world.find("code/app/sub"),
            Some(("code/app/sub".into(), None, false))
        );
    }

    #[test]
    fn missing_folders_are_looked_for_by_name() {
        let mut world = World::new();
        assert_eq!(world.find("code/app/deleted/x"), app());
        assert_eq!(world.find("before/app"), app());
        assert_eq!(world.find("trees/app/branch"), app());
        let gone = |path: &str| Some((path.to_owned(), None, true));
        assert_eq!(world.find("before/other"), gone("before/other"));
        // Two projects have that name: neither is a better guess.
        let other = (world.root.join("copy/app"), "copy".into());
        world.places.projects.push(other);
        world.places.known.clear();
        assert_eq!(world.find("before/app"), gone("before/app"));
    }

    #[test]
    fn worktrees_that_are_gone_belong_to_the_project_in_their_path() {
        let mut world = World::new();
        assert_eq!(world.find("x/worktrees/app/fix/crates/web"), app());
        assert_eq!(world.find("old/app/.claude/worktrees/fix-it"), app());
        let gone = |path: &str| Some((path.to_owned(), None, true));
        assert_eq!(
            world.find("x/worktrees/app-2/fix"),
            gone("x/worktrees/app-2/fix")
        );
        assert_eq!(world.find("x/worktrees"), gone("x/worktrees"));
        // A repository counts once a session ran in it.
        let tree = "x/worktrees/tool/fix";
        assert_eq!(world.find(tree), gone(tree));
        let ran_in = ["code/tool/docs", "plain/deep", tree].map(|folder| world.root.join(folder));
        world.places.learn(ran_in.iter().map(PathBuf::as_path));
        assert_eq!(world.find(tree), Some(("code/tool".into(), None, false)));
        assert_eq!(
            world.find("x/worktrees/deep/fix"),
            gone("x/worktrees/deep/fix")
        );
        // Folders for worktrees are often written without capitals and spaces.
        let spaced = world.root.join("code/My Shop");
        world.places.projects.push((spaced, "shop".into()));
        let shop = Some(("code/My Shop".into(), Some("shop".into()), false));
        assert_eq!(world.find("x/worktrees/my-shop/fix"), shop);
    }
}
