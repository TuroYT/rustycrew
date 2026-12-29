//! What the window itself remembers, in `desktop/` of the data folder.

use anyhow::Context;
use rustycrew_i18n::t;
use rustycrew_platform::{files, private};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Folder {
    home: PathBuf,
    own: PathBuf,
}

impl Folder {
    /// Readable by its owner only: it holds the session of the window.
    pub fn create(home: &Path) -> anyhow::Result<Self> {
        let own = home.join("desktop");
        private::create_dir(&own).with_context(|| {
            t!(
                format!("cannot create {}", own.display()),
                format!("impossible de créer {}", own.display())
            )
        })?;
        Ok(Self {
            home: home.to_owned(),
            own,
        })
    }

    /// The data folder of the server.
    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn logs(&self) -> PathBuf {
        self.home.join("logs")
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.own.join(name)
    }

    /// `None` when it was never written, or by a version that wrote something else.
    pub fn read<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_slice(&fs::read(self.path(name)).ok()?).ok()
    }

    /// Replaces the file at once, so a crash leaves the old one or the new one.
    pub fn write(&self, name: &str, value: &impl Serialize) -> io::Result<()> {
        let partial = self.path(&format!("{name}.new"));
        match fs::remove_file(&partial) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        private::create_new(&partial)?.write_all(&serde_json::to_vec(value)?)?;
        files::replace(&partial, &self.path(name))
    }

    pub fn remove(&self, name: &str) {
        let _ = fs::remove_file(self.path(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back_and_broken_ones_are_forgotten() {
        let home = tempfile::tempdir().unwrap();
        let folder = Folder::create(home.path()).unwrap();
        assert_eq!(folder.read::<u16>("port.json"), None);
        folder.write("port.json", &1u16).unwrap();
        fs::write(folder.path("port.json.new"), "left by a crash").unwrap();
        folder.write("port.json", &2u16).unwrap();
        assert_eq!(folder.read("port.json"), Some(2u16));
        fs::write(folder.path("port.json"), "{").unwrap();
        assert_eq!(folder.read::<u16>("port.json"), None);
        folder.remove("port.json");
        folder.remove("port.json");
        assert!(!folder.path("port.json").exists());
    }

    #[test]
    fn only_the_owner_reads_it() {
        use rustycrew_platform::testing::assert_private;
        let home = tempfile::tempdir().unwrap();
        let folder = Folder::create(home.path()).unwrap();
        folder.write("session.json", &"token").unwrap();
        assert_private(&folder.own);
        assert_private(&folder.path("session.json"));
    }
}
