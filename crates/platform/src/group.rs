//! A program and everything it starts, ended together.
//!
//! On Unix this is a process group. On Windows it is a job object, which the program
//! cannot leave: it is put there before its first instruction, and Windows ends the job
//! when this server is gone, whatever happened to it.

use std::{io, path::Path};
use tokio::process::{Child, Command};

/// The console of a program on Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Console {
    /// That of this server, if it has one: only then can the program be asked to stop.
    Shared,
    /// One of its own, without a window: it may change its settings.
    Own,
}

#[cfg(unix)]
pub use unix::Group;
#[cfg(windows)]
pub use windows::{Group, is_running_since_before, runs_since_before};

/// Starts `command` as the head of a group. The child is killed when the group cannot be
/// made, so that nothing runs which could not be stopped.
pub fn spawn(command: &mut Command, console: Console) -> io::Result<(Child, Group)> {
    Group::lead(command, console);
    let mut child = command.spawn()?;
    match Group::begin(&child) {
        Ok(group) => Ok((child, group)),
        Err(error) => {
            let _ = child.start_kill();
            Err(error)
        }
    }
}

/// Starts a program that goes on without this server and whatever ends it, such as an
/// editor. Ctrl+C in the terminal of the server is not for it.
pub fn spawn_apart(command: &mut Command) -> io::Result<Child> {
    #[cfg(unix)]
    return command.process_group(0).spawn();
    #[cfg(windows)]
    windows::spawn_apart(command)
}

#[cfg(unix)]
mod unix {
    use super::{Child, Command, Console, Path, io};
    use rustix::process::{Pid, Signal, getpgid, kill_process_group};

    #[derive(Clone, Debug)]
    pub struct Group(Pid);

    impl Group {
        pub(super) fn lead(command: &mut Command, _: Console) {
            command.process_group(0);
        }

        pub(super) fn begin(child: &Child) -> io::Result<Self> {
            child
                .id()
                .and_then(|id| Pid::from_raw(i32::try_from(id).ok()?))
                .map(Self)
                .ok_or_else(|| io::Error::other("it has no process id"))
        }

        /// Asks every program of the group to stop. False when nobody could be asked.
        pub fn interrupt(&self) -> bool {
            kill_process_group(self.0, Signal::TERM).is_ok()
        }

        pub fn kill(&self) {
            // An error means that the group is already gone.
            let _ = kill_process_group(self.0, Signal::KILL);
        }

        /// Whether this process runs in the group.
        pub fn holds(&self, pid: u32) -> bool {
            let pid = i32::try_from(pid).ok().and_then(Pid::from_raw);
            pid.is_some_and(|pid| getpgid(Some(pid)) == Ok(self.0))
        }

        /// The number of the process that leads the group.
        pub fn id(&self) -> i32 {
            self.0.as_raw_nonzero().get()
        }

        /// Kills what is left of a group whose first program ended. Its number may belong to
        /// somebody else by now, so one of its processes has to be at work in `folder`.
        pub fn kill_leftovers(&self, folder: &Path) {
            let Ok(processes) = std::fs::read_dir("/proc") else {
                return;
            };
            let ours = processes.flatten().any(|process| {
                let process = process.path();
                group_of(&process) == Some(self.id())
                    && std::fs::read_link(process.join("cwd"))
                        .is_ok_and(|cwd| cwd.starts_with(folder))
            });
            if ours {
                self.kill();
            }
        }
    }

    fn group_of(process: &Path) -> Option<i32> {
        let stat = std::fs::read_to_string(process.join("stat")).ok()?;
        // The name of the program comes first and may hold anything: state, parent and group
        // follow its last bracket.
        let (_, rest) = stat.rsplit_once(')')?;
        rest.split_whitespace().nth(2)?.parse().ok()
    }
}

#[cfg(windows)]
mod windows {
    use super::{Child, Command, Console, Path, io};
    use crate::win32::{self, Job, Process};
    use std::{
        fs::File,
        os::windows::io::{AsHandle, BorrowedHandle},
        sync::Arc,
        time::{Duration, SystemTime},
    };

