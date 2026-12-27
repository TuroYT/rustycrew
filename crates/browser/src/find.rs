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
    /// What Ubuntu installs as `chromium-browser` is a script that starts a snap.
    #[error(
        "{path} only starts the snap {snap}, which is not installed. Install it with \
         \"sudo snap install {snap}\", or install Google Chrome."
    )]
    Snap { path: String, snap: String },
}

/// Where the commands of snaps are.
const SNAPS: &str = "/snap/bin";
/// A script that starts a snap is shorter.
const MAX_SCRIPT: u64 = 16 * 1024;

/// The browser at the path of the settings, or the first one that is installed.
pub fn find(configured: Option<&str>) -> Result<Found, Missing> {
    let configured = configured.map(str::trim).filter(|path| !path.is_empty());
    let search = program::search_path();
    let Some(path) = configured else {
        return installed(&search);
    };
    let program = inside_bundle(Path::new(path));
    let found = program::find(program.as_os_str(), &search);
    let found = found.ok_or_else(|| Missing::Path(path.to_owned()))?;
    let path = behind(found, Path::new(SNAPS))?;
    Ok(Found {
        name: name_of(&path),
        path,
    })
}

/// The command of the snap that a script starts, or the program itself when it is none.
fn behind(program: PathBuf, snaps: &Path) -> Result<PathBuf, Missing> {
    let Some(snap) = started_snap(&program, snaps) else {
        return Ok(program);
    };
    let command = snaps.join(&snap);
    match command.exists() {
        true => Ok(command),
        false => Err(Missing::Snap {
            path: program.to_string_lossy().into_owned(),
            snap,
        }),
    }
}

/// The name in `exec /snap/bin/chromium "$@"`.
fn started_snap(program: &Path, snaps: &Path) -> Option<String> {
    let is_short = std::fs::metadata(program).is_ok_and(|file| file.len() <= MAX_SCRIPT);
    let script = is_short.then(|| std::fs::read(program).ok()).flatten()?;
    let script = String::from_utf8_lossy(&script);
    let (_, rest) = script
        .strip_prefix("#!")?
        .split_once(&format!("{}/", snaps.to_str()?))?;
    let is_name = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    let name = rest.split(|c| !is_name(c)).next()?;
    (!name.is_empty()).then(|| name.to_owned())
}

/// The program of a macOS application, for somebody who gave its folder.
fn inside_bundle(path: &Path) -> PathBuf {
    let is_bundle = path.extension().is_some_and(|ending| ending == "app");
    match path.file_stem().filter(|_| is_bundle && path.is_dir()) {
        Some(name) => path.join("Contents/MacOS").join(name),
        None => path.to_owned(),
    }
}

fn installed(search: &OsStr) -> Result<Found, Missing> {
    let commands = COMMANDS.iter().filter_map(|(name, command)| {
        let path = program::find(OsStr::new(command), search)?;
        Some((*name, path))
    });
    let places = places()
        .into_iter()
        .filter(|(_, path)| program::find(path.as_os_str(), search).is_some());
    first(commands.chain(places), Path::new(SNAPS))
}

/// The first of these that works.
fn first(
    programs: impl Iterator<Item = (&'static str, PathBuf)>,
    snaps: &Path,
) -> Result<Found, Missing> {
    let mut missing = Missing::None;
    let mut found = Vec::new();
    for (name, path) in programs {
        match behind(path, snaps) {
            Ok(path) => found.push(Found {
                name: name.to_owned(),
                path,
            }),
            Err(error) => missing = error,
        }
    }
    // A snap may only write below its own folder: see `profile`.
    found.sort_by_key(|found| snap_of(&found.path).is_some());
    found.into_iter().next().ok_or(missing)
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

/// The snap that a command belongs to.
fn snap_of(path: &Path) -> Option<String> {
    let is_snap = path.starts_with("/snap")
        || std::fs::canonicalize(path).is_ok_and(|real| {
            // The command of a snap leads to the program that starts every snap.
            real.ends_with("bin/snap")
        });
    // A snap with several commands calls them `snap.command`.
    let command = path.file_name()?.to_str()?;
    is_snap.then(|| command.split('.').next().unwrap_or(command).to_owned())
}

/// Where the browser keeps what it remembers: inside the data folder of RustyCrew, and for a
/// snap below its own folder, the only one it may write to. There each data folder has a
/// profile of its own, since two browsers cannot share one.
pub fn profile(browser: &Path, data: &Path) -> PathBuf {
    match (snap_of(browser), env::home_dir()) {
        (Some(snap), Some(home)) => home.join("snap").join(snap).join("common").join(format!(
            "rustycrew-{:016x}",
            fingerprint(data.as_os_str().as_encoded_bytes())
        )),
        _ => data.join("browser"),
    }
}

/// FNV-1a: the same in every build, unlike the hashes of the standard library.
fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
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
    fn each_snap_and_each_data_folder_has_a_profile_of_its_own() {
        let data = Path::new("/data");
        assert_eq!(profile(Path::new("/usr/bin/x"), data), data.join("browser"));
        let of = |snap: &str, data: &str| profile(Path::new(snap), Path::new(data));
        let chromium = of("/snap/bin/chromium", "/data");
        let folder = chromium.parent().unwrap();
        assert!(folder.ends_with("snap/chromium/common"), "{chromium:?}");
        assert_ne!(chromium, of("/snap/bin/chromium", "/other"));
        assert_eq!(chromium, of("/snap/bin/chromium", "/data"));
        let brave = of("/snap/bin/brave.stable", "/data");
        assert!(brave.parent().unwrap().ends_with("snap/brave/common"));
        assert_eq!(fingerprint(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[cfg(unix)]
    #[test]
    fn a_script_that_starts_a_snap_is_taken_for_the_snap() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let snaps = folder.path().join("snap");
        std::fs::create_dir(&snaps).unwrap();
        let program = |path: PathBuf, text: &str| {
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
            path
        };
        let of_ubuntu = format!(
            "#!/bin/sh\nif ! [ -x {0}/chromium ]; then\n    exit 1\nfi\nexec {0}/chromium \"$@\"\n",
            snaps.display()
        );
        let script = program(folder.path().join("chromium-browser"), &of_ubuntu);
        let own = program(
            folder.path().join("chrome"),
            "#!/bin/sh\nexec /opt/chrome\n",
        );
        let both = || [(NAMES[1], script.clone()), (NAMES[0], own.clone())].into_iter();

        let Err(Missing::Snap { snap, .. }) = first(both().take(1), &snaps) else {
            panic!("the snap is not there")
        };
        assert_eq!(snap, "chromium");
        assert_eq!(first(both(), &snaps).unwrap().path, own);

        let command = program(snaps.join("chromium"), "x");
        assert_eq!(behind(script.clone(), &snaps), Ok(command));
        assert_eq!(behind(own.clone(), &snaps), Ok(own));
        // A real browser is not read, and one that cannot be read is left alone.
        let large = program(folder.path().join("large"), &of_ubuntu.repeat(200));
        assert_eq!(started_snap(&large, &snaps), None);
        assert_eq!(started_snap(Path::new("/no/such"), &snaps), None);
    }
}
