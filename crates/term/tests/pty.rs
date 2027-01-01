//! Real shells on real ptys. Every test uses `/bin/sh` and a temp directory.
//!
//! Only on Unix: they rest on its signals and on a pty that passes every byte on. What they
//! promise is checked for Windows in `conpty.rs`.
#![cfg(unix)]

use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

use rustycrew_platform::program::Program;
use rustycrew_term::{Attachment, RETAINED_BYTES, TermError, TermEvent, TermSpec, Terminal};
use tokio::{sync::broadcast::error::RecvError, time::timeout};

const WAIT: Duration = Duration::from_secs(20);

fn spec(command: &str) -> TermSpec {
    TermSpec {
        cwd: std::env::temp_dir(),
        shell: "/bin/sh".into(),
        env: BTreeMap::new(),
        cols: 80,
        rows: 24,
        command: Some(command.into()),
    }
}

fn open(command: &str) -> Terminal {
    Terminal::open(spec(command)).expect("open the terminal")
}

/// Like `open`, for a command with `$!`: an interactive bash applies history expansion to
/// the `!` of a whole line before running any of it, so it is turned off by a line of its
/// own. A shell that does not know the option says so and goes on.
fn open_with_history_off(command: &str) -> Terminal {
    let mut spec = spec(command);
    let command = spec.command.take().expect("a command");
    let terminal = Terminal::open(spec).expect("open the terminal");
    for line in ["set +H 2>/dev/null", &command] {
        terminal
            .write(format!("{line}\r").into_bytes())
            .expect("type");
    }
    terminal
}

#[tokio::test]
async fn one_program_runs_with_its_arguments_as_they_are() {
    let program = Program {
        path: "/bin/sh".into(),
        args: ["-c", "printf '[%s]' \"$@\" \"$ACCOUNT\"; exit 3", "sh"]
            .into_iter()
            .chain(["a b", "$(touch hacked); é", ""])
            .map(Into::into)
            .collect(),
    };
    let mut spec = spec("echo never typed");
    let folder = tempfile::tempdir().expect("a folder");
    spec.cwd = folder.path().to_owned();
    spec.env.insert("ACCOUNT".into(), "x'; exit 9 #".into());
    let terminal = Terminal::run(spec, program).expect("run the program");
    let (text, code) = run_to_exit(&terminal).await;
    assert_eq!(code, 3);
    assert_eq!(text, "[a b][$(touch hacked); é][][x'; exit 9 #]");
    assert!(!folder.path().join("hacked").exists());

    let missing = Program {
        path: "/nonexistent/claude".into(),
        args: Vec::new(),
    };
    let error = Terminal::run(self::spec(""), missing).err();
    assert!(matches!(error, Some(TermError::Spawn(text)) if text.contains("/nonexistent/claude")));
}

/// Everything the terminal printed, read from a fresh attachment until the shell exits.
async fn run_to_exit(terminal: &Terminal) -> (String, i32) {
    let mut attachment = terminal.attach();
    let mut next = attachment.offset + attachment.retained.len() as u64;
    let mut text = attachment.retained.clone();
    let code = loop {
        if let Some(code) = attachment.exit_code {
            break code;
        }
        match timeout(WAIT, attachment.events.recv())
            .await
            .expect("no event in time")
        {
            Ok(TermEvent::Output { offset, data }) => {
                assert_eq!(
                    offset, next,
                    "output must continue where the last chunk ended"
                );
                next += data.len() as u64;
                text.extend_from_slice(&data);
            }
            Ok(TermEvent::Exited { code }) => break code,
            Err(err) => panic!("receiver failed: {err}"),
        }
    };
    (String::from_utf8_lossy(&text).into_owned(), code)
}

/// Reads until `needle` appears in the text received so far.
async fn wait_for(attachment: &mut Attachment, needle: &str) -> String {
    let mut text = String::from_utf8_lossy(&attachment.retained).into_owned();
    while !text.contains(needle) {
        match timeout(WAIT, attachment.events.recv()).await {
            Ok(Ok(TermEvent::Output { data, .. })) => {
                text.push_str(&String::from_utf8_lossy(&data))
            }
            other => panic!("waiting for {needle:?}, got {other:?}; text so far: {text:?}"),
        }
    }
    text
}

