//! What the window itself remembers, in `desktop/` of the data folder.

use anyhow::Context;
use rustycrew_server::config::create_private_dir;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, OpenOptions},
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
        create_private_dir(&own).with_context(|| format!("cannot create {}", own.display()))?;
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
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
            .open(&partial)?
            .write_all(&serde_json::to_vec(value)?)?;
        fs::rename(partial, self.path(name))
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

    #[cfg(unix)]
    #[test]
    fn only_the_owner_reads_it() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let folder = Folder::create(home.path()).unwrap();
        folder.write("session.json", &"token").unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder.own), 0o700);
        assert_eq!(mode(&folder.path("session.json")), 0o600);
    }
}
