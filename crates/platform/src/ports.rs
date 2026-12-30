//! Which programs of this machine answer on which port.

use std::path::{Path, PathBuf};

/// A program that waits for connections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listener {
    pub port: u16,
    pub pid: u32,
    /// Its name, without `.exe`.
    pub program: String,
    /// Where it works. Windows does not say.
    pub folder: Option<PathBuf>,
}

/// Those of this user, as far as the system tells. Reads many small files or starts a program:
/// not for a thread that serves others.
pub fn listeners() -> Vec<Listener> {
    let mut found = system::listeners();
    found.sort_by_key(|one| (one.port, one.pid));
    // One that listens for both versions of the protocol.
    found.dedup_by_key(|one| (one.port, one.pid));
    found
}

/// Whether a program that prints to `file`, or one that it started, waits for connections.
/// `None` when nobody prints to it, or when the system does not tell, as on Windows. As slow
/// as [`listeners`].
pub fn listens_behind(file: &Path) -> Option<bool> {
    #[cfg(windows)]
    {
        let _ = file;
        None
    }
    #[cfg(not(windows))]
    {
        // The system names the real file, without links.
        let file = std::fs::canonicalize(file).ok()?;
        let family = family(system::printers(&file), &system::parents());
        (!family.is_empty()).then(|| listeners().iter().any(|one| family.contains(&one.pid)))
    }
}

/// These processes and all below them, from pairs of a process and its parent.
#[cfg(any(not(windows), test))]
fn family(mut found: Vec<u32>, parents: &[(u32, u32)]) -> Vec<u32> {
    let mut at = 0;
    while let Some(&wanted) = found.get(at) {
        for &(pid, parent) in parents {
            if parent == wanted && !found.contains(&pid) {
                found.push(pid);
            }
        }
        at += 1;
    }
    found
}

#[cfg(target_os = "linux")]
mod system {
    use super::Listener;
    use std::{collections::HashMap, fs, os::unix::fs::PermissionsExt, path::Path};

    fn processes() -> impl Iterator<Item = u32> {
        let all = fs::read_dir("/proc").into_iter().flatten().flatten();
        all.filter_map(|one| one.file_name().to_str()?.parse().ok())
    }

    /// Those that have this file open to write. Not only as their output: a shell keeps that
    /// under another number while it sends the output of a command elsewhere.
    pub fn printers(file: &Path) -> Vec<u32> {
        let writes = |entry: &fs::DirEntry| {
            // The rights of the link are those of the open file.
            let is_open_to_write = |meta: fs::Metadata| meta.permissions().mode() & 0o200 != 0;
            fs::read_link(entry.path()).is_ok_and(|to| to == file)
                && entry.metadata().is_ok_and(is_open_to_write)
        };
        let prints = |pid: &u32| {
            let files = fs::read_dir(format!("/proc/{pid}/fd"));
            files
                .into_iter()
                .flatten()
                .flatten()
                .any(|one| writes(&one))
        };
        processes().filter(prints).collect()
    }

    /// Every process with its parent.
    pub fn parents() -> Vec<(u32, u32)> {
        let parent = |pid| {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            // The name of the program comes first and may hold anything.
            let (_, rest) = stat.rsplit_once(')')?;
            Some((pid, rest.split_whitespace().nth(1)?.parse().ok()?))
        };
        processes().filter_map(parent).collect()
    }

    pub fn listeners() -> Vec<Listener> {
        let tables = ["/proc/net/tcp", "/proc/net/tcp6"];
        let sockets: HashMap<u64, u16> = tables
            .iter()
            .filter_map(|table| fs::read_to_string(table).ok())
            .flat_map(|table| listening(&table))
            .collect();
        let Ok(processes) = fs::read_dir("/proc") else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for process in processes.flatten() {
            let Some(pid) = process
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
            else {
                continue;
            };
            let folder = process.path();
            // Only those of this user can be read.
            let Ok(files) = fs::read_dir(folder.join("fd")) else {
                continue;
            };
            let mut ports: Vec<u16> = files
                .flatten()
                .filter_map(|file| fs::read_link(file.path()).ok())
                .filter_map(|target| sockets.get(&socket(target.to_str()?)?).copied())
                .collect();
            ports.sort_unstable();
            ports.dedup();
            if ports.is_empty() {
                continue;
            }
            let program = fs::read_to_string(folder.join("comm")).unwrap_or_default();
            let place = fs::read_link(folder.join("cwd")).ok();
            found.extend(ports.into_iter().map(|port| Listener {
                port,
                pid,
                program: program.trim().to_owned(),
                folder: place.clone(),
            }));
        }
        found
    }

    /// The number in `socket:[12345]`.
    fn socket(target: &str) -> Option<u64> {
        let number = target.strip_prefix("socket:[")?.strip_suffix(']')?;
        number.parse().ok()
    }

