//! Paths of files as rows of the folders they are in, for changes and search results.

use super::split_path;
use super::tree::{Kind, TreeRow};
use std::collections::BTreeSet;

#[derive(Default)]
struct Folder {
    /// By name.
    folders: Vec<(String, Folder)>,
    /// Name and path.
    files: Vec<(String, String)>,
}

impl Folder {
    fn add(&mut self, folders: &str, name: &str, path: &str) {
        let Some((first, rest)) = folders.split_once('/') else {
            return self.files.push((name.to_owned(), path.to_owned()));
        };
        let at = self.folders.iter().position(|(known, _)| known == first);
        let at = at.unwrap_or_else(|| {
            self.folders.push((first.to_owned(), Self::default()));
            self.folders.len() - 1
        });
        self.folders[at].1.add(rest, name, path);
    }

    /// Folders before files. A folder that only holds another one shares its row.
    fn rows(&self, prefix: &str, depth: usize, closed: &BTreeSet<String>, out: &mut Vec<TreeRow>) {
        for (name, folder) in &self.folders {
            let (mut name, mut folder) = (name.clone(), folder);
            while let ([(next, only)], []) = (folder.folders.as_slice(), folder.files.as_slice()) {
                name = format!("{name}/{next}");
                folder = only;
            }
            let path = format!("{prefix}{name}");
            let open = !closed.contains(&path);
            out.push(TreeRow {
                path: path.clone(),
                name,
                depth,
                kind: Kind::Folder { open },
            });
            if open {
                folder.rows(&format!("{path}/"), depth + 1, closed, out);
            }
        }
        for (name, path) in &self.files {
            out.push(TreeRow {
                path: path.clone(),
                name: name.clone(),
                depth,
                kind: Kind::File,
            });
        }
    }
}

/// The rows of these files, which keep their order in a folder.
pub fn rows<'a>(paths: impl Iterator<Item = &'a str>, closed: &BTreeSet<String>) -> Vec<TreeRow> {
    let mut root = Folder::default();
    for path in paths {
        let (folders, name) = split_path(path);
        root.add(folders, name, path);
    }
    let mut out = Vec::new();
    root.rows("", 0, closed, &mut out);
    out
}

/// The paths of the folders among rows.
pub fn folders(rows: &[TreeRow]) -> BTreeSet<String> {
    let folders = rows
        .iter()
        .filter(|row| matches!(row.kind, Kind::Folder { .. }));
    folders.map(|row| row.path.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(paths: &[&str], closed: &[&str]) -> Vec<(String, usize)> {
        let closed = closed.iter().map(|path| (*path).to_owned()).collect();
        rows(paths.iter().copied(), &closed)
            .into_iter()
            .map(|row| (row.name, row.depth))
            .collect()
    }

    fn row(name: &str, depth: usize) -> (String, usize) {
        (name.to_owned(), depth)
    }

    #[test]
    fn lone_folders_share_a_row_and_come_first() {
        let paths = ["a.md", "crates/web/src/é.rs", "crates/web/src/ui/b.rs"];
        let expected = [
            row("crates/web/src", 0),
            row("ui", 1),
            row("b.rs", 2),
            row("é.rs", 1),
            row("a.md", 0),
        ];
        assert_eq!(shown(&paths, &[]), expected);
        assert_eq!(
            shown(&paths, &["crates/web/src"]),
            [row("crates/web/src", 0), row("a.md", 0)]
        );
        assert!(shown(&[], &[]).is_empty());
    }

    #[test]
    fn a_file_and_a_folder_of_one_name_both_show() {
        let expected = [row("a", 0), row("b", 1), row("a", 0)];
        assert_eq!(shown(&["a", "a/b"], &[]), expected);
    }

    #[test]
    fn folders_are_named_by_their_whole_path() {
        let rows = rows(["x/y/a", "x/z/b"].into_iter(), &BTreeSet::new());
        let expected: BTreeSet<_> = ["x", "x/y", "x/z"].map(String::from).into();
        assert_eq!(folders(&rows), expected);
    }
}
