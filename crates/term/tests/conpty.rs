//! Real shells in real Windows consoles: the promises of `pty.rs`, where a console draws a
//! screen again instead of passing every byte on.
#![cfg(windows)]

use rustycrew_platform::{path, program};
use rustycrew_term::{Attachment, RETAINED_BYTES, TermError, TermEvent, TermSpec, Terminal};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use tokio::time::timeout;

/// PowerShell takes many seconds to start on a busy machine.
const WAIT: Duration = Duration::from_secs(60);

fn spec(shell: &str, command: &str) -> TermSpec {
    TermSpec {
        cwd: std::env::temp_dir(),
        shell: shell.into(),
        env: BTreeMap::new(),
        cols: 120,
        rows: 30,
        command: (!command.is_empty()).then(|| command.into()),
    }
}

fn open(command: &str) -> Terminal {
    Terminal::open(spec("cmd", command)).expect("open the terminal")
}

/// What was written, without the sequences that place and colour it.
fn plain(bytes: &[u8]) -> String {
    let text = String::from_utf8(bytes.to_vec()).expect("a console writes UTF-8");
    let mut plain = String::new();
    let mut rest = text.chars().peekable();
    while let Some(next) = rest.next() {
        if next != '\u{1b}' {
            plain.push(next);
            continue;
        }
        match rest.next() {
            Some('[') => while rest.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
            // A title, which may hold a path: a backslash alone does not end it.
            Some(']') => {
                let mut last = ' ';
                while let Some(c) = rest.next()
                    && c != '\u{7}'
                    && (last, c) != ('\u{1b}', '\\')
                {
                    last = c;
                }
            }
            _ => {}
        }
    }
    plain
}

struct Reader {
    attachment: Attachment,
    bytes: Vec<u8>,
    next: u64,
}

impl Reader {
    fn new(terminal: &Terminal) -> Self {
        let attachment = terminal.attach();
        Self {
            bytes: attachment.retained.clone(),
            next: attachment.offset + attachment.retained.len() as u64,
            attachment,
        }
    }

    /// The exit code once there is one, `None` after more output.
    async fn read(&mut self) -> Option<i32> {
        if self.attachment.exit_code.is_some() {
            return self.attachment.exit_code;
        }
        let event = timeout(WAIT, self.attachment.events.recv()).await;
        let event = event.unwrap_or_else(|_| panic!("nothing more after {:?}", self.text()));
        match event.expect("an event") {
            TermEvent::Output { offset, data } => {
                assert_eq!(offset, self.next, "output continues where it ended");
                self.next += data.len() as u64;
                self.bytes.extend_from_slice(&data);
                None
            }
            TermEvent::Exited { code } => Some(code),
        }
    }

    fn text(&self) -> String {
        plain(&self.bytes)
    }

    async fn wait_for(&mut self, needle: &str) {
        while !self.text().contains(needle) {
            if let Some(code) = self.read().await {
                panic!("ended with {code} before {needle:?}: {:?}", self.text());
            }
        }
    }

    async fn until_exit(mut self) -> (String, i32) {
        loop {
            if let Some(code) = self.read().await {
                return (self.text(), code);
            }
        }
    }
}

async fn run_to_exit(terminal: &Terminal) -> (String, i32) {
    Reader::new(terminal).until_exit().await
}

