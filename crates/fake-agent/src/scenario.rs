//! What the fake agent does, independent of any protocol.
//!
//! A protocol implements [`Stage`] and calls [`play`] with each prompt. Whole words
//! of the prompt choose scenarios, played in the order they appear. Without any, the
//! prompt is echoed.
//!
//! `RUSTYCREW_FAKE_SPEED` multiplies the speed: `10` streams ten times faster.

use crate::session;
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, OnceLock, PoisonError, mpsc},
    time::Duration,
};

/// Scenarios by keyword:
///
/// - `edit`: writes a file (one named in the prompt, else `notes.md`), asking first if the mode says so
/// - `run`: runs a command (the one between backticks, if any), asking first if the mode says so
/// - `ask`: asks two questions
/// - `plan`: proposes a plan and edits a file once approved
/// - `todo`: works through a task list
/// - `subagent`: delegates to a subagent
/// - `long`: streams for 20 seconds
/// - `endless`: streams numbered lines until a file called `enough` is in `$RUSTYCREW_FAKE_HOME`
/// - `rows`: answers with many short messages, as many as the first number of the prompt
/// - `markdown`: answers with every kind of Markdown
/// - `history`: lists the prompts of this conversation
/// - `status`: tells the model, effort and mode in use
/// - `background`: ends the turn, then starts one by itself
/// - `bgagent`: ends the turn while a subagent goes on, then tells what it found
/// - `bgresume`: the same with a subagent that was sent a message
/// - `devserver`: ends the turn and leaves a command running that never ends
/// - `compact`: compacts the conversation
/// - `fail`: ends with an error
/// - `limit`: ends because the usage limit is reached, for three hours
/// - `crash`: exits in the middle of the turn
/// - `hang`: never ends and ignores interrupts
/// - `stubborn`: the same, and stays when the client is gone
pub const KEYWORDS: [&str; 22] = [
    "edit",
    "run",
    "ask",
    "plan",
    "todo",
    "subagent",
    "long",
    "endless",
    "rows",
    "markdown",
    "history",
    "status",
    "background",
    "bgagent",
    "bgresume",
    "devserver",
    "compact",
    "fail",
    "limit",
    "crash",
    "hang",
    "stubborn",
];

/// How long `stubborn` outlives its client, so that nothing stays for ever.
const STUBBORN: Duration = Duration::from_secs(10 * 60);

/// Why a turn stops early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Interrupted,
    /// The client is gone.
    Closed,
}

pub type Step<T = ()> = Result<T, Stop>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Done,
    Failed(String),
    /// The account has nothing left to use for now.
    Limited(String),
    /// The process must exit at once.
    Crash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Answer,
    Thought,
}