    /// Number and port of the sockets in a table of the kernel that listen.
    fn listening(table: &str) -> Vec<(u64, u16)> {
        const LISTEN: &str = "0A";
        let read = |line: &str| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (_, port) = fields.get(1)?.rsplit_once(':')?;
            if *fields.get(3)? != LISTEN {
                return None;
            }
            let port = u16::from_str_radix(port, 16).ok()?;
            Some((fields.get(9)?.parse().ok()?, port))
        };
        table.lines().skip(1).filter_map(read).collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_table_of_the_kernel_is_read() {
            let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   \
                0: 0100007F:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1 0 100\n   \
                1: 0100007F:0BB9 0100007F:1F90 01 00000000:00000000 00:00000000 00000000  1000        0 4243 1 0 100\n   \
                2: 0000000000000000\n";
            assert_eq!(listening(table), [(4242, 3000)]);
            assert_eq!(socket("socket:[42]"), Some(42));
            assert_eq!(socket("/dev/null"), None);
        }
    }
}

#[cfg(windows)]
mod system {
    use super::Listener;
    use crate::{program, win32};
    use std::{collections::HashMap, os::windows::process::CommandExt, process::Command};

    pub fn listeners() -> Vec<Listener> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let ask = |protocol: &str| {
            Command::new(program::system("netstat.exe"))
                .args(["-ano", "-p", protocol])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .map(|said| super::netstat(&String::from_utf8_lossy(&said.stdout)))
                .unwrap_or_default()
        };
        let names: HashMap<u32, String> = win32::processes()
            .unwrap_or_default()
            .into_iter()
            .map(|one| (one.pid, one.name))
            .collect();
        let found = ["TCP", "TCPv6"].into_iter().flat_map(ask);
        found
            .filter_map(|(port, pid)| {
                let name = names.get(&pid)?;
                Some(Listener {
                    port,
                    pid,
                    program: name.trim_end_matches(".exe").to_owned(),
                    folder: None,
                })
            })
            .collect()
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod system {
    use super::Listener;
    use std::{ffi::OsStr, path::Path, process::Command};

    /// What a program prints, nothing when it cannot run.
    fn ask<A: AsRef<OsStr>>(program: &str, arguments: &[A]) -> String {
        let said = Command::new(program).args(arguments).output();
        said.map(|said| String::from_utf8_lossy(&said.stdout).into_owned())
            .unwrap_or_default()
    }

    /// Those that have this file open to write.
    pub fn printers(file: &Path) -> Vec<u32> {
        let mut arguments = ["-w", "-Fpa", "--"].map(OsStr::new).to_vec();
        arguments.push(file.as_os_str());
        super::writers(&ask("lsof", &arguments))
    }

    /// Every process with its parent.
    pub fn parents() -> Vec<(u32, u32)> {
        let read = |line: &str| {
            let (pid, parent) = line.trim().split_once(char::is_whitespace)?;
            Some((pid.parse().ok()?, parent.trim().parse().ok()?))
        };
        let said = ask("ps", &["-A", "-o", "pid=,ppid="]);
        said.lines().filter_map(read).collect()
    }

    pub fn listeners() -> Vec<Listener> {
        let ask = |arguments: &[&str]| ask("lsof", arguments);
        let mut found = super::lsof(&ask(&["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn"]));
        if found.is_empty() {
            return found;
        }
        let pids: Vec<String> = found.iter().map(|one| one.pid.to_string()).collect();
        let folders = super::folders(&ask(&["-a", "-d", "cwd", "-p", &pids.join(","), "-Fpn"]));
        for one in &mut found {
            one.folder = folders.get(&one.pid).cloned();
        }
        found
    }
}

/// Port and process of what listens. The word for "listening" is in the language of the
/// system, but nothing is at the other end of such a socket.
#[cfg(any(windows, test))]
fn netstat(text: &str) -> Vec<(u16, u32)> {
    let read = |line: &str| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [kind, local, far, .., pid] = fields[..] else {
            return None;
        };
        if kind != "TCP" || !far.ends_with(":0") {
            return None;
        }
        let (_, port) = local.rsplit_once(':')?;
        Some((port.parse().ok()?, pid.parse().ok()?))
    };
    text.lines().filter_map(read).collect()
}

/// `p` begins a process, `c` is its command and each `n` an address.
#[cfg(any(not(any(target_os = "linux", windows)), test))]
fn lsof(text: &str) -> Vec<Listener> {
    let (mut pid, mut program) = (0, "");
    let mut found = Vec::new();
    for line in text.lines() {
        if let Some(number) = line.strip_prefix('p') {
            pid = number.parse().unwrap_or(0);
        } else if let Some(command) = line.strip_prefix('c') {
            program = command;
        } else if let Some(port) = line.strip_prefix('n').and_then(|n| n.rsplit_once(':'))
            && let Ok(port) = port.1.parse()
        {
            found.push(Listener {
                port,
                pid,
                program: program.to_owned(),
                folder: None,
            });
        }
    }
    found
}

/// `p` begins a process, and each `a` tells how it has the file: `r`, `w` or `u` for both.
#[cfg(any(not(any(target_os = "linux", windows)), test))]
fn writers(text: &str) -> Vec<u32> {
    let mut pid: Option<u32> = None;
    let mut found = Vec::new();
    for line in text.lines() {
        if let Some(number) = line.strip_prefix('p') {
            pid = number.parse().ok();
        } else if matches!(line, "aw" | "au") {
            // Once for each process.
            found.extend(pid.take());
        }
    }
    found
}

