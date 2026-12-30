//! What the drivers share to show file changes: short paths and unified diffs.

use rustycrew_platform::path;
use similar::TextDiff;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Patches past this size are left out: the change itself is still listed.
pub(crate) const MAX_PATCH: usize = 512 * 1024;
const DIFF_TIME: Duration = Duration::from_millis(200);

/// The working folder, used to shorten paths and to find files.
#[derive(Clone, Debug)]
pub(crate) struct Root {
    path: PathBuf,
    /// Agents report paths with symbolic links resolved.
    real: Option<PathBuf>,
}

impl Root {
    pub fn new(folder: &Path) -> Self {
        Self {
            path: folder.to_owned(),
            real: path::canonicalize(folder)
                .ok()
                .filter(|real| real != folder),
        }
    }

    /// Relative inside the working folder, untouched outside.
    pub fn shorten(&self, path: &str) -> String {
        path::shorten(path, std::iter::once(&self.path).chain(&self.real))
    }

    /// Where a path reported by the agent is on disk.
    pub fn join(&self, path: &str) -> PathBuf {
        self.path.join(path)
    }
}

/// The hunks between two texts, without the file headers.
pub(crate) fn hunks(old: &str, new: &str) -> String {
    TextDiff::configure()
        .timeout(DIFF_TIME)
        .diff_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .to_string()
}