/// What may happen without asking the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub edits: bool,
    pub commands: bool,
    /// Nothing may change until a plan is approved.
    pub planning: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tool {
    Write {
        /// Relative to the working folder.
        path: String,
        /// `None` when the file is new.
        old: Option<String>,
        new: String,
    },
    Run {
        command: String,
    },
    /// Lists files. Never needs permission.
    Find {
        pattern: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done { output: String, exit_code: i32 },
    Denied,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub header: &'static str,
    pub text: &'static str,
    /// Label and description.
    pub options: &'static [(&'static str, &'static str)],
    pub multiple: bool,
}

/// An answer to an approval or a plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Yes,
    /// With what the user said, if anything.
    No(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Pending,
    Active,
    Done,
}

/// One protocol's way of showing things and asking for them. Calls that take time
/// return [`Stop`] when the client interrupts or leaves.
pub trait Stage {
    fn cwd(&self) -> &Path;
    /// Read before every action: the user may change the mode during a turn.
    fn policy(&self) -> Policy;
    /// Model, effort and mode, in words.
    fn status(&self) -> String;
    fn history(&self) -> Vec<String>;

    /// Waits while handling messages from the client.
    fn pause(&mut self, time: Duration) -> Step;
    /// The next message the user sent since the turn started.
    fn steered(&mut self) -> Option<String>;

    /// A message is opened, written piece by piece, then closed.
    fn open(&mut self, channel: Channel) -> Step;
    fn write(&mut self, piece: &str) -> Step;
    fn close(&mut self) -> Step;

    /// Announces a tool call and returns its id.
    fn begin(&mut self, tool: &Tool) -> Step<String>;
    fn permit(&mut self, id: &str, tool: &Tool) -> Step<Verdict>;
    /// Output as it comes, for protocols that show it live.
    fn output(&mut self, _id: &str, _piece: &str) -> Step {
        Ok(())
    }
    fn finish(&mut self, id: &str, tool: &Tool, outcome: &Outcome) -> Step;

    /// The chosen labels per question, or `None` when dismissed.
    fn ask(&mut self, questions: &[Question]) -> Step<Option<Vec<String>>>;
    /// An approval may change [`Stage::policy`].
    fn propose(&mut self, plan: &str) -> Step<Verdict>;
    /// Whether the turn goes on once the user decided on a plan. Otherwise the plan ends it.
    fn waits_for_decision(&self) -> bool {
        true
    }
    fn todo(&mut self, steps: &[(&str, Progress)]) -> Step;

    /// What happens until [`Stage::leave`] belongs to a subagent.
    fn enter(&mut self, title: &str, prompt: &str) -> Step<String>;
    fn leave(&mut self, id: &str, report: &str) -> Step;

    /// Starts a turn by itself some time after this one.
    fn background(&mut self) -> Step {
        Ok(())
    }
    /// Leaves a subagent at work and reports on it later. With `resumed`, one that had
    /// finished and was sent a message.
    fn background_agent(&mut self, _resumed: bool) -> Step {
        Ok(())
    }
    /// Leaves a command running for as long as the process.
    fn server(&mut self) -> Step {
        Ok(())
    }
    fn compact(&mut self) -> Step {
        Ok(())
    }
}

/// `time` at the chosen speed.
pub fn scaled(time: Duration) -> Duration {
    static SPEED: OnceLock<f64> = OnceLock::new();
    let speed = SPEED.get_or_init(|| {
        let speed = std::env::var("RUSTYCREW_FAKE_SPEED").ok();
        speed
            .and_then(|speed| speed.parse().ok())
            .filter(|speed: &f64| speed.is_finite() && *speed > 0.0)
            .unwrap_or(1.0)
    });
    let time = time.div_f64(speed.max(0.001));
    if cfg!(windows) { owed(time) } else { time }
}

/// Windows sleeps 16 ms or not at all, so short pauses add up until they are worth one.
fn owed(time: Duration) -> Duration {
    static OWED: Mutex<Duration> = Mutex::new(Duration::ZERO);
    let mut owed = OWED.lock().unwrap_or_else(PoisonError::into_inner);
    *owed += time;
    if *owed < Duration::from_millis(16) {
        return Duration::ZERO;
    }
    std::mem::take(&mut *owed)
}

pub fn play(stage: &mut dyn Stage, prompt: &str) -> Step<End> {
    // What RustyCrew sends once a usage limit is over names the limit itself.
    let resumed = prompt.contains("Continue where you left off.");
    if resumed && session::home().join("still-limited").exists() {
        return Ok(End::Limited("You have reached your usage limit".to_owned()));
    }
    let scenes = if resumed { Vec::new() } else { scenes(prompt) };
    if scenes.is_empty() {
        say(stage, &format!("You said: {prompt}"))?;
    }
    for scene in scenes {
        let end = play_one(stage, scene, prompt)?;
        if end != End::Done {
            return Ok(end);
        }
    }
    acknowledge(stage)?;
    Ok(End::Done)
}

/// The keywords present in a prompt, in order, each once.
fn scenes(prompt: &str) -> Vec<&'static str> {
    let mut scenes = Vec::new();
    // A command to run is not a list of keywords.
    let outside_code = prompt.split('`').step_by(2);
    for word in outside_code.flat_map(|text| text.split(|c: char| !c.is_alphanumeric())) {
        let keyword = KEYWORDS
            .iter()
            .find(|keyword| keyword.eq_ignore_ascii_case(word));
        if let Some(keyword) = keyword.filter(|keyword| !scenes.contains(*keyword)) {
            scenes.push(*keyword);
        }
    }
    scenes
}

