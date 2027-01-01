//! Several accounts of one agent. Claude Code and Codex keep the sign-in of an account in a
//! folder, and a variable of the entry names that folder: see [`account_folder`].
//!
//! Only a folder that a save brings in or changes is looked at, so settings that were stored
//! before, or imported, never keep another setting from being saved.

use super::{Reply, invalid, paths};
use crate::catalog;
use rustycrew_agents::{
    Launch,
    history::{Source, account_folder},
};
use rustycrew_platform::{path::canonicalize, private};
use rustycrew_proto::{AgentId, Settings};
use std::path::{Path, PathBuf};

/// The folder that the entry itself names, as it is written.
fn named(launch: &Launch) -> Option<&str> {
    let (variable, _) = account_folder(launch.driver)?;
    launch.env.get(variable).map(String::as_str)
}

/// Writes out the `~` of each new folder and refuses one that cannot hold an account of its own.
/// Returns the new folders, for [`create`].
pub(crate) fn settle(settings: &mut Settings, stored: &Settings) -> Reply<Vec<PathBuf>> {
    let before = catalog::described(stored);
    let is_new = |id: &AgentId, launch: &Launch| {
        let old = before.iter().find(|(known, _)| known == id);
        old.is_none_or(|(_, old)| old.driver != launch.driver || named(old) != named(launch))
    };
    let mut changed = Vec::new();
    for (id, launch) in catalog::described(settings) {
        let Some((variable, _)) = account_folder(launch.driver) else {
            continue;
        };
        let Some(typed) = named(&launch).filter(|_| is_new(&id, &launch)) else {
            continue;
        };
        let explain = |message: String| invalid(format!("The account folder of {id}: {message}"));
        let folder = paths::expand(typed).map_err(|error| explain(error.message))?;
        let own = real(&folder);
        if own.parent().is_none() || paths::home().is_ok_and(|home| real(&home) == own) {
            return Err(explain("Choose a folder that holds nothing else.".into()));
        }
        if folder.exists() && !folder.is_dir() {
            return Err(explain(format!("{} is not a folder.", folder.display())));
        }
        if let Some(entry) = settings.agents.get_mut(&id) {
            entry.env.insert(variable.into(), paths::text(&folder)?);
        }
        changed.push((id, folder));
    }
    let all = catalog::described(settings);
    for (id, folder) in &changed {
        let driver = all.iter().find(|(known, _)| known == id);
        let Some(driver) = driver.map(|(_, launch)| launch.driver) else {
            continue;
        };
        let own = real(folder);
        let other = all.iter().find(|(other, launch)| {
            other != id
                && launch.driver == driver
                && Source::of(launch).is_some_and(|source| real(source.root()) == own)
        });
        if let Some((other, _)) = other {
            return Err(invalid(format!(
                "{} already belongs to {other}. Each account needs a folder of its own.",
                folder.display()
            )));
        }
    }
    Ok(changed.into_iter().map(|(_, folder)| folder).collect())
}

/// Creates the folders that are not there yet, for their owner only: Codex does not start
/// without its folder.
pub(super) fn create(folders: &[PathBuf]) -> Reply<()> {
    for folder in folders.iter().filter(|folder| !folder.exists()) {
        private::create_dir(folder).map_err(|error| paths::explain(folder, &error))?;
    }
    Ok(())
}

