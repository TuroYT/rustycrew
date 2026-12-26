//! Finding the browser of this machine.

use rustycrew_platform::program;
use std::{
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
};

/// The browsers that do, as people know them, in the order they are looked for.
pub const NAMES: [&str; 4] = ["Google Chrome", "Chromium", "Microsoft Edge", "Brave"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Missing {
    #[error(
        "No browser was found on this machine. RustyCrew uses the one you have: Google Chrome, \
         Chromium, Microsoft Edge or Brave. Install one of them, or give its path in Settings, \
         General, Browser."
    )]
    None,
    #[error(
        "The browser of the settings is not there: {0}. Correct its path in Settings, General, \
         Browser, or empty it to let RustyCrew look for one."
    )]
    Path(String),
}

/// The browser at the path of the settings, or the first one that is installed.
pub fn find(configured: Option<&str>) -> Result<Found, Missing> {
    let configured = configured.map(str::trim).filter(|path| !path.is_empty());
    let search = program::search_path();
    let Some(path) = configured else {
        return installed(&search).ok_or(Missing::None);
    };
    let program = inside_bundle(Path::new(path));
    let found = program::find(program.as_os_str(), &search);
    found
        .map(|path| Found {
            name: name_of(&path),
            path,
        })
        .ok_or_else(|| Missing::Path(path.to_owned()))
}

/// The program of a macOS application, for somebody who gave its folder.
fn inside_bundle(path: &Path) -> PathBuf {
    let is_bundle = path.extension().is_some_and(|ending| ending == "app");
    match path.file_stem().filter(|_| is_bundle && path.is_dir()) {
        Some(name) => path.join("Contents/MacOS").join(name),
        None => path.to_owned(),
    }
}

fn installed(search: &OsStr) -> Option<Found> {
    let commands = COMMANDS.iter().filter_map(|(name, command)| {
        let path = program::find(OsStr::new(command), search)?;
        Some((*name, path))
    });
    let places = places()
        .into_iter()
        .filter(|(_, path)| program::find(path.as_os_str(), search).is_some());
    let mut found: Vec<Found> = commands
        .chain(places)
        .map(|(name, path)| Found {
            name: name.to_owned(),
            path,
        })
        .collect();
    // A snap may only write below its own folder: see `profile`.
    found.sort_by_key(|found| is_snap(&found.path));
    found.into_iter().next()
}

/// What each one is called on `PATH`.
#[cfg(not(any(windows, target_os = "macos")))]
const COMMANDS: &[(&str, &str)] = &[
    (NAMES[0], "google-chrome-stable"),
    (NAMES[0], "google-chrome"),
    (NAMES[1], "chromium"),
    (NAMES[1], "chromium-browser"),
    (NAMES[2], "microsoft-edge-stable"),
    (NAMES[2], "microsoft-edge"),
    (NAMES[3], "brave-browser"),
    (NAMES[3], "brave"),
];
/// Only the folders of the system and the applications are looked at there.
#[cfg(any(windows, target_os = "macos"))]
const COMMANDS: &[(&str, &str)] = &[];

#[cfg(target_os = "macos")]
fn places() -> Vec<(&'static str, PathBuf)> {
    let home = env::home_dir().map(|home| home.join("Applications"));
    let folders: Vec<PathBuf> = [Some(PathBuf::from("/Applications")), home]
        .into_iter()
        .flatten()
        .collect();
    mac_places(&folders)
}