fn play_one(stage: &mut dyn Stage, scene: &str, prompt: &str) -> Step<End> {
    match scene {
        "edit" => edit(stage, prompt)?,
        "run" => run(stage, prompt)?,
        "ask" => ask(stage)?,
        "plan" => plan(stage, prompt)?,
        "todo" => todo(stage)?,
        "subagent" => subagent(stage)?,
        "long" => long(stage)?,
        "endless" => endless(stage)?,
        "rows" => rows(stage, prompt)?,
        "markdown" => say(stage, MARKDOWN)?,
        "history" => history(stage)?,
        "status" => {
            let status = stage.status();
            say(stage, &status)?;
        }
        "background" => {
            say(stage, "I started a task and will tell you when it is done.")?;
            stage.background()?;
        }
        "bgagent" => {
            say(stage, "An agent is looking into it.")?;
            stage.background_agent(false)?;
        }
        "bgresume" => {
            say(stage, "I asked the agent to look again.")?;
            stage.background_agent(true)?;
        }
        "devserver" => {
            say(stage, "The server is running.")?;
            stage.server()?;
        }
        "compact" => stage.compact()?,
        "fail" => {
            say(stage, "This will not go well.")?;
            return Ok(End::Failed("The fake agent was asked to fail".to_owned()));
        }
        "limit" => {
            return Ok(End::Limited("You have reached your usage limit".to_owned()));
        }
        "crash" => {
            say(stage, "Goodbye")?;
            return Ok(End::Crash);
        }
        "hang" => {
            wait_for_client_to_leave(stage);
            return Err(Stop::Closed);
        }
        "stubborn" => {
            say(stage, "I am not leaving.")?;
            wait_for_client_to_leave(stage);
            std::thread::sleep(STUBBORN);
            return Err(Stop::Closed);
        }
        _ => {}
    }
    Ok(End::Done)
}

fn wait_for_client_to_leave(stage: &mut dyn Stage) {
    while stage.pause(Duration::from_millis(100)) != Err(Stop::Closed) {}
}

fn say(stage: &mut dyn Stage, text: &str) -> Step {
    stream(stage, Channel::Answer, text)
}

fn think(stage: &mut dyn Stage, text: &str) -> Step {
    stream(stage, Channel::Thought, text)
}

fn stream(stage: &mut dyn Stage, channel: Channel, text: &str) -> Step {
    stage.open(channel)?;
    for piece in pieces(text) {
        stage.write(piece)?;
        stage.pause(scaled(Duration::from_millis(12)))?;
    }
    stage.close()
}

/// Cuts of about a dozen characters, wherever they fall.
fn pieces(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let end = rest.char_indices().nth(12).map_or(rest.len(), |(at, _)| at);
        let (piece, remaining) = rest.split_at(end);
        rest = remaining;
        (!piece.is_empty()).then_some(piece)
    })
}

/// Answers messages sent during the turn. Returns whether there were any.
fn acknowledge(stage: &mut dyn Stage) -> Step<bool> {
    let mut any = false;
    while let Some(text) = stage.steered() {
        any = true;
        say(stage, &format!("Noted: {text}"))?;
    }
    Ok(any)
}

fn edit(stage: &mut dyn Stage, prompt: &str) -> Step {
    if stage.policy().planning {
        return plan(stage, prompt);
    }
    let path = file_name(prompt).unwrap_or_else(|| "notes.md".to_owned());
    let full = stage.cwd().join(&path);
    let old = std::fs::read_to_string(&full).ok();
    let new = match &old {
        None => "# Notes\n\nÉcrit par the fake agent.\n".to_owned(),
        Some(old) => format!("{old}Line {} added.\n", old.lines().count() + 1),
    };
    let tool = Tool::Write {
        path: path.clone(),
        old,
        new: new.clone(),
    };
    think(stage, &format!("I need to change {path}."))?;
    let id = stage.begin(&tool)?;
    if !stage.policy().edits
        && let Verdict::No(feedback) = stage.permit(&id, &tool)?
    {
        stage.finish(&id, &tool, &Outcome::Denied)?;
        return declined(stage, &format!("I left {path} alone."), &feedback);
    }
    let parent = full.parent().map_or(Ok(()), std::fs::create_dir_all);
    let (output, exit_code) = match parent.and_then(|()| std::fs::write(&full, new)) {
        Ok(()) => (format!("Wrote {path}"), 0),
        Err(error) => (format!("Could not write {path}: {error}"), 1),
    };
    say_after(stage, &id, &tool, output, exit_code)
}