/// The path without links, as far as it exists.
fn real(path: &Path) -> PathBuf {
    for known in path.ancestors() {
        if let Ok(found) = canonicalize(known) {
            return match path.strip_prefix(known) {
                Ok(rest) if !rest.as_os_str().is_empty() => found.join(rest),
                _ => found,
            };
        }
    }
    path.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_platform::testing::link_folder;
    use rustycrew_proto::{AgentSettings, Driver};

    fn account(driver: Driver, folder: Option<&str>) -> AgentSettings {
        let variable = account_folder(driver).map_or("X", |(variable, _)| variable);
        AgentSettings {
            driver: Some(driver),
            command: "agent".into(),
            env: folder
                .map(|folder| (variable.to_owned(), folder.to_owned()))
                .into_iter()
                .collect(),
            ..AgentSettings::default()
        }
    }

    fn with(entries: &[(&str, AgentSettings)]) -> Settings {
        Settings {
            agents: entries
                .iter()
                .map(|(id, agent)| (AgentId::new(*id), agent.clone()))
                .collect(),
            ..Settings::default()
        }
    }

    fn settled(new: &Settings, stored: &Settings) -> Result<(Settings, Vec<PathBuf>), String> {
        let mut new = new.clone();
        let folders = settle(&mut new, stored).map_err(|error| error.message)?;
        Ok((new, folders))
    }

    #[test]
    fn a_tilde_is_written_out_and_the_folder_is_created_for_its_owner() {
        let home = paths::home().unwrap();
        let none = Settings::default();
        let work = with(&[(
            "work",
            account(Driver::Claude, Some(" ~/.claude-work-test ")),
        )]);
        let (saved, folders) = settled(&work, &none).unwrap();
        let expected = home.join(".claude-work-test");
        assert_eq!(folders, std::slice::from_ref(&expected));
        assert_eq!(
            saved.agents[&AgentId::new("work")].env["CLAUDE_CONFIG_DIR"],
            expected.to_str().unwrap()
        );
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("a/é b");
        create(std::slice::from_ref(&inner)).unwrap();
        create(std::slice::from_ref(&inner)).unwrap();
        assert!(inner.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = inner.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn a_folder_that_cannot_hold_an_account_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "x").unwrap();
        let root = dir.path().ancestors().last().unwrap().to_str().unwrap();
        for bad in [
            "",
            "  ",
            "relative",
            "~",
            "~other/x",
            root,
            file.to_str().unwrap(),
        ] {
            for driver in [Driver::Claude, Driver::Codex] {
                let new = with(&[("work", account(driver, Some(bad)))]);
                let error = settled(&new, &Settings::default()).unwrap_err();
                assert!(error.contains("work"), "{bad:?}: {error}");
            }
        }
    }

    #[test]
    fn two_entries_never_share_a_folder_but_different_agents_may() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("one");
        std::fs::create_dir(&folder).unwrap();
        let link = dir.path().join("link");
        link_folder(&folder, &link);
        let (folder, link) = (folder.to_str().unwrap(), link.to_str().unwrap());
        let none = Settings::default();
        for other in [folder, link] {
            let both = with(&[
                ("a", account(Driver::Claude, Some(folder))),
                ("b", account(Driver::Claude, Some(other))),
            ]);
            let error = settled(&both, &none).unwrap_err();
            assert!(error.contains("already belongs to"), "{error}");
        }
        let mixed = with(&[
            ("a", account(Driver::Claude, Some(folder))),
            ("b", account(Driver::Codex, Some(folder))),
        ]);
        assert!(settled(&mixed, &none).is_ok());
        // Without a folder, an entry is another way to run the first account.
        let same = with(&[("a", account(Driver::Claude, None))]);
        assert!(settled(&same, &none).unwrap().1.is_empty());
    }

    #[test]
    fn the_first_account_keeps_its_folder() {
        // Unless the environment of the tests moves it.
        let launch = catalog::described(&Settings::default()).remove(1).1;
        let usual = Source::of(&launch).unwrap();
        let new = with(&[("work", account(Driver::Codex, usual.root().to_str()))]);
        let error = settled(&new, &Settings::default()).unwrap_err();
        assert!(error.contains("already belongs to codex"), "{error}");
    }

    #[test]
    fn what_was_stored_before_never_blocks_another_change() {
        let odd = with(&[
            ("a", account(Driver::Claude, Some("relative"))),
            ("b", account(Driver::Claude, Some("/same"))),
            ("c", account(Driver::Claude, Some("/same"))),
        ]);
        let mut new = odd.clone();
        new.branch_prefix = "x/".into();
        new.agents.get_mut(&AgentId::new("b")).unwrap().enabled = false;
        let (saved, folders) = settled(&new, &odd).unwrap();
        assert_eq!(saved, new);
        assert!(folders.is_empty());
    }

    #[test]
    fn a_path_that_does_not_exist_is_followed_as_far_as_it_does() {
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("inside");
        std::fs::create_dir(&inside).unwrap();
        let link = dir.path().join("link");
        link_folder(&inside, &link);
        assert_eq!(real(&link.join("x/y")), real(&inside).join("x/y"));
        assert_eq!(real(&link), real(&inside));
    }
}