#[cfg(any(not(any(target_os = "linux", windows)), test))]
fn folders(text: &str) -> std::collections::HashMap<u32, PathBuf> {
    let mut pid = 0;
    let mut found = std::collections::HashMap::new();
    for line in text.lines() {
        if let Some(number) = line.strip_prefix('p') {
            pid = number.parse().unwrap_or(0);
        } else if let Some(folder) = line.strip_prefix('n') {
            found.insert(pid, folder.into());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_windows_says_is_read_in_every_language() {
        let text = "\r\nAktive Verbindungen\r\n\r\n  Proto  Lokale Adresse  Remoteadresse  Status  PID\r\n  \
            TCP    0.0.0.0:3000           0.0.0.0:0              ABHÖREN         1234\r\n  \
            TCP    [::1]:5173             [::]:0                 ABHÖREN         77\r\n  \
            TCP    127.0.0.1:3000         127.0.0.1:51234        HERGESTELLT     1234\r\n";
        assert_eq!(netstat(text), [(3000, 1234), (5173, 77)]);
        assert!(netstat("").is_empty());
    }

    #[test]
    fn what_a_mac_says_is_read() {
        let text = "p12\ncnode\nf20\nn*:3000\nf21\nn[::1]:3001\np13\ncruby\nf4\nn127.0.0.1:4567\n";
        let found: Vec<_> = lsof(text)
            .into_iter()
            .map(|one| (one.pid, one.program, one.port))
            .collect();
        let expected = [(12, "node", 3000), (12, "node", 3001), (13, "ruby", 4567)];
        assert_eq!(
            found,
            expected.map(|(pid, name, port)| (pid, name.to_owned(), port))
        );
        let text = "p12\nf1\naw\nf2\naw\np13\nf20\nar\np14\nf3\nar\nf4\nau\n";
        assert_eq!(writers(text), [12, 14]);
        let places = folders("p12\nfcwd\nn/Users/a/my app\np13\nfcwd\nn/tmp\n");
        assert_eq!(places[&12], PathBuf::from("/Users/a/my app"));
        assert_eq!(places.len(), 2);
    }

    #[test]
    fn a_family_is_found_whatever_the_order() {
        let parents = [(5, 4), (4, 2), (3, 1), (2, 1), (1, 1), (9, 8)];
        assert_eq!(family(vec![2], &parents), [2, 4, 5]);
        assert_eq!(family(vec![1, 4], &parents), [1, 4, 3, 2, 5]);
        assert!(family(Vec::new(), &parents).is_empty());
    }

    /// Not a test: the server that the next one starts.
    #[test]
    #[ignore = "run by another test"]
    fn a_server() {
        let _socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(60));
    }

    #[cfg(unix)]
    #[test]
    fn a_server_is_told_from_a_command_that_waits() {
        use std::{
            fs::File,
            os::unix::process::CommandExt,
            process::Command,
            time::{Duration, Instant},
        };
        let folder = tempfile::tempdir().unwrap();
        // What they print goes elsewhere: only the shell still has the file. Some shells then
        // keep it under another number.
        let start = |name: &str, script: &str| {
            let path = folder.path().join(name);
            let file = File::create(&path).unwrap();
            let mut shell = Command::new("sh");
            shell
                .args(["-c", script])
                .arg(std::env::current_exe().unwrap());
            shell.stderr(file.try_clone().unwrap()).stdout(file);
            (shell.process_group(0).spawn().unwrap(), path)
        };
        let server = r#""$0" --ignored --exact ports::tests::a_server >/dev/null 2>&1; true"#;
        let (mut server, served) = start("a server.output", server);
        let (mut wait, waited) = start("wait.output", "sleep 60 >/dev/null 2>&1; true");

        let end = Instant::now() + Duration::from_secs(30);
        while listens_behind(&served) != Some(true) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        let found = (listens_behind(&served), listens_behind(&waited));
        // This program has the file open, as an agent does, without printing to it.
        let kept = folder.path().join("kept.output");
        std::fs::write(&kept, "").unwrap();
        let _kept = File::open(&kept).unwrap();
        let nobody = (
            listens_behind(&kept),
            listens_behind(&folder.path().join("gone")),
        );
        for shell in [&mut server, &mut wait] {
            let group = i32::try_from(shell.id()).unwrap();
            let group = rustix::process::Pid::from_raw(group).unwrap();
            rustix::process::kill_process_group(group, rustix::process::Signal::KILL).unwrap();
            shell.wait().unwrap();
        }
        assert_eq!(found, (Some(true), Some(false)));
        assert_eq!(nobody, (None, None));
    }

    #[test]
    fn a_port_of_this_program_is_found() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let found = listeners();
        let own = found.iter().find(|one| one.port == port);
        let own = own.expect("the own port");
        assert_eq!(own.pid, std::process::id());
        if cfg!(target_os = "linux") {
            assert_eq!(own.folder, std::env::current_dir().ok());
        }
    }
}