#[cfg(windows)]
fn places() -> Vec<(&'static str, PathBuf)> {
    let folders: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(|name| env::var_os(name).map(PathBuf::from))
        .filter(|folder| folder.is_absolute())
        .collect();
    windows_places(&folders)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn places() -> Vec<(&'static str, PathBuf)> {
    vec![
        (NAMES[0], "/opt/google/chrome/chrome".into()),
        (NAMES[1], "/snap/bin/chromium".into()),
    ]
}

#[cfg(any(target_os = "macos", test))]
fn mac_places(folders: &[PathBuf]) -> Vec<(&'static str, PathBuf)> {
    const APPS: [(&str, &str); 4] = [
        (NAMES[0], "Google Chrome"),
        (NAMES[1], "Chromium"),
        (NAMES[2], "Microsoft Edge"),
        (NAMES[3], "Brave Browser"),
    ];
    let of_app = |(name, app): (&'static str, &str)| {
        let program = format!("{app}.app/Contents/MacOS/{app}");
        folders
            .iter()
            .map(move |folder| (name, folder.join(&program)))
            .collect::<Vec<_>>()
    };
    APPS.into_iter().flat_map(of_app).collect()
}

#[cfg(any(windows, test))]
fn windows_places(folders: &[PathBuf]) -> Vec<(&'static str, PathBuf)> {
    const PROGRAMS: [(&str, [&str; 4]); 4] = [
        (NAMES[0], ["Google", "Chrome", "Application", "chrome.exe"]),
        (NAMES[1], ["Chromium", "Application", "chrome.exe", ""]),
        (NAMES[2], ["Microsoft", "Edge", "Application", "msedge.exe"]),
        (
            NAMES[3],
            ["BraveSoftware", "Brave-Browser", "Application", "brave.exe"],
        ),
    ];
    let of_program = |(name, parts): (&'static str, [&'static str; 4])| {
        folders.iter().map(move |folder| {
            let parts = parts.iter().filter(|part| !part.is_empty());
            (name, folder.join(parts.collect::<PathBuf>()))
        })
    };
    PROGRAMS.into_iter().flat_map(of_program).collect()
}

fn name_of(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let known = [
        ("edge", NAMES[2]),
        ("brave", NAMES[3]),
        ("chromium", NAMES[1]),
        ("chrome", NAMES[0]),
    ];
    let lower = stem.to_lowercase();
    known
        .iter()
        .find(|(part, _)| lower.contains(part))
        .map_or_else(|| stem.into_owned(), |(_, name)| (*name).to_owned())
}

fn is_snap(path: &Path) -> bool {
    path.starts_with("/snap")
        || std::fs::canonicalize(path).is_ok_and(|real| {
            // The command of a snap leads to the program that starts every snap.
            real.ends_with("bin/snap")
        })
}

/// Where the browser keeps what it remembers: inside the data folder of RustyCrew, and for a
/// snap below its own folder, the only one it may write to.
pub fn profile(browser: &Path, data: &Path) -> PathBuf {
    if is_snap(browser)
        && let Some(home) = env::home_dir()
    {
        return home.join("snap/chromium/common/rustycrew");
    }
    data.join("browser")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_is_not_there_is_named() {
        let missing = "/no/such/browser";
        assert_eq!(find(Some(missing)), Err(Missing::Path(missing.to_owned())),);
        assert!(Missing::None.to_string().contains("Brave"));
    }

    #[test]
    fn a_path_of_the_settings_wins_and_is_named() {
        let own = env::current_exe().unwrap();
        let found = find(Some(&format!("  {}  ", own.display()))).unwrap();
        assert_eq!(found.path, own);
        for (file, name) in [
            ("/usr/bin/google-chrome-stable", "Google Chrome"),
            ("/usr/bin/chromium-browser", "Chromium"),
            ("/x/msedge.exe", "Microsoft Edge"),
            ("/x/Brave Browser", "Brave"),
            ("/x/vivaldi", "vivaldi"),
        ] {
            assert_eq!(name_of(Path::new(file)), name);
        }
    }

    #[test]
    fn every_system_has_its_places_in_the_same_order() {
        let folders = [PathBuf::from("/a"), PathBuf::from("/b")];
        for places in [mac_places(&folders), windows_places(&folders)] {
            let mut names: Vec<_> = places.iter().map(|(name, _)| *name).collect();
            assert_eq!(names.len(), 8);
            names.dedup();
            assert_eq!(names, NAMES);
        }
        let edge = &windows_places(&folders)[4].1;
        assert_eq!(edge, Path::new("/a/Microsoft/Edge/Application/msedge.exe"));
        let brave = &mac_places(&folders)[7].1;
        assert!(brave.ends_with("Brave Browser.app/Contents/MacOS/Brave Browser"));
    }

    #[test]
    fn the_profile_is_in_the_data_folder_except_for_a_snap() {
        let data = Path::new("/data");
        assert_eq!(profile(Path::new("/usr/bin/x"), data), data.join("browser"));
        let snap = profile(Path::new("/snap/bin/chromium"), data);
        assert!(snap.ends_with("snap/chromium/common/rustycrew"));
    }
}
