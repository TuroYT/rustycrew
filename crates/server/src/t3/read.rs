//! Where T3 Code keeps its files, and reading them.
//!
//! Its `secrets` folder is never opened. Each file is read on its own: what is wrong with one
//! becomes a note, and the others still count.

use super::{Profile, json, projects};
use crate::api::{Reply, invalid, not_found, paths};
use rustycrew_store::foreign;
use serde_json::{Map, Value};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const SETTINGS: &str = "settings.json";
const CLIENT: &str = "client-settings.json";
const SHORTCUTS: &str = "keybindings.json";
/// The newer one first.
const DATABASES: [&str; 2] = ["statev2.sqlite", "state.sqlite"];
/// Where the data is inside its folder: the program itself, then one built from its sources.
const STATES: [&str; 2] = ["userdata", "dev"];

/// The data of T3 Code on this machine: `T3CODE_HOME`, else `~/.t3`, on every system.
pub fn find(t3code_home: Option<PathBuf>, home: Option<&Path>) -> Option<PathBuf> {
    let base = t3code_home
        .filter(|folder| folder.is_absolute())
        .or_else(|| Some(home?.join(".t3")))?;
    data_in(&base)
}

fn has_data(folder: &Path) -> bool {
    [SETTINGS, CLIENT, SHORTCUTS]
        .iter()
        .chain(&DATABASES)
        .any(|name| folder.join(name).is_file())
}

/// `folder` itself, or the part of it that holds the data.
fn data_in(folder: &Path) -> Option<PathBuf> {
    let inside = STATES.iter().map(|state| folder.join(state));
    inside
        .chain([folder.to_owned()])
        .find(|folder| has_data(folder))
}

/// Reads the data in `folder`, which may also be the one above it.
pub fn read(folder: &Path, home: &Path) -> Reply<Profile> {
    let folder = paths::canonical(folder)?;
    if !folder.is_dir() {
        return Err(invalid(format!("{} is not a folder.", folder.display())));
    }
    let Some(folder) = data_in(&folder) else {
        return Err(not_found(format!(
            "There is no data of T3 Code in {}. Choose the folder that holds its settings.json, usually .t3 in your home folder.",
            folder.display()
        )));
    };
    let mut notes = Vec::new();
    let mut open = |name: &str| {
        json_file(&folder.join(name)).unwrap_or_else(|why| {
            notes.push(format!("{name} was left out: {why}."));
            None
        })
    };
    let settings = open(SETTINGS);
    let client = open(CLIENT);
    let shortcuts = open(SHORTCUTS);
    let mut object = |name: &str, value: Option<Value>| match value? {
        Value::Object(fields) => Some(fields),
        _ => {
            notes.push(format!("{name} was left out: it does not hold settings."));
            None
        }
    };
    let settings = object(SETTINGS, settings).unwrap_or_default();
    // Older versions had the settings at the top.
    let client = object(CLIENT, client).map(|mut fields| match fields.remove("settings") {
        Some(Value::Object(inner)) => inner,
        _ => fields,
    });
    let shortcuts = match shortcuts {
        None => Vec::new(),
        Some(Value::Array(rules)) => rules,
        Some(_) => {
            notes.push(format!("{SHORTCUTS} was left out: it is not a list."));
            Vec::new()
        }
    };
    let projects = database(&folder)
        .map_or_else(
            || Ok(Vec::new()),
            |path| foreign::rows(&path, projects::TABLE, projects::COLUMNS),
        )
        .unwrap_or_else(|error| {
            notes.push(format!("The projects were left out: {error}."));
            Vec::new()
        });
    let worktrees = worktrees(&folder, &settings, home);
    Ok(Profile {
        projects: projects::known(projects, &settings, &worktrees),
        folder,
        home: home.to_owned(),
        settings,
        client,
        shortcuts,
        notes,
    })
}

fn database(folder: &Path) -> Option<PathBuf> {
    let mut all = DATABASES.iter().map(|name| folder.join(name));
    all.find(|path| path.is_file())
}