fn say_after(stage: &mut dyn Stage, id: &str, tool: &Tool, output: String, exit_code: i32) -> Step {
    let summary = if exit_code == 0 {
        "Done."
    } else {
        "That did not work."
    };
    stage.finish(id, tool, &Outcome::Done { output, exit_code })?;
    say(stage, summary)
}

fn declined(stage: &mut dyn Stage, text: &str, feedback: &str) -> Step {
    if feedback.is_empty() {
        say(stage, text)
    } else {
        say(stage, &format!("{text} You said: {feedback}"))
    }
}

/// The first word that looks like a relative file path.
fn file_name(prompt: &str) -> Option<String> {
    prompt
        .split_whitespace()
        .map(|word| {
            word.trim_start_matches(|c| "`'\"(".contains(c))
                .trim_end_matches(|c| "`'\",;:).".contains(c))
        })
        .find(|word| {
            let extension = word.rsplit_once('.').map(|(name, extension)| {
                !name.is_empty()
                    && !extension.is_empty()
                    && extension.chars().all(char::is_alphanumeric)
            });
            extension == Some(true) && !word.starts_with('/') && !word.contains("..")
        })
        .map(str::to_owned)
}

fn run(stage: &mut dyn Stage, prompt: &str) -> Step {
    let command = prompt
        .split('`')
        .nth(1)
        .filter(|command| !command.trim().is_empty())
        .unwrap_or("for n in 1 2 3; do echo \"step $n of 3\"; sleep 0.1; done");
    let tool = Tool::Run {
        command: command.to_owned(),
    };
    let id = stage.begin(&tool)?;
    if !stage.policy().commands
        && let Verdict::No(feedback) = stage.permit(&id, &tool)?
    {
        stage.finish(&id, &tool, &Outcome::Denied)?;
        return declined(stage, "I did not run it.", &feedback);
    }
    let (output, exit_code) = execute(stage, &id, command)?;
    say_after(stage, &id, &tool, output, exit_code)
}

/// `sh`, which is the one of Git on Windows: those who run this have Git.
fn shell() -> PathBuf {
    let bash = rustycrew_platform::program::git_bash();
    bash.map_or_else(|| "sh".into(), |bash| bash.with_file_name("sh.exe"))
}

/// Runs a command while listening to the client. Stops it when the turn stops.
fn execute(stage: &mut dyn Stage, id: &str, command: &str) -> Step<(String, i32)> {
    let child = Command::new(shell())
        .args(["-c", &format!("exec 2>&1; {command}")])
        .current_dir(stage.cwd())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return Ok((format!("Could not start a shell: {error}"), 127)),
    };
    let output = follow(stage, id, &mut child);
    if output.is_err() {
        // It may have ended meanwhile.
        let _ = child.kill();
    }
    let code = child.wait().ok().and_then(|status| status.code());
    Ok((output?, code.unwrap_or(1)))
}

fn follow(stage: &mut dyn Stage, id: &str, child: &mut Child) -> Step<String> {
    let (tx, rx) = mpsc::channel();
    if let Some(mut stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(read @ 1..) = stdout.read(&mut chunk) {
                if tx.send(chunk[..read].to_vec()).is_err() {
                    return;
                }
            }
        });
    }
    let mut output = Vec::new();
    let mut shown = 0;
    loop {
        let chunk = rx.try_recv();
        match chunk {
            Ok(chunk) => {
                output.extend(chunk);
                // Hold back a character whose last bytes have not arrived.
                let whole = whole_characters(&output[shown..]);
                let piece = String::from_utf8_lossy(&output[shown..shown + whole]).into_owned();
                shown += whole;
                stage.output(id, &piece)?;
            }
            Err(mpsc::TryRecvError::Empty) => stage.pause(Duration::from_millis(10))?,
            Err(mpsc::TryRecvError::Disconnected) => break,
        }
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}

