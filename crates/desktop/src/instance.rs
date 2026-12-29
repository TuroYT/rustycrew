//! One window per data folder. A second start brings the first window to the front.

use crate::folder::Folder;
use anyhow::{Context, bail};
use rustycrew_i18n::t;
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const DOOR: &str = "instance.json";
/// The first window may be closing, which waits for the agents to end.
const PATIENCE: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_millis(200);
const ANSWER: Duration = Duration::from_secs(2);
const MAX_KNOCK: usize = 4096;
/// Any program of this machine can connect: none may keep the others out for long.
const MAX_VISITORS: usize = 32;

/// Where the running window listens. The file is private, and so is the secret in it.
#[derive(Serialize, Deserialize)]
struct Door {
    port: u16,
    secret: String,
}

#[derive(Serialize, Deserialize)]
struct Knock {
    secret: String,
    /// What the desktop gave the second start, so that the first may take the focus.
    activation: Option<String>,
}

/// Held while the window exists. The system lets go of the lock if the process dies.
pub struct Instance {
    folder: Folder,
    _lock: File,
}

impl Instance {
    /// Calls `raise` for each later start, until [`Self::close_door`].
    pub fn listen(
        &self,
        raise: impl Fn(Option<String>) + Send + Sync + 'static,
    ) -> anyhow::Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let door = Door {
            port: listener.local_addr()?.port(),
            secret: Uuid::new_v4().to_string(),
        };
        self.folder.write(DOOR, &door)?;
        thread::spawn(move || {
            let host = Arc::new((door.secret, raise));
            let visitors = Arc::new(AtomicUsize::new(0));
            for stream in listener.incoming().flatten() {
                if visitors.load(Ordering::Acquire) >= MAX_VISITORS {
                    // The start behind it knocks again soon.
                    continue;
                }
                visitors.fetch_add(1, Ordering::AcqRel);
                let (host, visitors) = (host.clone(), visitors.clone());
                thread::spawn(move || {
                    let (secret, raise) = &*host;
                    let activation = answer(&stream, secret, Instant::now() + ANSWER);
                    drop(stream);
                    visitors.fetch_sub(1, Ordering::AcqRel);
                    if let Some(activation) = activation {
                        raise(activation);
                    }
                });
            }
        });
        Ok(())
    }

    /// From now on another start waits for this process to end, and takes its place.
    pub fn close_door(&self) {
        self.folder.remove(DOOR);
    }
}

/// `None` when another window took over, and is in front now.
pub fn claim(folder: &Folder) -> anyhow::Result<Option<Instance>> {
    claim_within(folder, PATIENCE)
}

fn claim_within(folder: &Folder, patience: Duration) -> anyhow::Result<Option<Instance>> {
    let path = folder.path("lock");
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| {
            t!(
                format!("cannot open {}", path.display()),
                format!("impossible d’ouvrir {}", path.display())
            )
        })?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => {
                folder.remove(DOOR);
                return Ok(Some(Instance {
                    folder: folder.clone(),
                    _lock: file,
                }));
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => {
                return Err(error).with_context(|| {
                    t!(
                        format!("cannot lock {}", path.display()),
                        format!("impossible de verrouiller {}", path.display())
                    )
                });
            }
        }
        if folder.read(DOOR).is_some_and(|door| knock(&door)) {
            return Ok(None);
        }
        if started.elapsed() >= patience {
            bail!(t!(
                "RustyCrew is already open but does not answer. Close it, then try again",
                "RustyCrew est déjà ouvert mais ne répond pas. Fermez-le, puis réessayez"
            ));
        }
        thread::sleep(PAUSE);
    }
}

fn knock(door: &Door) -> bool {
    #[cfg(windows)]
    rustycrew_platform::give_focus_away();
    let activation = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .filter(|token| !token.is_empty());
    let knock = Knock {
        secret: door.secret.clone(),
        activation,
    };
    let said = || -> anyhow::Result<bool> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, door.port));
        let mut stream = TcpStream::connect_timeout(&address, ANSWER)?;
        stream.set_read_timeout(Some(ANSWER))?;
        stream.write_all(&serde_json::to_vec(&knock)?)?;
        stream.write_all(b"\n")?;
        let mut answer = [0; 2];
        stream.read_exact(&mut answer)?;
        Ok(&answer == b"ok")
    };
    said().unwrap_or(false)
}

