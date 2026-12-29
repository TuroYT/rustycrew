//! Adds RustyCrew to the applications menu of the user, for a program that was not installed
//! by a package.

use crate::{APP_ID, PROGRAM};
use anyhow::{Context, bail};
use rustycrew_i18n::t;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

const ENTRY: &str = include_str!("../linux/io.github.turoyt.RustyCrew.desktop");
const ICON: &str = include_str!("../../web/public/icon.svg");

pub fn change(add: bool) -> anyhow::Result<()> {
    let data = data_folder().context(t!(
        "cannot find your home folder",
        "dossier personnel introuvable"
    ))?;
    if add {
        let program = env::current_exe().context(t!(
            "cannot tell where this program is",
            "impossible de savoir où se trouve ce programme"
        ))?;
        write(&data, &program)?;
        println!("RustyCrew is in your applications menu.");
    } else {
        remove(&data)?;
        println!("RustyCrew is no longer in your applications menu.");
    }
    Ok(())
}

fn data_folder() -> Option<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(env::home_dir()?.join(".local/share")))
}

fn files(data: &Path) -> [PathBuf; 2] {
    [
        data.join(format!("applications/{APP_ID}.desktop")),
        data.join(format!("icons/hicolor/scalable/apps/{APP_ID}.svg")),
    ]
}

fn write(data: &Path, program: &Path) -> anyhow::Result<()> {
    let program = program
        .to_str()
        .filter(|path| !path.chars().any(char::is_control));
    let Some(program) = program else {
        bail!(t!(
            "this program is in a folder whose name a menu cannot hold",
            "le nom du dossier de ce programme ne peut pas figurer dans un menu"
        ));
    };
    let entry = ENTRY.replace(
        &format!("Exec={PROGRAM}"),
        &format!("Exec={}", quote(program)),
    );
    for (path, content) in files(data).iter().zip([entry.as_str(), ICON]) {
        let written = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(path, content));
        written.with_context(|| {
            t!(
                format!("cannot write {}", path.display()),
                format!("impossible d’écrire {}", path.display())
            )
        })?;
    }
    // A desktop trusts the icon cache of a theme for as long as the folder of the theme is not
    // newer than it, and a file written deeper does not change that date.
    let theme = data.join("icons/hicolor");
    if let Err(error) = fs::File::open(&theme).and_then(|f| f.set_modified(SystemTime::now())) {
        eprintln!("The menu may show the icon only after you sign in again: {error}");
    }
    Ok(())
}

fn remove(data: &Path) -> anyhow::Result<()> {
    for path in files(data) {
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(error).with_context(|| {
                    t!(
                        format!("cannot remove {}", path.display()),
                        format!("impossible de supprimer {}", path.display())
                    )
                });
            }
            _ => {}
        }
    }
    Ok(())
}

/// One argument of an `Exec` line. The quoted text goes through two rounds of escaping:
/// the one of quotes, then the one of every string of the file.
fn quote(argument: &str) -> String {
    let mut quoted = String::from("\"");
    for c in argument.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_starts_this_very_program() {
        let data = tempfile::tempdir().unwrap();
        write(data.path(), Path::new("/opt/my apps/é/rustycrew-desktop")).unwrap();
        let [entry, icon] = files(data.path());
        let text = fs::read_to_string(&entry).unwrap();
        assert!(text.contains("\nExec=\"/opt/my apps/é/rustycrew-desktop\"\n"));
        assert!(icon.exists());
        remove(data.path()).unwrap();
        assert!(!entry.exists() && !icon.exists());
        remove(data.path()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_older_icon_cache_is_made_stale() {
        let data = tempfile::tempdir().unwrap();
        let theme = data.path().join("icons/hicolor");
        fs::create_dir_all(theme.join("scalable/apps")).unwrap();
        let old = SystemTime::UNIX_EPOCH;
        fs::File::open(&theme).unwrap().set_modified(old).unwrap();
        write(data.path(), Path::new("/bin/rustycrew-desktop")).unwrap();
        assert!(fs::metadata(&theme).unwrap().modified().unwrap() > old);
    }

    #[test]
    fn strange_paths_are_escaped_or_refused() {
        assert_eq!(quote("/a$b%c"), r#""/a\\$b%%c""#);
        assert_eq!(quote(r#"/a\b"c"#), r#""/a\\\\b\\"c""#);
        let data = tempfile::tempdir().unwrap();
        assert!(write(data.path(), Path::new("/a\nb")).is_err());
    }
}