fn whole_characters(bytes: &[u8]) -> usize {
    match std::str::from_utf8(bytes) {
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        _ => bytes.len(),
    }
}

fn ask(stage: &mut dyn Stage) -> Step {
    let questions = [
        Question {
            header: "Database",
            text: "Which database should the project use?",
            options: &[
                ("SQLite", "One file, nothing to install"),
                ("PostgreSQL", "A server, for several machines"),
            ],
            multiple: false,
        },
        Question {
            header: "Checks",
            text: "Which checks should run on every commit?",
            options: &[
                ("Formatting", "Fast"),
                ("Lints", "Catches common mistakes"),
                ("Tests", "Slower, and worth it"),
            ],
            multiple: true,
        },
    ];
    let text = match stage.ask(&questions)? {
        None => "You did not answer, so I changed nothing.".to_owned(),
        Some(answers) => {
            let lines = questions
                .iter()
                .zip(answers)
                .map(|(question, answer)| format!("- {}: {answer}\n", question.header));
            format!("You chose:\n\n{}", lines.collect::<String>())
        }
    };
    say(stage, &text)
}

fn plan(stage: &mut dyn Stage, prompt: &str) -> Step {
    think(stage, "This deserves a plan.")?;
    let verdict = stage.propose(PLAN)?;
    if !stage.waits_for_decision() {
        return Ok(());
    }
    match verdict {
        Verdict::Yes if stage.policy().planning => say(
            stage,
            "The plan is approved, but I may still not change files.",
        ),
        Verdict::Yes => {
            say(stage, "The plan is approved. Starting.")?;
            edit(stage, prompt)
        }
        Verdict::No(feedback) => declined(stage, "I will rework the plan.", &feedback),
    }
}

fn todo(stage: &mut dyn Stage) -> Step {
    let names = ["Read the code", "Change it", "Run the tests"];
    for current in 0..=names.len() {
        let steps: Vec<(&str, Progress)> = names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let progress = match index.cmp(&current) {
                    std::cmp::Ordering::Less => Progress::Done,
                    std::cmp::Ordering::Equal => Progress::Active,
                    std::cmp::Ordering::Greater => Progress::Pending,
                };
                (*name, progress)
            })
            .collect();
        stage.todo(&steps)?;
        stage.pause(scaled(Duration::from_millis(400)))?;
    }
    say(stage, "Every task is done.")
}

fn subagent(stage: &mut dyn Stage) -> Step {
    let id = stage.enter("Explore the project", "List the files and describe them.")?;
    say(stage, "Looking around.")?;
    let tool = Tool::Find {
        pattern: "*".to_owned(),
    };
    let find = stage.begin(&tool)?;
    let files = list(stage.cwd());
    let count = files.len();
    stage.finish(
        &find,
        &tool,
        &Outcome::Done {
            output: files.join("\n"),
            exit_code: 0,
        },
    )?;
    stage.pause(scaled(Duration::from_millis(200)))?;
    stage.leave(&id, &format!("The folder has {count} entries."))?;
    say(stage, "The subagent is back.")
}

