use super::*;
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    time::timeout,
};

const LIMIT: Duration = Duration::from_secs(60);

/// A program that starts another one and waits, and the number the other one tells.
#[cfg(unix)]
fn parent() -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "sleep 600 & echo $!; wait"]);
    command
}

/// `cmd.exe` cannot tell a number, so the child is looked up instead.
#[cfg(windows)]
fn parent() -> Command {
    let mut command = Command::new(crate::program::system("cmd.exe"));
    command.args(["/d", "/c", "echo ready& ping -n 600 127.0.0.1 >NUL"]);
    command
}

async fn first_line(child: &mut Child) -> String {
    let mut line = String::new();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    timeout(LIMIT, output.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    line.trim().to_owned()
}

#[cfg(target_os = "linux")]
fn is_alive(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| !stat.contains(") Z "))
}

#[cfg(all(unix, not(target_os = "linux")))]
fn is_alive(pid: &str) -> bool {
    let pid = pid.parse().unwrap();
    crate::testing::Process { pid }.is_alive()
}

#[cfg(unix)]
#[tokio::test]
async fn everything_below_ends_with_the_group() {
    let mut command = parent();
    command.stdout(Stdio::piped());
    let (mut child, group) = spawn(&mut command, Console::Shared).unwrap();
    let below = first_line(&mut child).await;
    assert!(is_alive(&below));
    group.interrupt();
    timeout(LIMIT, child.wait()).await.unwrap().unwrap();
    for _ in 0..200 {
        if !is_alive(&below) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{below} still runs");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn only_leftovers_at_work_in_the_folder_are_ended() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap();
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "sleep 600 >/dev/null & echo $!"])
        .current_dir(&folder)
        .stdout(Stdio::piped());
    let (mut child, group) = spawn(&mut command, Console::Own).unwrap();
    let below = first_line(&mut child).await;
    child.wait().await.unwrap();
    group.kill_leftovers(&folder.join("elsewhere"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(is_alive(&below), "a group of somebody else");
    group.kill_leftovers(&folder);
    for _ in 0..200 {
        if !is_alive(&below) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{below} still runs");
}

#[cfg(windows)]
mod windows {
    use super::*;

    async fn ends(group: &Group) {
        for _ in 0..500 {
            if !group.is_running() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("something still runs");
    }

    /// The program below `cmd.exe` has started.
    async fn in_front(group: &Group, name: &str) {
        for _ in 0..500 {
            if group
                .foreground()
                .is_some_and(|front| front.eq_ignore_ascii_case(name))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{:?} is in front", group.foreground());
    }

    #[tokio::test]
    async fn everything_below_ends_with_the_group() {
        for console in [Console::Own, Console::Shared] {
            let mut command = parent();
            command.stdout(Stdio::piped());
            let (mut child, group) = spawn(&mut command, console).unwrap();
            assert_eq!(first_line(&mut child).await, "ready");
            in_front(&group, "ping").await;
            group.kill();
            timeout(LIMIT, child.wait()).await.unwrap().unwrap();
            ends(&group).await;
        }
    }

    #[tokio::test]
    async fn dropping_the_group_ends_it() {
        let mut command = parent();
        command.stdout(Stdio::piped());
        let (mut child, group) = spawn(&mut command, Console::Own).unwrap();
        first_line(&mut child).await;
        drop(group);
        let status = timeout(LIMIT, child.wait()).await.unwrap().unwrap();
        assert!(!status.success());
    }

    #[tokio::test]
    async fn a_running_process_is_taken_in_with_its_children() {
        let mut command = parent();
        command.creation_flags(0x0800_0000).stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        assert_eq!(first_line(&mut child).await, "ready");
        tokio::time::sleep(Duration::from_millis(300)).await;
        let group = Group::around(child.id().unwrap()).unwrap();
        in_front(&group, "ping").await;
        group.kill();
        ends(&group).await;
        timeout(LIMIT, child.wait()).await.unwrap().unwrap();
    }
}