    const CREATE_SUSPENDED: u32 = 0x4;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// Dropping the last clone kills what is left of it.
    #[derive(Clone, Debug)]
    pub struct Group {
        pid: u32,
        job: Arc<Job>,
    }

    impl Group {
        pub(super) fn lead(command: &mut Command, console: Console) {
            // Without a console here, Windows would open a window for the one of the child.
            let window = match console {
                Console::Shared if has_console() => 0,
                _ => CREATE_NO_WINDOW,
            };
            command.creation_flags(CREATE_SUSPENDED | CREATE_NEW_PROCESS_GROUP | window);
        }

        pub(super) fn begin(child: &Child) -> io::Result<Self> {
            let gone = || io::Error::other("it ended at once");
            let pid = child.id().ok_or_else(gone)?;
            let job = Job::new()?;
            let process = win32::open_process(pid)?;
            job.assign(process.as_handle())?;
            win32::resume(process.as_handle())?;
            Ok(Self {
                pid,
                job: Arc::new(job),
            })
        }

        /// The group of a process that somebody else has just started. What it may have
        /// started in the meantime is taken in too.
        pub fn around(pid: u32) -> io::Result<Self> {
            let job = Job::new()?;
            job.assign(win32::open_process(pid)?.as_handle())?;
            let group = Self {
                pid,
                job: Arc::new(job),
            };
            while group.take_in_descendants()? {}
            Ok(group)
        }

        /// Whether some process below the first one was still outside.
        fn take_in_descendants(&self) -> io::Result<bool> {
            let all = win32::processes()?;
            let pairs: Vec<(u32, u32)> = all.iter().map(|one| (one.pid, one.parent)).collect();
            let mut found = false;
            for pid in below(self.pid, &pairs) {
                // One that is gone, or belongs to the system, cannot be opened.
                let Ok(process) = win32::open_process(pid) else {
                    continue;
                };
                if !self.job.holds(process.as_handle())? {
                    found |= self.job.assign(process.as_handle()).is_ok();
                }
            }
            Ok(found)
        }

        /// Asks every program of the group to stop, which only works in a shared console.
        /// False when nobody could be asked.
        pub fn interrupt(&self) -> bool {
            let sent = win32::send_break(self.pid);
            if let Err(error) = &sent {
                tracing::debug!(pid = self.pid, "cannot send Ctrl+Break: {error}");
            }
            sent.is_ok()
        }

        pub fn kill(&self) {
            if let Err(error) = self.job.terminate() {
                tracing::warn!(pid = self.pid, "cannot end a program: {error}");
            }
        }

        /// Whether any program of the group still runs.
        pub fn is_running(&self) -> bool {
            self.job.running().is_ok_and(|count| count > 0)
        }

        /// Whether this process runs in the group.
        pub fn holds(&self, pid: u32) -> bool {
            win32::open_process(pid)
                .and_then(|process| self.job.holds(process.as_handle()))
                .unwrap_or(false)
        }

        /// The program that the first one of the group started last and waits for, looked
        /// for below the scripts that only start others. The name comes without `.exe`.
        pub fn foreground(&self) -> Option<String> {
            let all = win32::processes().ok()?;
            let is = |one: &Process, name: &str| one.name.eq_ignore_ascii_case(name);
            // A number used again may name the parent of a stranger.
            let is_ours = |one: &&Process| {
                !is(one, "conhost.exe")
                    && win32::open_process(one.pid).is_ok_and(|process| {
                        let process = process.as_handle();
                        self.job.holds(process).unwrap_or(false) && has_settled(process)
                    })
            };
            let shell = &all.iter().find(|one| one.pid == self.pid)?.name;
            let mut parent = self.pid;
            let mut front = None;
            // Numbers are used again, so the parents of the table might go in circles.
            for _ in 0..all.len() {
                let mut children = all
                    .iter()
                    .filter(|one| one.parent == parent && one.pid != parent)
                    .filter(is_ours);
                let Some(child) = children.next_back() else {
                    break;
                };
                // The shell of Git starts itself once more, and that one is the shell.
                if !is(child, shell) {
                    front = Some(child.name.clone());
                    if !is(child, "cmd.exe") {
                        break;
                    }
                }
                parent = child.pid;
            }
            // That shell also hides who started a program: its parent is gone at once.
            let lost = |one: &&Process| {
                !is(one, shell) && !all.iter().any(|other| other.pid == one.parent)
            };
            let front = front.or_else(|| {
                let mut lost = all.iter().filter(lost).filter(is_ours);
                Some(lost.next_back()?.name.clone())
            });
            front.map(|name| match name.rsplit_once('.') {
                Some((stem, extension)) if extension.eq_ignore_ascii_case("exe") => stem.to_owned(),
                _ => name,
            })
        }