fn list(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn long(stage: &mut dyn Stage) -> Step {
    const LINES: u32 = 100;
    stage.open(Channel::Answer)?;
    for line in 1..=LINES {
        stage.write(&format!("Line {line} of {LINES}.\n"))?;
        stage.pause(scaled(Duration::from_millis(200)))?;
        if let Some(text) = stage.steered() {
            stage.close()?;
            say(stage, &format!("Noted: {text}"))?;
            stage.open(Channel::Answer)?;
        }
    }
    stage.close()
}

/// For tests that act in the middle of an answer: it ends when they say so.
fn endless(stage: &mut dyn Stage) -> Step {
    let enough = session::home().join("enough");
    stage.open(Channel::Answer)?;
    let mut line = 0_u32;
    while !enough.exists() {
        line += 1;
        stage.write(&format!("Line {line} é漢🦀.\n"))?;
        stage.pause(Duration::from_millis(10))?;
        if let Some(text) = stage.steered() {
            stage.close()?;
            say(stage, &format!("Noted: {text}"))?;
            stage.open(Channel::Answer)?;
        }
    }
    stage.write(&format!("Stopped after {line} lines."))?;
    stage.close()
}

fn rows(stage: &mut dyn Stage, prompt: &str) -> Step {
    let words = prompt.split(|c: char| !c.is_ascii_digit());
    let count = words.filter_map(|word| word.parse().ok()).next();
    for row in 1..=count.unwrap_or(100_u32) {
        stage.open(Channel::Answer)?;
        stage.write(&format!("Row {row}"))?;
        stage.close()?;
        stage.pause(Duration::ZERO)?;
    }
    Ok(())
}

fn history(stage: &mut dyn Stage) -> Step {
    let prompts = stage.history();
    let lines = prompts
        .iter()
        .enumerate()
        .map(|(index, prompt)| format!("{}. {prompt}\n", index + 1));
    let text = format!("Prompts so far:\n\n{}", lines.collect::<String>());
    say(stage, &text)
}

const PLAN: &str = "\
# Add notes

1. Write a notes file in the project folder.
2. Read it back.

## Risks

None: nothing else changes.
";

const MARKDOWN: &str = r#"# Heading one

A paragraph with **bold**, *italic*, ~~struck~~, `inline code`, a [link](https://example.com)
and a file: src/main.rs:12. Accents and symbols: é, ñ, 漢字, 🦀.

## A table

| Crate  | Purpose             | Lines |
|:-------|:-------------------:|------:|
| proto  | the wire contract   |   900 |
| store  | SQLite              | 1 200 |
| agents | `claude`, `codex`   | 3 400 |

## Lists

1. First
   - nested once
     - nested twice
   - with `code`
2. Second

- [x] done
- [ ] to do

> A quote
> on two lines.

### Code

```rust
fn main() {
    let name = "crew"; // a comment
    println!("Hello, {name}!");
}
```

```typescript
export const add = (a: number, b: number): number => a + b;
```

```python
def fib(n: int) -> int:
    return n if n < 2 else fib(n - 1) + fib(n - 2)
```

```sh
cargo test -p rustycrew-agents | tail -n 5
```

```json
{ "name": "rustycrew", "stars": 0, "tags": ["rust", "agents"] }
```

```diff
-old line
+new line
```

---

The end.
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_are_whole_words() {
        assert!(scenes("").is_empty());
        assert!(scenes("The editor is running").is_empty());
        assert_eq!(scenes("Edit it, then run. EDIT"), ["edit", "run"]);
        assert_eq!(scenes("run `echo fail; crash`"), ["run"]);
    }

    #[test]
    fn file_names() {
        assert_eq!(file_name("edit src/a.rs, please"), Some("src/a.rs".into()));
        assert_eq!(file_name("edit `é.md`."), Some("é.md".into()));
        assert_eq!(file_name("(edit \"a.b\"),"), Some("a.b".into()));
        assert_eq!(file_name("edit .env"), None);
        for prompt in [
            "edit",
            "edit.",
            "edit /etc/a.conf",
            "edit ../a.rs",
            "see 1.",
        ] {
            assert_eq!(file_name(prompt), None, "{prompt}");
        }
    }

    #[test]
    fn pieces_keep_characters_whole() {
        let text = "é".repeat(25);
        let cut: Vec<&str> = pieces(&text).collect();
        assert_eq!(cut.len(), 3);
        assert_eq!(cut.concat(), text);
        assert_eq!(pieces("").count(), 0);
    }

    #[test]
    fn split_characters_are_held_back() {
        assert_eq!(whole_characters("aé".as_bytes()), 3);
        assert_eq!(whole_characters(&"aé".as_bytes()[..2]), 1);
        assert_eq!(
            whole_characters(b"a\xff"),
            2,
            "never completes, so not held"
        );
        assert_eq!(whole_characters(b""), 0);
    }
}
