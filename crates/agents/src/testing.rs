//! What the tests of several modules need from the system.

use std::path::Path;

/// A link from `link` to the folder `target`.
pub fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    // A junction, which any user may make.
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/j"])
            .args([link, target])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}