/// Finds `<marker><digits>>` in the text. The echoed command line holds `$!` instead of
/// digits, so only the real output matches.
fn find_pid(text: &str, marker: &str) -> Option<i32> {
    text.match_indices(marker).find_map(|(at, _)| {
        let rest = &text[at + marker.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let closed = rest[digits.len()..].starts_with('>');
        if closed { digits.parse().ok() } else { None }
    })
}

async fn wait_for_pid(attachment: &mut Attachment, marker: &str) -> i32 {
    let mut text = String::from_utf8_lossy(&attachment.retained).into_owned();
    loop {
        if let Some(pid) = find_pid(&text, marker) {
            return pid;
        }
        match timeout(WAIT, attachment.events.recv()).await {
            Ok(Ok(TermEvent::Output { data, .. })) => {
                text.push_str(&String::from_utf8_lossy(&data))
            }
            other => panic!("waiting for {marker}, got {other:?}; text so far: {text:?}"),
        }
    }
}

/// Whether the process runs. A zombie does not: nothing is left of it to stop.
fn is_running(pid: i32) -> bool {
    let output = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("run ps");
    let state = String::from_utf8_lossy(&output.stdout);
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

async fn assert_gone_within(pid: i32, limit: Duration) {
    let deadline = Instant::now() + limit;
    while is_running(pid) {
        assert!(Instant::now() < deadline, "process {pid} is still running");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn runs_the_command_and_reports_the_exit_code() {
    let (text, code) = run_to_exit(&open("echo hello-term; exit 7")).await;
    assert!(text.contains("hello-term"), "{text:?}");
    assert_eq!(code, 7);
}

#[tokio::test]
async fn sets_the_terminal_type_and_the_working_directory() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut spec = spec("echo \"[$TERM|$COLORTERM|$EXTRA|$(pwd)]\"; exit 0");
    spec.cwd = dir.path().to_path_buf();
    spec.env.insert("EXTRA".into(), "yes".into());
    spec.env.insert("TERM".into(), "dumb".into());
    let (text, _) = run_to_exit(&Terminal::open(spec).expect("open")).await;
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    assert!(
        text.contains(&format!(
            "[xterm-256color|truecolor|yes|{}]",
            real.display()
        )),
        "{text:?}"
    );
}

#[tokio::test]
async fn a_shell_killed_by_a_signal_reports_a_shell_style_code() {
    let (_, code) = run_to_exit(&open("kill -KILL $$")).await;
    assert_eq!(code, 137);
}

#[tokio::test]
async fn attaching_after_the_exit_reports_the_code_and_the_output() {
    let terminal = open("echo late-reader; exit 3");
    run_to_exit(&terminal).await;
    let attachment = terminal.attach();
    assert_eq!(attachment.exit_code, Some(3));
    assert_eq!(terminal.exit_code(), Some(3));
    assert!(String::from_utf8_lossy(&attachment.retained).contains("late-reader"));
}

#[tokio::test]
async fn open_reports_a_missing_shell_and_a_missing_folder() {
    let mut missing_shell = spec("true");
    missing_shell.shell = "/no/such/shell".into();
    match Terminal::open(missing_shell) {
        Err(TermError::Spawn(message)) => assert!(message.contains("/no/such/shell"), "{message}"),
        other => panic!("expected a spawn error, got {:?}", other.err()),
    }
    let mut missing_dir = spec("true");
    missing_dir.cwd = Path::new("/no/such/folder").to_path_buf();
    match Terminal::open(missing_dir) {
        Err(TermError::Spawn(message)) => assert!(message.contains("/no/such/folder"), "{message}"),
        other => panic!("expected a spawn error, got {:?}", other.err()),
    }
}

#[tokio::test]
async fn an_empty_shell_name_falls_back_to_a_working_shell() {
    let mut spec = spec("echo fallback-ok; exit 0");
    spec.shell = String::new();
    let (text, code) = run_to_exit(&Terminal::open(spec).expect("open")).await;
    assert!(text.contains("fallback-ok"));
    assert_eq!(code, 0);
}

#[tokio::test]
async fn input_reaches_the_shell_and_an_empty_write_is_fine() {
    let mut spec = spec("read line; echo got:$line; exit 0");
    spec.command = Some("read line; echo got:$line; exit 0".into());
    let terminal = Terminal::open(spec).expect("open");
    terminal.write(Vec::new()).expect("empty write");
    terminal.write(b"typed-text\r".to_vec()).expect("write");
    let (text, code) = run_to_exit(&terminal).await;
    assert!(text.contains("got:typed-text"), "{text:?}");
    assert_eq!(code, 0);
}

#[tokio::test]
async fn writes_and_resizes_fail_with_closed_after_the_exit() {
    let terminal = open("exit 0");
    run_to_exit(&terminal).await;
    assert!(matches!(
        terminal.write(b"x".to_vec()),
        Err(TermError::Closed)
    ));
    assert!(matches!(terminal.resize(80, 24), Err(TermError::Closed)));
}

#[tokio::test]
async fn resize_reaches_the_shell_and_sizes_are_clamped() {
    let terminal = Terminal::open(TermSpec {
        command: None,
        ..spec("")
    })
    .expect("open");
    let mut attachment = terminal.attach();
    terminal.resize(100, 30).expect("resize");
    terminal.write(b"stty size\r".to_vec()).expect("write");
    wait_for(&mut attachment, "30 100\r").await;
    terminal.resize(0, 0).expect("clamped resize");
    terminal.write(b"stty size\r".to_vec()).expect("write");
    wait_for(&mut attachment, "1 2\r").await;
    terminal.resize(60000, 60000).expect("clamped resize");
    terminal.write(b"stty size\r".to_vec()).expect("write");
    wait_for(&mut attachment, "1000 1000\r").await;
}

#[tokio::test]
async fn write_never_blocks_when_the_shell_does_not_read() {
    let terminal = open("sleep 300");
    let started = Instant::now();
    let chunk = vec![b'a'; 1024 * 1024];
    let mut accepted = 0usize;
    let mut refused = None;
    for _ in 0..16 {
        match terminal.write(chunk.clone()) {
            Ok(()) => accepted += chunk.len(),
            Err(err) => {
                refused = Some(err);
                break;
            }
        }
    }
    assert!(started.elapsed() < Duration::from_secs(2), "write blocked");
    assert!(
        accepted >= 1024 * 1024,
        "the first megabyte must be accepted"
    );
    match refused {
        Some(TermError::Io(err)) => assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock),
        other => panic!("a backlog this large must be refused, got {other:?}"),
    }
    terminal.close();
}

#[tokio::test]
async fn the_ring_keeps_only_the_most_recent_bytes_with_exact_offsets() {
    let total = RETAINED_BYTES + 777_777;
    let terminal = open(&format!(
        "head -c {total} /dev/zero | tr '\\0' 'a'; echo; echo END; exit 0"
    ));
    let (text, _) = run_to_exit(&terminal).await;
    let seen = text.len() as u64;
    let after = terminal.attach();
    assert!(after.retained.len() <= RETAINED_BYTES);
    assert!(after.offset > 0, "the start must have been evicted");
    assert_eq!(
        after.offset + after.retained.len() as u64,
        seen,
        "retained ends where output ended"
    );
    let tail = String::from_utf8_lossy(&after.retained);
    assert!(
        tail.contains("aaaa\r\nEND\r\n"),
        "the last lines must be present"
    );
}

/// A run of output a client received, from the offset it started at.
struct Segment {
    offset: usize,
    bytes: Vec<u8>,
}

/// Several clients attach at arbitrary moments to a terminal that prints fast, and attach
/// again whenever they lag. Every segment must equal the final stream at its offset (no gap,
/// no repeat), and the last one must reach the end.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attach_is_atomic_with_the_ring_under_concurrent_output() {
    let terminal = open("seq 1 120000; exit 0");
    let mut clients = Vec::new();
    for index in 0..12u64 {
        let terminal = terminal.clone();
        clients.push(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(index * 7)).await;
            collect_with_reattach(&terminal).await
        }));
    }
    let mut results = Vec::new();
    for client in clients {
        results.push(client.await.expect("client task"));
    }
    let truth = terminal.attach();
    assert_eq!(truth.offset, 0, "this output fits in the ring");
    let truth = truth.retained;
    assert!(
        truth.len() > 500_000,
        "the producer must have produced a lot"
    );
    for segments in &results {
        for segment in segments {
            let end = segment.offset + segment.bytes.len();
            assert_eq!(
                &truth[segment.offset..end],
                &segment.bytes[..],
                "segment at {}",
                segment.offset
            );
        }
        let last = segments.last().expect("at least one segment");
        assert_eq!(
            last.offset + last.bytes.len(),
            truth.len(),
            "client missed the tail"
        );
    }
    let reattached = results
        .iter()
        .map(|segments| segments.len() - 1)
        .sum::<usize>();
    println!(
        "{reattached} re-attachments across {} clients",
        results.len()
    );
}