/// How many programs run whose command line holds `mark`.
fn running(mark: &str) -> usize {
    let script = format!(
        "@(Get-CimInstance Win32_Process | Where-Object {{ $_.Name -eq 'PING.EXE' -and $_.CommandLine -like '*{mark}*' }}).Count"
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .expect("run PowerShell");
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .expect("a count")
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < WAIT, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn runs_the_command_and_reports_the_exit_code() {
    let terminal = open("echo hello-é-term& exit 7");
    let (text, code) = run_to_exit(&terminal).await;
    // Once as it was typed, once as it was printed.
    assert_eq!(text.matches("hello-é-term").count(), 2, "{text:?}");
    assert_eq!(code, 7);
    assert_eq!(terminal.exit_code(), Some(7));
    let late = terminal.attach();
    assert_eq!(late.exit_code, Some(7));
    assert!(plain(&late.retained).contains("hello-é-term"));
    assert!(matches!(
        terminal.write(b"x".to_vec()),
        Err(TermError::Closed)
    ));
    assert!(matches!(terminal.resize(80, 24), Err(TermError::Closed)));
}

#[tokio::test]
async fn nothing_waits_for_an_answer_of_the_browser() {
    let terminal = open("exit 0");
    run_to_exit(&terminal).await;
    let output = terminal.attach().retained;
    let asks = |question: &[u8]| output.windows(question.len()).any(|part| part == question);
    println!("{:?}", String::from_utf8_lossy(&output));
    assert!(!asks(b"\x1b[6n"), "the place of the cursor");
}

#[tokio::test]
async fn sets_the_terminal_type_and_the_working_directory() {
    let dir = tempfile::tempdir().expect("temp dir");
    let folder = path::canonicalize(dir.path())
        .expect("canonical")
        .join("a é b");
    std::fs::create_dir(&folder).unwrap();
    let mut spec = spec("cmd", "echo [%TERM%,%COLORTERM%,%EXTRA%]& cd & exit 0");
    spec.cwd = folder.clone();
    spec.env.insert("EXTRA".into(), "yes".into());
    spec.env.insert("TERM".into(), "dumb".into());
    let (text, _) = run_to_exit(&Terminal::open(spec).expect("open")).await;
    assert!(text.contains("[xterm-256color,truecolor,yes]"), "{text:?}");
    assert!(text.contains(folder.to_str().unwrap()), "{text:?}");
}

#[tokio::test]
async fn open_reports_a_missing_shell_and_a_missing_folder() {
    let mut missing_dir = spec("cmd", "");
    missing_dir.cwd = Path::new(r"C:\no\such\folder").to_path_buf();
    for (spec, name) in [
        (spec(r"C:\no\such\shell.exe", ""), "shell.exe"),
        (missing_dir, r"C:\no\such\folder"),
    ] {
        match Terminal::open(spec) {
            Err(TermError::Spawn(message)) => assert!(message.contains(name), "{message}"),
            other => panic!("expected a spawn error, got {:?}", other.err()),
        }
    }
}

#[tokio::test]
async fn every_shell_starts_and_takes_text() {
    let has = |name: &str| program::find(OsStr::new(name), &program::search_path()).is_some();
    let mut shells = vec![("cmd", "echo typed-%OS%& exit 3")];
    if has("powershell") {
        shells.push(("", "Write-Output \"typed-$env:OS\"; exit 3"));
        shells.push(("powershell", "Write-Output \"typed-$env:OS\"; exit 3"));
    }
    if program::git_bash().is_some() {
        shells.push(("git-bash", "echo \"typed-$OS\"; exit 3"));
    }
    for (shell, command) in shells {
        let terminal = Terminal::open(spec(shell, command)).expect("open");
        let (text, code) = run_to_exit(&terminal).await;
        assert!(text.contains("typed-Windows_NT"), "{shell}: {text:?}");
        assert_eq!(code, 3, "{shell}");
    }
}

#[tokio::test]
async fn input_reaches_the_shell_and_an_empty_write_is_fine() {
    let terminal = open("set /p line=ask: & call echo got:%^line%& exit 0");
    let mut reader = Reader::new(&terminal);
    reader.wait_for("ask:").await;
    terminal.write(Vec::new()).expect("empty write");
    terminal
        .write("typed-é\r".as_bytes().to_vec())
        .expect("write");
    let (text, code) = reader.until_exit().await;
    assert!(text.contains("got:typed-é"), "{text:?}");
    assert_eq!(code, 0);
}

#[tokio::test]
async fn resize_reaches_the_shell_and_sizes_are_clamped() {
    let terminal = open("");
    let mut reader = Reader::new(&terminal);
    reader.wait_for(">").await;
    terminal.resize(100, 30).expect("resize");
    terminal.write(b"mode con\r".to_vec()).expect("write");
    reader.wait_for("100").await;
    terminal.resize(0, 0).expect("clamped resize");
    terminal.resize(60_000, 60_000).expect("clamped resize");
    terminal.resize(80, 24).expect("resize");
    terminal.write(b"exit 6\r".to_vec()).expect("write");
    assert_eq!(reader.until_exit().await.1, 6);
}

#[tokio::test]
async fn write_never_blocks_when_the_shell_does_not_read() {
    let terminal = open("ping -n 300 127.0.0.1 >NUL");
    let started = Instant::now();
    let chunk = vec![b'a'; 1024 * 1024];
    let refused = (0..64).find_map(|_| terminal.write(chunk.clone()).err());
    assert!(started.elapsed() < Duration::from_secs(2), "write blocked");
    // A console keeps what is typed ahead, so it may also have taken everything.
    if let Some(error) = refused {
        assert!(
            matches!(&error, TermError::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock),
            "{error}"
        );
    }
    terminal.close();
}

#[tokio::test]
async fn the_ring_keeps_only_the_most_recent_bytes() {
    let line = "x".repeat(100);
    let terminal = open(&format!(
        "(for /L %i in (1,1,40000) do @echo %i{line})& echo END& exit 0"
    ));
    let mut attachment = terminal.attach();
    // Falling behind is allowed here: only the end matters.
    while terminal.exit_code().is_none() {
        let _ = timeout(WAIT, attachment.events.recv())
            .await
            .expect("goes on");
    }
    let after = terminal.attach();
    assert!(after.retained.len() <= RETAINED_BYTES);
    assert!(after.offset > 0, "the start must have been evicted");
    let tail = &after.retained[after.retained.len() - 2_000..];
    assert!(String::from_utf8_lossy(tail).contains("END"));
}

#[tokio::test]
async fn exit_is_reported_while_a_background_job_goes_on_and_dropping_ends_it() {
    let terminal = open("start /b ping -n 301 127.0.0.1 >NUL& exit 5");
    let (_, code) = run_to_exit(&terminal).await;
    assert_eq!(code, 5);
    assert!(!terminal.is_over(), "the background job outlives the shell");
    assert_eq!(running("-n 301 "), 1);
    drop(terminal);
    until("the job is still running", || running("-n 301 ") == 0).await;
}

#[tokio::test]
async fn dropping_the_last_clone_kills_everything_below_the_shell() {
    let terminal = open("cmd /c cmd /c ping -n 302 127.0.0.1");
    until("ping never came to the front", || {
        terminal
            .foreground()
            .is_some_and(|name| name.eq_ignore_ascii_case("ping"))
    })
    .await;
    let clone = terminal.clone();
    drop(terminal);
    assert_eq!(running("-n 302 "), 1, "a clone keeps the terminal alive");
    drop(clone);
    until("it is still running", || running("-n 302 ") == 0).await;
}

#[tokio::test]
async fn close_ends_the_shell_and_what_runs_in_it() {
    let terminal = open("ping -n 303 127.0.0.1");
    let mut reader = Reader::new(&terminal);
    reader.wait_for("127.0.0.1:").await;
    let started = Instant::now();
    terminal.close();
    terminal.close(); // a second close is harmless
    assert!(matches!(
        terminal.write(b"x".to_vec()),
        Err(TermError::Closed)
    ));
    assert!(matches!(terminal.resize(80, 24), Err(TermError::Closed)));
    let (_, code) = reader.until_exit().await;
    assert_ne!(code, 0);
    until("something is left", || terminal.is_over()).await;
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn ctrl_c_stops_the_program_in_front_and_not_the_shell() {
    let terminal = open("");
    let mut reader = Reader::new(&terminal);
    reader.wait_for(">").await;
    assert_eq!(terminal.foreground(), None, "the shell starts in front");
    terminal.write(b"ping -n 304 127.0.0.1\r".to_vec()).unwrap();
    until("ping never came to the front", || {
        terminal
            .foreground()
            .is_some_and(|name| name.eq_ignore_ascii_case("ping"))
    })
    .await;
    reader.wait_for("127.0.0.1:").await;
    terminal.write(vec![3]).unwrap();
    until("the shell never came back in front", || {
        terminal.foreground().is_none()
    })
    .await;
    terminal.write(b"exit 9\r".to_vec()).unwrap();
    assert_eq!(reader.until_exit().await.1, 9);
}

#[tokio::test]
async fn many_terminals_run_side_by_side_without_mixing_output() {
    let mut runs = Vec::new();
    for index in 0..8 {
        runs.push(tokio::spawn(async move {
            let terminal = open(&format!("echo id-{index}-end& exit {index}"));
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