/// Where T3 Code puts worktrees: a folder in there is never a project of its own.
fn worktrees(folder: &Path, settings: &Map<String, Value>, home: &Path) -> Vec<PathBuf> {
    let usual = folder.parent().map(|base| base.join("worktrees"));
    let chosen = settings
        .get("worktreesDirectory")
        .and_then(super::text)
        .map(|text| PathBuf::from(expand(text, home)));
    let all = usual.into_iter().chain(chosen);
    all.filter_map(|folder| paths::canonical(&folder).ok())
        .collect()
}

/// `~` and `~/folder` with the home folder, anything else as it is.
pub(super) fn expand(path: &str, home: &Path) -> String {
    let Some(rest) = path.strip_prefix('~') else {
        return path.to_owned();
    };
    let inside = rest.trim_start_matches(['/', '\\']);
    if inside.len() == rest.len() && !rest.is_empty() {
        return path.to_owned();
    }
    let full = if inside.is_empty() {
        home.to_owned()
    } else {
        home.join(inside)
    };
    full.to_string_lossy().into_owned()
}

/// `None` when there is no such file.
fn json_file(path: &Path) -> Result<Option<Value>, String> {
    if !path.exists() {
        return Ok(None);
    }
    if !path.is_file() {
        return Err("it is not a file".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("it is larger than 4 MB".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "it is not text".to_owned())?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    // The error of the parser could quote what the file holds.
    json::parse(&text)
        .map(Some)
        .map_err(|error| format!("line {} is not valid JSON", error.line().max(1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn the_data_is_found_where_t3_code_puts_it() {
        let home = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let find = |set: Option<&Path>| find(set.map(Path::to_owned), Some(home.path()));
        assert_eq!(find(None), None);
        let put = |folder: PathBuf| {
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(SETTINGS), "{}").unwrap();
            folder
        };
        let dev = put(home.path().join(".t3/dev"));
        assert_eq!(find(None), Some(dev));
        let userdata = put(home.path().join(".t3/userdata"));
        assert_eq!(find(None), Some(userdata.clone()));
        // A home that is set counts alone, a relative one does not.
        assert_eq!(find(Some(other.path())), None);
        assert_eq!(find(Some(Path::new("relative"))), Some(userdata));
        let moved = put(other.path().join("userdata"));
        assert_eq!(find(Some(other.path())), Some(moved));
        assert_eq!(super::find(None, None), None);
    }

    #[test]
    fn a_tilde_stands_for_the_home_folder() {
        let home = Path::new("/home/ada");
        assert_eq!(expand("~", home), "/home/ada");
        assert_eq!(Path::new(&expand("~/a é", home)), home.join("a é"));
        assert_eq!(Path::new(&expand(r"~\a", home)), home.join("a"));
        for same in ["", "~ada/x", "/x/~", r"C:\Users\Ada", "claude"] {
            assert_eq!(expand(same, home), same);
        }
    }

    #[test]
    fn files_are_read_up_to_a_limit_and_errors_never_quote_them() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("x.json");
        assert_eq!(json_file(&file), Ok(None));
        fs::write(&file, " \n").unwrap();
        assert_eq!(json_file(&file), Ok(None));
        fs::write(&file, "{\n\"token\": hunter2}").unwrap();
        assert_eq!(json_file(&file), Err("line 2 is not valid JSON".into()));
        fs::write(&file, [0xff, 0xfe]).unwrap();
        assert!(json_file(&file).is_err());
        let full = |bytes: usize| format!("\"{}\"", "x".repeat(bytes - 2));
        fs::write(&file, full(MAX_FILE_BYTES as usize)).unwrap();
        assert!(json_file(&file).unwrap().is_some());
        fs::write(&file, full(MAX_FILE_BYTES as usize + 1)).unwrap();
        assert!(json_file(&file).is_err());
        assert!(json_file(folder.path()).is_err());
    }
}