/// Reads to the exit, asserting every chunk continues the previous one. A lagged receiver
/// starts a new segment from a fresh attachment.
async fn collect_with_reattach(terminal: &Terminal) -> Vec<Segment> {
    let mut segments = Vec::new();
    loop {
        let mut attachment = terminal.attach();
        let mut segment = Segment {
            offset: usize::try_from(attachment.offset).expect("offset fits"),
            bytes: attachment.retained.clone(),
        };
        let mut lagged = false;
        while attachment.exit_code.is_none() && !lagged {
            match timeout(WAIT, attachment.events.recv())
                .await
                .expect("no event in time")
            {
                Ok(TermEvent::Output { offset, data }) => {
                    assert_eq!(
                        offset,
                        (segment.offset + segment.bytes.len()) as u64,
                        "gap or repeat"
                    );
                    segment.bytes.extend_from_slice(&data);
                }
                Ok(TermEvent::Exited { .. }) | Err(RecvError::Closed) => break,
                Err(RecvError::Lagged(_)) => lagged = true,
            }
        }
        segments.push(segment);
        if !lagged {
            return segments;
        }
    }
}

#[tokio::test]
async fn a_lagged_receiver_recovers_by_attaching_again() {
    let terminal = open(
        "yes aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa | head -c 20000000; read x; echo AFTER-LAG; exit 0",
    );
    let mut slow = terminal.attach();
    // Let the output race far past the receiver's backlog without reading anything.
    // The shell then waits for input, so the output stops: wait for it to stand still,
    // or the second attachment would lag too on a slow machine.
    let started = Instant::now();
    let mut last = 0;
    loop {
        let so_far = terminal.attach();
        let total = so_far.offset + so_far.retained.len() as u64;
        if total > 10_000_000 && total == last {
            break;
        }
        last = total;
        assert!(started.elapsed() < WAIT, "the output never came");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let lagged = loop {
        match timeout(WAIT, slow.events.recv())
            .await
            .expect("event in time")
        {
            Err(RecvError::Lagged(missed)) => break missed,
            Ok(_) => {}
            Err(RecvError::Closed) => panic!("closed before lagging"),
        }
    };
    assert!(lagged > 0);

    let mut again = terminal.attach();
    let end = again.offset + again.retained.len() as u64;
    terminal.write(b"\r".to_vec()).expect("release the shell");
    let mut next = end;
    let mut tail = Vec::new();
    loop {
        match timeout(WAIT, again.events.recv())
            .await
            .expect("event in time")
        {
            Ok(TermEvent::Output { offset, data }) => {
                assert_eq!(offset, next, "the new attachment must continue exactly");
                next += data.len() as u64;
                tail.extend_from_slice(&data);
            }
            Ok(TermEvent::Exited { code }) => {
                assert_eq!(code, 0);
                break;
            }
            Err(err) => panic!("recovered receiver failed: {err}"),
        }
    }
    assert!(String::from_utf8_lossy(&tail).contains("AFTER-LAG"));
}

#[tokio::test]
async fn a_terminal_knows_the_programs_started_in_it() {
    let terminal = open_with_history_off("cd / && sleep 300 & echo \"PID<$!>\"");
    let mut attachment = terminal.attach();
    let pid = wait_for_pid(&mut attachment, "PID<").await;
    assert!(terminal.holds(pid.unsigned_abs()));
    assert!(!terminal.holds(std::process::id()));
    assert!(!terminal.holds(u32::MAX));
}

#[tokio::test]
async fn exit_is_reported_while_a_background_job_keeps_the_pty_open() {
    let terminal = open_with_history_off("sleep 300 & echo \"PID<$!>\"; exit 5");
    let started = Instant::now();
    let (text, code) = run_to_exit(&terminal).await;
    assert_eq!(code, 5);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "exit took {:?}",
        started.elapsed()
    );
    let pid = find_pid(&text, "PID<").expect("pid printed");
    assert!(is_running(pid), "the background job must outlive the shell");
    drop(terminal);
    if cfg!(target_os = "linux") {
        assert_gone_within(pid, Duration::from_secs(3)).await;
    } else {
        // Only /proc tells which program belongs to a session whose shell is gone.
        std::process::Command::new("kill")
            .arg(pid.to_string())
            .status()
            .expect("run kill");
    }
}