        /// Kills what is left of a group whose first program ended.
        pub fn kill_leftovers(&self, _: &Path) {
            self.kill();
        }
    }

    /// Some shells start programs just to draw their prompt. Nobody waits for those.
    fn has_settled(process: BorrowedHandle<'_>) -> bool {
        const SETTLED: Duration = Duration::from_millis(300);
        win32::started(process).is_ok_and(|began| began.elapsed().is_ok_and(|age| age >= SETTLED))
    }

    pub fn spawn_apart(command: &mut Command) -> io::Result<Child> {
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        let flags = CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW;
        // The task that starts the server puts it in a job, which may let nothing out.
        command
            .creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB)
            .spawn()
            .or_else(|_| command.creation_flags(flags).spawn())
    }

    /// Whether a program of this name, such as `git.exe`, runs since before `when`,
    /// whoever started it. Also true when Windows does not say.
    pub fn runs_since_before(name: &str, when: SystemTime) -> bool {
        let is_older = |pid: u32| {
            let began = win32::open_process(pid).and_then(|it| win32::started(it.as_handle()));
            // One that ended meanwhile cannot be opened, nor one of another user.
            began.is_ok_and(|began| began <= when)
        };
        win32::processes().map_or(true, |all| {
            let mut named = all.iter().filter(|one| one.name.eq_ignore_ascii_case(name));
            named.any(|one| is_older(one.pid))
        })
    }

    /// Whether this is a process that began before `when`, whoever started it.
    pub fn is_running_since_before(pid: u32, when: SystemTime) -> bool {
        let began = win32::open_process(pid).and_then(|it| win32::started(it.as_handle()));
        began.is_ok_and(|began| began <= when)
    }

    /// Its output can only be opened by a program that has one.
    fn has_console() -> bool {
        File::options().write(true).open("CONOUT$").is_ok()
    }

    /// Everything below `root` in a list of processes and their parents.
    fn below(root: u32, pairs: &[(u32, u32)]) -> Vec<u32> {
        let mut found = Vec::new();
        let mut parents = vec![root];
        while let Some(wanted) = parents.pop() {
            for &(pid, parent) in pairs {
                if parent == wanted && pid != root && !found.contains(&pid) {
                    found.push(pid);
                    parents.push(pid);
                }
            }
        }
        found
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn programs_are_known_by_name_and_age() {
            let own = std::env::current_exe().unwrap();
            let own = own.file_name().unwrap().to_str().unwrap().to_uppercase();
            assert!(runs_since_before(&own, SystemTime::now()));
            assert!(!runs_since_before(&own, SystemTime::UNIX_EPOCH));
            assert!(!runs_since_before(
                "rustycrew-no-such.exe",
                SystemTime::now()
            ));
        }

        #[test]
        fn descendants_are_found_through_circles_and_twice_the_same() {
            let pairs = [(10, 1), (11, 10), (12, 11), (13, 10), (20, 1), (10, 12)];
            let mut found = below(10, &pairs);
            found.sort_unstable();
            assert_eq!(found, [11, 12, 13]);
            assert!(below(99, &pairs).is_empty());
            assert!(below(1, &[]).is_empty());
        }
    }
}

#[cfg(test)]
mod tests;
