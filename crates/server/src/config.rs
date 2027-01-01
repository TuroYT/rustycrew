//! Where a server keeps its data, how it is reached, and who runs it.

use crate::util::{random_token, sha256_hex};
use anyhow::Context;
use rustycrew_agents::Launch;
use rustycrew_peer::MachineSecret;
pub use rustycrew_platform::private::create_dir as create_private_dir;
use rustycrew_platform::{files, private};
use rustycrew_proto::AttachmentId;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub const DEFAULT_PORT: u16 = 4577;

#[derive(Clone, Debug)]
pub struct Config {
    /// Data folder.
    pub home: PathBuf,
    pub bind: SocketAddr,
    /// Host names accepted besides loopback names and IP addresses, e.g. behind a reverse proxy.
    pub allowed_hosts: Vec<String>,
    /// Shown to clients. The machine's host name by default.
    pub server_name: String,
    /// Address agents use to reach the MCP endpoint. Filled once the port is bound.
    pub local_url: String,
    /// Where OpenRouter is. Another address only for tests.
    pub openrouter: String,
    /// Where Anthropic is. Another address only for tests.
    pub anthropic: String,
    /// Count the usage of every conversation the agents keep on this machine.
    pub count_history: bool,
    /// Keep the machine awake while agents work, if the setting says so.
    pub keep_awake: bool,
    /// Where new releases are looked for, [`crate::updates::GITHUB`]. Empty looks nowhere.
    pub releases: String,
}

impl Config {
    pub fn new(home: PathBuf, bind: SocketAddr) -> Self {
        Self {
            home,
            bind,
            allowed_hosts: Vec::new(),
            server_name: gethostname::gethostname().to_string_lossy().into_owned(),
            local_url: String::new(),
            openrouter: "https://openrouter.ai".into(),
            anthropic: "https://api.anthropic.com".into(),
            count_history: false,
            keep_awake: false,
            releases: String::new(),
        }
    }

    /// `$RUSTYCREW_HOME`, else `$XDG_DATA_HOME/rustycrew`, else `~/.local/share/rustycrew`.
    /// On Windows, `%LOCALAPPDATA%\rustycrew` instead of the last two.
    pub fn default_home() -> Option<PathBuf> {
        let folder = |name| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        if cfg!(windows) {
            return folder("RUSTYCREW_HOME")
                .or_else(|| Some(folder("LOCALAPPDATA")?.join("rustycrew")))
                .or_else(|| Some(std::env::home_dir()?.join(r"AppData\Local\rustycrew")));
        }
        folder("RUSTYCREW_HOME")
            .or_else(|| Some(folder("XDG_DATA_HOME")?.join("rustycrew")))
            .or_else(|| Some(std::env::home_dir()?.join(".local/share/rustycrew")))
    }

    pub fn database(&self) -> PathBuf {
        self.home.join("rustycrew.sqlite")
    }
    pub fn attachments(&self) -> PathBuf {
        self.home.join("attachments")
    }
    /// The bytes of one upload.
    pub fn attachment(&self, id: &AttachmentId) -> PathBuf {
        self.attachments().join(id.as_str())
    }
    /// What users handed to agents outside the conversation.
    pub fn secrets(&self) -> PathBuf {
        self.home.join("secrets")
    }
    pub fn worktrees(&self) -> PathBuf {
        self.home.join("worktrees")
    }
    /// Holds the folders of threads without a project.
    pub fn scratch(&self) -> PathBuf {
        self.home.join("scratch")
    }

    /// Lets the next server on this folder find the agent, should this one be killed.
    pub fn mark(&self, launch: &mut Launch) {
        rustycrew_agents::mark(launch, &self.owner());
    }

    pub fn owner(&self) -> String {
        self.home.to_string_lossy().into_owned()
    }
}

/// The address a program on this machine reaches a server bound to `bind` at.
pub fn local_url(bind: SocketAddr) -> String {
    let ip = match bind.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        ip => ip,
    };
    format!("http://{}", SocketAddr::new(ip, bind.port()))
}

/// How the command line reaches the server that runs on a data folder.
#[derive(Clone, Serialize, Deserialize)]
pub struct Running {
    pub url: String,
    pub pid: u32,
    /// Bearer token with full access. The file holding it is readable by its owner only.
    pub token: String,
}

impl Running {
    fn path(home: &Path) -> PathBuf {
        home.join("server.json")
    }

    /// What the last server wrote. It may have crashed since: see [`HomeLock`].
    pub fn read(home: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(Self::path(home)).ok()?).ok()
    }

    pub fn write(&self, home: &Path) -> io::Result<()> {
        write_private(&Self::path(home), &serde_json::to_vec(self)?)
    }

    /// The last server on this folder did not end by itself, or could not end its agents.
    pub fn was_left(home: &Path) -> bool {
        Self::path(home).exists()
    }

    pub fn remove(home: &Path) {
        let _ = fs::remove_file(Self::path(home));
    }
}

/// What a server answers at `/api/proof/{challenge}`, which shows that it knows `token`
/// without telling it. Another program may use the port of a server that crashed: ask it
/// with a [`new_challenge`] before sending it a secret.
pub fn proof(token: &str, challenge: &str) -> String {
    sha256_hex(format!("rustycrew proof\n{token}\n{challenge}"))
}

pub fn new_challenge() -> String {
    random_token()
}