#[tokio::test]
async fn dropping_the_last_clone_kills_the_whole_process_group() {
    let terminal = open_with_history_off("sleep 300 & echo \"PID<$!>\"; sleep 300");
    let mut attachment = terminal.attach();
    let pid = wait_for_pid(&mut attachment, "PID<").await;
    let clone = terminal.clone();
    drop(terminal);
    assert!(is_running(pid), "a clone keeps the terminal alive");
    drop(clone);
    assert_gone_within(pid, Duration::from_secs(3)).await;
}

#[tokio::test]
async fn close_hangs_up_then_kills_what_ignores_the_hangup() {
    let terminal = open_with_history_off(
        "trap '' HUP; (trap '' HUP; sleep 300) & echo \"STUBBORN<$!>\"; while :; do sleep 1; done",
    );
    let mut attachment = terminal.attach();
    let pid = wait_for_pid(&mut attachment, "STUBBORN<").await;
    let started = Instant::now();
    terminal.close();
    terminal.close(); // a second close is harmless
    assert!(matches!(
        terminal.write(b"x".to_vec()),
        Err(TermError::Closed)
    ));
    assert!(is_running(pid), "the hang-up alone must not kill it");
    assert_gone_within(pid, Duration::from_secs(6)).await;
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(1800),
        "killed too early: {waited:?}"
    );
}

