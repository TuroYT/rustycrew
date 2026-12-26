//! Copies of the database, for `backup` and `restore`, and the new code of `reset-owner`.

use crate::{codes, config, db, store, util};
use anyhow::{Context, bail};
use rusqlite::Connection;
use rustycrew_platform::private;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

/// Where a restored database waits for the next start.
fn restored(data: &Path) -> PathBuf {
    data.join("restored.sqlite")
}

/// A file of the data folder that is gone at the end, whatever happens.
struct Scratch(PathBuf);

impl Scratch {
    fn new(data: &Path) -> anyhow::Result<Self> {
        let path = data.join(util::new_id("copy"));
        private::create_new(&path).with_context(|| format!("cannot write {}", path.display()))?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            // Most are not there, or were moved away.
            let _ = fs::remove_file(db::sibling(&self.0, suffix));
        }
    }
}

/// Writes a whole copy of the database, also while the server runs.
pub fn backup(data: &Path, to: &mut dyn Write) -> anyhow::Result<()> {
    let database = config::database(data);
    if !database.exists() {
        bail!("there is no database in {} to copy", data.display());
    }
    let copy = Scratch::new(data)?;
    let conn = db::connect(&database)?;
    let path = copy
        .0
        .to_str()
        .context("the data folder has a name that SQLite cannot take")?;
    conn.execute("VACUUM INTO ?1", [path])
        .context("cannot copy the database")?;
    io::copy(&mut File::open(&copy.0)?, to).context("cannot write the backup")?;
    to.flush().context("cannot write the backup")
}

/// Checks a backup and leaves it for the next start: replacing the file under a running
/// server would damage it.
pub fn restore(data: &Path, from: &mut dyn Read) -> anyhow::Result<()> {
    const NOT_OURS: &str = "this is not a backup of RustyCrew Connect. Nothing was changed";
    private::create_dir(data).with_context(|| format!("cannot create {}", data.display()))?;
    let copy = Scratch::new(data)?;
    let mut file = fs::OpenOptions::new().write(true).open(&copy.0)?;
    io::copy(from, &mut file).context("cannot read the backup")?;
    file.sync_all()?;
    drop(file);

    check(&copy.0).context(NOT_OURS)?;
    let mut conn = db::connect(&copy.0).context(NOT_OURS)?;
    store::mark_restored(&mut conn, util::now())?;
    // Everything in one file, so that it can be moved.
    conn.pragma_update(None, "journal_mode", "DELETE")?;
    conn.close().map_err(|(_, error)| error)?;
    fs::rename(&copy.0, restored(data)).context("cannot put the backup in place")
}

fn check(path: &Path) -> anyhow::Result<()> {
    let conn = Connection::open(path)?;
    let state: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if state != "ok" {
        bail!("it is damaged: {state}");
    }
    conn.query_row("SELECT count(*) FROM accounts", [], |_| Ok(()))?;
    Ok(())
}

/// Puts a restored database in place. To call before the database is opened. Returns whether
/// there was one.
pub fn apply_restored(data: &Path) -> anyhow::Result<bool> {
    let restored = restored(data);
    if !restored.exists() {
        return Ok(false);
    }
    let database = config::database(data);
    // The journal of the old file must never meet the new one.
    for suffix in ["-wal", "-shm"] {
        match fs::remove_file(db::sibling(&database, suffix)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(error).context("cannot put the restored database in place");
            }
            _ => {}
        }
    }
    fs::rename(restored, database).context("cannot put the restored database in place")?;
    Ok(true)
}