/// The private key of this machine, made at the first start.
///
/// A file that cannot be read is an error and never replaced: with another key, every device
/// that pinned this one would take the machine for an impostor.
pub(crate) fn machine_secret(home: &Path) -> anyhow::Result<MachineSecret> {
    let path = home.join("machine.key");
    let bytes = match fs::read(&path) {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let secret = MachineSecret::generate()?;
            write_private(&path, secret.expose())
                .with_context(|| format!("cannot write {}", path.display()))?;
            return Ok(secret);
        }
        Err(error) => {
            return Err(error).with_context(|| format!("cannot read {}", path.display()));
        }
    };
    let bytes: [u8; 32] = bytes.as_slice().try_into().map_err(|_| {
        anyhow::anyhow!(
            "{} is damaged. Put it back from a backup, or delete it and pair every phone again",
            path.display()
        )
    })?;
    private::restrict_if_exists(&path)
        .with_context(|| format!("cannot restrict {}", path.display()))?;
    Ok(MachineSecret::from_bytes(bytes))
}

/// What proves to a Connect server that it hears this machine.
pub(crate) fn connect_token(home: &Path) -> PathBuf {
    home.join("connect.token")
}

/// The key of OpenRouter, for dictation.
pub(crate) fn openrouter_key(home: &Path) -> PathBuf {
    home.join("openrouter.key")
}

/// Replaces the whole file or nothing. It is private from its first byte.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".new");
    let partial = PathBuf::from(partial);
    // Recreated rather than reused, so its permissions are ours from the first byte.
    match fs::remove_file(&partial) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut file = private::create_new(&partial)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    files::replace(&partial, path)
}

/// How long a lock may outlive its server. One that is killed cannot unlock, and a program that
/// it was starting holds a copy of the file until it runs.
const LET_GO: Duration = Duration::from_millis(400);

/// Held by the one server using a data folder. The system releases it if the process dies.
pub struct HomeLock {
    file: File,
}

impl Drop for HomeLock {
    /// Closing the file is not enough: a program being started at this very moment holds a
    /// copy of it until it runs.
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("RustyCrew is already running on this data folder{}", at(.url))]
    AlreadyRunning { url: Option<String> },
    #[error("cannot use the data folder {}: {source}", .path.display())]
    Io { path: PathBuf, source: io::Error },
}

fn at(url: &Option<String>) -> String {
    url.as_ref()
        .map_or(String::new(), |url| format!(", at {url}"))
}

impl HomeLock {
    /// Creates the folder, readable by its owner only, if needed.
    pub fn acquire(home: &Path) -> Result<Self, LockError> {
        let failed = |source| LockError::Io {
            path: home.to_owned(),
            source,
        };
        create_private_dir(home).map_err(failed)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(home.join("lock"))
            .map_err(failed)?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { file }),
                Err(TryLockError::WouldBlock) if start.elapsed() < LET_GO => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(LockError::AlreadyRunning {
                        url: Running::read(home).map(|running| running.url),
                    });
                }
                Err(TryLockError::Error(source)) => return Err(failed(source)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_platform::testing::assert_private;

    #[test]
    fn local_urls_point_at_an_address_that_answers() {
        for (bind, url) in [
            ("127.0.0.1:4577", "http://127.0.0.1:4577"),
            ("0.0.0.0:80", "http://127.0.0.1:80"),
            ("192.168.1.4:4577", "http://192.168.1.4:4577"),
            ("[::]:4577", "http://[::1]:4577"),
            ("[::1]:4577", "http://[::1]:4577"),
        ] {
            assert_eq!(local_url(bind.parse().unwrap()), url);
        }
    }

    #[test]
    fn the_key_of_the_machine_is_made_once_and_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("machine.key");
        // Left by a first start that was cut short.
        fs::write(dir.path().join("machine.key.new"), "half").unwrap();
        let secret = machine_secret(dir.path()).unwrap();
        assert_private(&path);
        let again = machine_secret(dir.path()).unwrap();
        assert_eq!(again.public(), secret.public());
        for damaged in [0, 31, 33] {
            fs::write(&path, vec![1; damaged]).unwrap();
            let error = machine_secret(dir.path()).unwrap_err().to_string();
            assert!(error.contains("damaged"), "{error}");
            assert_eq!(fs::read(&path).unwrap().len(), damaged);
        }
    }

    #[test]
    fn one_server_per_folder_and_the_second_learns_where_the_first_is() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("a/b");
        let lock = HomeLock::acquire(&home).unwrap();
        assert!(matches!(
            HomeLock::acquire(&home),
            Err(LockError::AlreadyRunning { url: None })
        ));
        let running = Running {
            url: "http://127.0.0.1:4577".into(),
            pid: 1,
            token: "t".into(),
        };
        running.write(&home).unwrap();
        running.write(&home).unwrap();
        let error = HomeLock::acquire(&home).err().unwrap().to_string();
        assert!(error.ends_with("at http://127.0.0.1:4577"), "{error}");
        drop(lock);
        HomeLock::acquire(&home).unwrap();
        Running::remove(&home);
        assert!(Running::read(&home).is_none());
    }

    #[test]
    fn a_lock_that_outlives_its_killed_server_for_a_moment_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let left = File::create(dir.path().join("lock")).unwrap();
        left.try_lock().unwrap();
        let gone = thread::spawn(move || {
            thread::sleep(LET_GO / 4);
            drop(left);
        });
        HomeLock::acquire(dir.path()).unwrap();
        gone.join().unwrap();
    }

    #[test]
    fn the_token_file_is_private_even_over_a_leftover() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("server.json.new"), "left by a crash").unwrap();
        let running = Running {
            url: String::new(),
            pid: 1,
            token: "t".into(),
        };
        running.write(dir.path()).unwrap();
        assert_private(&dir.path().join("server.json"));
        assert_eq!(Running::read(dir.path()).unwrap().token, "t");
    }

    #[test]
    fn a_data_folder_that_cannot_exist_is_named_in_the_error() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let error = HomeLock::acquire(&file.path().join("x")).err().unwrap();
        assert!(error.to_string().contains(file.path().to_str().unwrap()));
    }
}