#[tokio::test]
async fn close_reports_the_exit_and_a_polite_shell_leaves_quickly() {
    let terminal = open("sleep 300");
    let mut attachment = terminal.attach();
    terminal.close();
    let started = Instant::now();
    loop {
        match timeout(WAIT, attachment.events.recv())
            .await
            .expect("event in time")
        {
            Ok(TermEvent::Exited { code }) => {
                assert_eq!(code, 129, "a hang-up death is 128 + SIGHUP");
                break;
            }
            Ok(_) => {}
            Err(err) => panic!("{err}"),
        }
    }
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(terminal.exit_code(), Some(129));
}

#[tokio::test]
async fn many_terminals_run_side_by_side_without_mixing_output() {
    let mut runs = Vec::new();
    for index in 0..8 {
        runs.push(tokio::spawn(async move {
            let terminal = open(&format!("echo id-{index}-end; exit {index}"));
            run_to_exit(&terminal).await
        }));
    }
    for (index, run) in runs.into_iter().enumerate() {
        let (text, code) = run.await.expect("task");
        assert!(text.contains(&format!("id-{index}-end")), "{text:?}");
        assert_eq!(code, i32::try_from(index).expect("small"));
        for other in (0..8).filter(|other| *other != index) {
            assert!(!text.contains(&format!("id-{other}-end")));
        }
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_program_in_front_is_named_until_it_ends() {
    let terminal = Terminal::open(TermSpec {
        command: None,
        ..spec("")
    })
    .expect("open the terminal");
    assert_eq!(terminal.foreground(), None, "the shell starts in front");
    let mut attachment = terminal.attach();
    // `exec` would replace the shell; a plain command keeps it as the parent.
    terminal.write(b"sleep 30\r".to_vec()).unwrap();
    let started = Instant::now();
    // Between its fork and its exec, the program still has the name of the shell.
    while terminal.foreground().as_deref() != Some("sleep") {
        assert!(started.elapsed() < WAIT, "sleep never came to the front");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    terminal.write(vec![3]).unwrap();
    terminal.write(b"echo back\r".to_vec()).unwrap();
    wait_for(&mut attachment, "back").await;
    let started = Instant::now();
    while terminal.foreground().is_some() {
        assert!(
            started.elapsed() < WAIT,
            "the shell never came back in front"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    terminal.close();
}
