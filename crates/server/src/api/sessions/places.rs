//! Which project a session belongs to, from the folder it ran in.

use rustycrew_platform::path::canonicalize;
use rustycrew_proto::{Project, ProjectId};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

/// Where the sessions of a folder are listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    /// The project, or the folder that would become one.
    pub folder: PathBuf,
    pub project: Option<ProjectId>,
    /// The folder is gone, and nothing tells where it went.
    pub missing: bool,
    /// The session ran in a worktree of it, which still exists.
    pub worktree: Option<PathBuf>,
}

pub(super) struct Places {
    projects: Vec<(PathBuf, ProjectId)>,
    /// Data folder of this server.
    own: PathBuf,
    known: HashMap<PathBuf, Option<Place>>,
}

impl Places {
    pub fn new(projects: &[Project], own: &Path) -> Self {
        let resolved = |path: &Path| canonicalize(path).unwrap_or_else(|_| path.to_owned());
        Self {
            projects: projects
                .iter()
                .filter(|project| !project.scratch)
                .map(|project| (resolved(Path::new(&project.path)), project.id.clone()))
                .collect(),
            own: resolved(own),
            known: HashMap::new(),
        }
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
        let real = canonicalize(folder).ok().filter(|real| real.is_dir());
        let place = real.as_deref().unwrap_or(folder);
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

    /// The only project of the same name, for a folder that is gone. Worktrees are often in
    /// a folder named after their project.
    fn moved(&self, folder: &Path) -> Place {
        let mut names = folder.ancestors().take(2).filter_map(Path::file_name);
        let found = names.find_map(|name| {
            let mut same = self
                .projects
                .iter()
                .filter(|(path, _)| path.file_name() == Some(name));
            same.next().filter(|_| same.next().is_none())
        });
        Place {
            folder: found.map_or_else(|| folder.to_owned(), |(path, _)| path.clone()),
            project: found.map(|(_, id)| id.clone()),
            missing: found.is_none(),
            worktree: None,
        }
    }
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
}