/// A code with which the owner chooses a new password, once and within an hour.
pub fn reset_owner(data: &Path) -> anyhow::Result<String> {
    if restored(data).exists() {
        bail!("a backup waits to be put back. Restart Connect, then run this again");
    }
    let database = config::database(data);
    let code = codes::new();
    let has_owner = database.exists() && {
        let mut conn = db::connect(&database)?;
        store::offer_reset(&mut conn, &codes::hash(&code), util::now())?
    };
    if !has_owner {
        bail!("this server has no owner yet. Its log shows the setup code each time it starts");
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Added, NewSession, Store, testing::machine};

    async fn filled(data: &Path) -> Store {
        let store = Store::open(&config::database(data)).unwrap();
        store.offer_setup("code".into()).await.unwrap();
        let owner = store.create_owner("code".into(), "ada".into(), "hash".into(), 1);
        let owner = owner.await.unwrap().unwrap();
        let id = owner.id.clone();
        let session = NewSession {
            token_hash: "t".into(),
            browser_hash: "b".into(),
            name: "Firefox".into(),
            replaces: [None, None],
        };
        let now = util::now();
        store.add_session(owner, session, now).await.unwrap();
        let added = store.add_machine(id, machine("desk", 1), now).await;
        assert!(matches!(added.unwrap(), Added::Machine(_)));
        store
    }

    fn files(data: &Path) -> Vec<String> {
        let names = fs::read_dir(data).unwrap();
        let mut names: Vec<String> = names
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.ends_with("-wal") && !name.ends_with("-shm"))
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn a_backup_comes_back_without_its_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let store = filled(data).await;
        let mut copy = Vec::new();
        backup(data, &mut copy).unwrap();
        assert_eq!(files(data), ["connect.sqlite"]);

        // Changed after the backup, by a server that still runs.
        let ada = store.account_by_name("ada".into()).await.unwrap().unwrap();
        let machines = store.machines(ada.id.clone()).await.unwrap();
        let remove = store.remove_machine(ada.id.clone(), machines[0].id.clone());
        assert!(remove.await.unwrap());
        restore(data, &mut copy.as_slice()).unwrap();
        assert_eq!(files(data), ["connect.sqlite", "restored.sqlite"]);
        assert!(store.machines(ada.id.clone()).await.unwrap().is_empty());
        assert!(reset_owner(data).is_err());
        drop(store);

        assert!(apply_restored(data).unwrap());
        assert!(!apply_restored(data).unwrap());
        assert_eq!(files(data), ["connect.sqlite"]);
        let store = Store::open(&config::database(data)).unwrap();
        assert_eq!(store.machines(ada.id).await.unwrap(), machines);
        assert!(
            store
                .visit("t".into(), util::now())
                .await
                .unwrap()
                .is_none()
        );
        assert!(store.restored_at().await.unwrap().is_some());
        store.forget_restore().await.unwrap();
        assert_eq!(store.restored_at().await.unwrap(), None);
    }

    #[tokio::test]
    async fn what_is_not_a_backup_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        drop(filled(data).await);
        let mut good = Vec::new();
        backup(data, &mut good).unwrap();
        let other = dir.path().join("other");
        Connection::open(&other)
            .unwrap()
            .execute_batch("CREATE TABLE notes (a)")
            .unwrap();
        let other = fs::read(other).unwrap();
        fs::remove_file(dir.path().join("other")).unwrap();
        for wrong in [&b""[..], b"text", &good[..good.len() / 2], &other] {
            let mut wrong = wrong;
            let error = restore(data, &mut wrong).unwrap_err();
            assert!(format!("{error:#}").contains("not a backup"), "{error:#}");
            assert_eq!(files(data), ["connect.sqlite"]);
        }
    }

    #[tokio::test]
    async fn the_owner_gets_a_new_password_once_and_soon() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        assert!(reset_owner(data).is_err());
        assert!(files(data).is_empty(), "looking creates nothing");
        assert!(backup(data, &mut Vec::new()).is_err());

        let store = filled(data).await;
        let first = codes::hash(&reset_owner(data).unwrap());
        let code = codes::hash(&reset_owner(data).unwrap());
        let now = util::now();
        assert!(!store.reset_code_is(first, now).await.unwrap());
        assert!(store.reset_code_is(code.clone(), now).await.unwrap());
        let late = now + store::RESET_LIFETIME + 60_000;
        assert!(!store.reset_code_is(code.clone(), late).await.unwrap());
        let reset = async || {
            let reset = store.reset_owner(code.clone(), "new".into(), now);
            reset.await.unwrap()
        };
        assert_eq!(reset().await.unwrap().name, "ada");
        assert!(reset().await.is_none());
        assert!(store.visit("t".into(), now).await.unwrap().is_none());
        assert!(
            store
                .browser_account("b".into(), now)
                .await
                .unwrap()
                .is_none()
        );
    }
}