/// The activation token of a start that knows the secret, else `None`.
fn answer(mut stream: &TcpStream, expected: &str, until: Instant) -> Option<Option<String>> {
    let line = read_line(stream, until)?;
    let knock: Knock = serde_json::from_slice(&line).ok()?;
    if knock.secret != expected {
        return None;
    }
    stream.write_all(b"ok").ok()?;
    Some(knock.activation)
}

/// `None` when the line is too long, or not whole in time however slowly it comes.
fn read_line(mut stream: &TcpStream, until: Instant) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    let mut chunk = [0; 512];
    while line.len() <= MAX_KNOCK {
        let left = until.checked_duration_since(Instant::now())?;
        // Zero would mean no limit.
        let left = left.max(Duration::from_millis(1));
        stream.set_read_timeout(Some(left)).ok()?;
        let read = stream.read(&mut chunk).ok().filter(|read| *read > 0)?;
        line.extend_from_slice(&chunk[..read]);
        if let Some(end) = line.iter().position(|byte| *byte == b'\n') {
            line.truncate(end);
            return Some(line);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn folder() -> (tempfile::TempDir, Folder) {
        let home = tempfile::tempdir().unwrap();
        let folder = Folder::create(home.path()).unwrap();
        (home, folder)
    }

    #[test]
    fn a_second_start_raises_the_first() {
        let (_home, folder) = folder();
        let first = claim(&folder).unwrap().unwrap();
        let (raised, raises) = mpsc::channel();
        first
            .listen(move |_| {
                let _ = raised.send(());
            })
            .unwrap();
        assert!(claim(&folder).unwrap().is_none());
        raises.recv_timeout(ANSWER).unwrap();
        assert!(raises.try_recv().is_err());
    }

    #[test]
    fn a_start_during_the_end_of_the_first_takes_its_place() {
        let (_home, folder) = folder();
        let first = claim(&folder).unwrap().unwrap();
        first.listen(|_| {}).unwrap();
        first.close_door();
        let later = thread::spawn({
            let folder = folder.clone();
            move || claim(&folder).unwrap().is_some()
        });
        thread::sleep(PAUSE * 2);
        assert!(!later.is_finished());
        drop(first);
        assert!(later.join().unwrap());
    }

    #[test]
    fn a_window_that_never_answers_is_an_error_and_not_a_wait_without_end() {
        let (_home, folder) = folder();
        let _first = claim(&folder).unwrap().unwrap();
        let error = claim_within(&folder, Duration::ZERO).err().unwrap();
        assert!(error.to_string().contains("already open"), "{error}");
    }

    #[test]
    fn strangers_cannot_raise_the_window() {
        let (_home, folder) = folder();
        let first = claim(&folder).unwrap().unwrap();
        let (raised, raises) = mpsc::channel();
        first
            .listen(move |_| {
                let _ = raised.send(());
            })
            .unwrap();
        let door: Door = folder.read(DOOR).unwrap();
        let guess = Door {
            secret: "guess".into(),
            port: door.port,
        };
        assert!(!knock(&guess));
        let mut noise = TcpStream::connect((Ipv4Addr::LOCALHOST, door.port)).unwrap();
        noise.write_all(b"\xff\n").unwrap();
        assert!(knock(&door));
        raises.recv_timeout(ANSWER).unwrap();
        assert!(raises.try_recv().is_err());
    }

    #[test]
    fn a_slow_stranger_keeps_nobody_out_and_is_let_go() {
        let (_home, folder) = folder();
        let first = claim(&folder).unwrap().unwrap();
        first.listen(|_| {}).unwrap();
        let door: Door = folder.read(DOOR).unwrap();
        let address = (Ipv4Addr::LOCALHOST, door.port);
        let mut slow = TcpStream::connect(address).unwrap();
        let started = Instant::now();
        slow.write_all(b"{").unwrap();
        assert!(knock(&door));
        // One byte well within each wait does not add to the time it has.
        while slow.write_all(b" ").is_ok() {
            assert!(started.elapsed() < ANSWER * 3, "still held");
            thread::sleep(ANSWER / 8);
        }
    }

    #[test]
    fn a_line_has_to_be_whole_and_short() {
        let read = |sent: &[u8]| {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            client.write_all(sent).unwrap();
            drop(client);
            let (stream, _) = listener.accept().unwrap();
            read_line(&stream, Instant::now() + ANSWER)
        };
        assert_eq!(read(b""), None);
        assert_eq!(read(b"ab"), None);
        assert_eq!(read(b"\n"), Some(Vec::new()));
        assert_eq!(read(b"ab\nc"), Some(b"ab".to_vec()));
        assert_eq!(read(&[b'a'; MAX_KNOCK * 2]), None);
    }
}
