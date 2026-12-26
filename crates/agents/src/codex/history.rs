//! Codex's own transcripts: one file of JSON lines per conversation, in folders by date.
//!
//! Calls and their results are put into the form that a running Codex reports them in, so that
//! they look the same.

use super::{
    items::{self, Shape},
    patch::Root,
};
use crate::history::{
    self, Glance, History, Lines, Place, SessionFile, Story, Tally, date, without_block,
};
use memchr::memmem;
use rustycrew_proto::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead},
    path::{Path, PathBuf},
};

const END_BYTES: u64 = 64 * 1024;
/// The first line alone holds all instructions.
const MOST_END_BYTES: u64 = 2 * 1024 * 1024;
const MAX_NAMES_BYTES: u64 = 4 * 1024 * 1024;
const UNTITLED: &str = "Untitled session";
const UUID_LENGTH: usize = 36;

/// Written around what the user did not type.
const NOISE: [&str; 8] = [
    "recommended_plugins",
    "environment_context",
    "user_instructions",
    "INSTRUCTIONS",
    "in-app-browser-context",
    "external_codex_apps_open_page",
    "image",
    "user_action",
];

/// `rollout-<date>-<id>`.
pub(crate) fn id_of(stem: &str) -> Option<&str> {
    let at = stem.len().checked_sub(UUID_LENGTH)?;
    let id = stem.get(at..)?;
    (stem.starts_with("rollout-") && history::is_uuid(id)).then_some(id)
}

/// The names the user gave, the last one of each conversation.
pub(crate) fn names(root: &Path) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let Ok(mut lines) = Lines::tail(&root.join("session_index.jsonl"), MAX_NAMES_BYTES) else {
        return names;
    };
    while let Ok(Some(record)) = lines.record(|_| true) {
        let name = record["thread_name"].as_str().and_then(history::title);
        if let (Some(id), Some(name)) = (record["id"].as_str(), name) {
            names.insert(id.to_owned(), name);
        }
    }
    names
}

/// What the user wrote, without what Codex and its apps add.
fn said(text: &str) -> Option<&str> {
    let mut text = text.trim();
    loop {
        if let Some(rest) = NOISE.iter().find_map(|name| without_block(text, name)) {
            text = rest;
        } else if text.starts_with("# AGENTS.md instructions") {
            // Its block follows on the next lines.
            text = text.split_once('\n').map_or("", |(_, rest)| rest.trim());
        } else if let Some(rest) = text.strip_prefix("## My request for Codex:") {
            text = rest.trim_start();
        } else {
            return (!text.is_empty()).then_some(text);
        }
    }
}

fn title(text: &str) -> Option<String> {
    history::title(text).filter(|_| !text.starts_with("<user_shell_command>"))
}

/// One line of the file, as far as the conversation is concerned.
enum Record<'a> {
    User(String),
    Assistant(String),
    /// Any other step of the agent.
    Step(&'a str, &'a Value),
    Compacted,
    Stopped,
}

impl<'a> Record<'a> {
    fn of(record: &'a Value) -> Option<Self> {
        let payload = &record["payload"];
        let kind = payload["type"].as_str().unwrap_or_default();
        match (record["type"].as_str()?, kind) {
            ("compacted", _) => Some(Self::Compacted),
            ("event_msg", "turn_aborted") => Some(Self::Stopped),
            ("event_msg", "user_message") => {
                Some(Self::User(said(payload["message"].as_str()?)?.to_owned()))
            }
            ("response_item", "message") => {
                let text = text_of(&payload["content"]);
                match payload["role"].as_str()? {
                    "user" => Some(Self::User(said(&text)?.to_owned())),
                    "assistant" if !text.trim().is_empty() => Some(Self::Assistant(text)),
                    _ => None,
                }
            }
            ("response_item", kind) => Some(Self::Step(kind, payload)),
            _ => None,
        }
    }
}

fn text_of(content: &Value) -> String {
    let blocks = content.as_array().into_iter().flatten();
    let texts = blocks.filter_map(|block| block["text"].as_str());
    texts.collect::<Vec<_>>().join("\n")
}

/// Messages of the user are written twice, one after the other.
#[derive(Default)]
struct Twice(Option<String>);

impl Twice {
    fn is_new(&mut self, text: &str) -> bool {
        if self.0.as_deref() == Some(text) {
            self.0 = None;
            return false;
        }
        self.0 = Some(text.to_owned());
        true
    }
}

#[derive(Default)]
struct Look {
    meta: Value,
    model: Option<String>,
    first: Option<Millis>,
    last: Option<Millis>,
    said: Option<String>,
    is_conversation: bool,
}

impl Look {
    fn note_all<R: BufRead>(&mut self, lines: &mut Lines<R>) -> io::Result<()> {
        while let Some(record) = lines.record(|_| true)? {
            let payload = &record["payload"];
            match record["type"].as_str() {
                // A fork repeats the one it comes from.
                Some("session_meta") if self.meta.is_null() => self.meta = payload.clone(),
                Some("turn_context") => {
                    self.model = payload["model"].as_str().map(str::to_owned);
                }
                _ => {}
            }
            let Some(entry) = Record::of(&record) else {
                continue;
            };
            let at = date(&record);
            self.first = self.first.or(at);
            self.last = self.last.max(at);
            if let Record::User(text) = entry {
                self.is_conversation = true;
                self.said = self.said.take().or_else(|| title(&text));
            }
        }
        Ok(())
    }
}

pub(crate) fn glance(file: &SessionFile) -> io::Result<Option<Glance>> {
    let mut look;
    let mut limit = END_BYTES;
    let whole = loop {
        let (mut lines, whole) = Lines::head(&file.path, limit)?;
        look = Look::default();
        look.note_all(&mut lines)?;
        if whole || look.said.is_some() || limit >= MOST_END_BYTES {
            break whole;
        }
        limit = (limit * 4).min(MOST_END_BYTES);
    };
    if !whole {
        look.note_all(&mut Lines::tail(&file.path, END_BYTES)?)?;
    }
    let folder = look.meta["cwd"].as_str().map(PathBuf::from);
    // Those of subagents belong to the conversation that started them.
    let is_subagent = look.meta["source"]["subagent"] != Value::Null;
    let Some(folder) =
        folder.filter(|folder| folder.is_absolute() && look.is_conversation && !is_subagent)
    else {
        return Ok(None);
    };
    let last_active = look.last.unwrap_or(file.modified);
    let branch = look.meta["git"]["branch"].as_str();
    Ok(Some(Glance {
        folder,
        title: look.said.unwrap_or_else(|| UNTITLED.to_owned()),
        branch: branch.filter(|name| !name.is_empty()).map(str::to_owned),
        model: look.model,
        started_at: look.first.unwrap_or(last_active).min(last_active),
        last_active,
    }))
}

pub(crate) fn count(path: &Path, tally: Tally) -> io::Result<Tally> {
    // Quotes inside a text are escaped, so neither can come from one.
    let message = memmem::Finder::new(br#""type":"message""#);
    let event = memmem::Finder::new(br#""type":"user_message""#);
    let mut lines = Lines::open(path, tally.bytes)?;
    let mut messages = tally.messages;
    let mut twice = Twice::default();
    let may_say = |line: &[u8]| message.find(line).is_some() || event.find(line).is_some();
    while let Some(record) = lines.record(may_say)? {
        let is_new = match Record::of(&record) {
            Some(Record::User(text)) => twice.is_new(&text),
            Some(Record::Assistant(_)) => true,
            _ => false,
        };
        messages = messages.saturating_add(is_new.into());
    }
    let bytes = lines.read();
    Ok(Tally { messages, bytes })
}

struct Reader<'a> {
    story: Story<'a>,
    root: Root,
    twice: Twice,
    /// Calls without a result: their row and what is known of them.
    calls: HashMap<String, (Place, Value)>,
    todo: Option<(usize, Place)>,
    model: Option<String>,
}

pub(crate) fn read(path: &Path, folder: &Path, story: Story<'_>) -> io::Result<History> {
    let mut reader = Reader {
        story,
        root: Root::new(folder),
        twice: Twice::default(),
        calls: HashMap::new(),
        todo: None,
        model: None,
    };
    let mut lines = Lines::open(path, 0)?;
    while let Some(record) = lines.record(|_| true)? {
        reader.note(&record);
    }
    Ok(History {
        turns: reader.story.finish(),
        model: reader.model,
    })
}

impl Reader<'_> {
    fn note(&mut self, record: &Value) {
        if record["type"] == "turn_context" {
            self.model = record["payload"]["model"].as_str().map(str::to_owned);
        }
        let Some(entry) = Record::of(record) else {
            return;
        };
        let at = date(record);
        if let Record::User(text) = entry {
            if self.twice.is_new(&text) {
                self.story.at(at);
                self.story.prompt(text, Vec::new());
            }
            return;
        }
        self.story.at(at);
        match entry {
            Record::Assistant(text) => {
                let streaming = false;
                self.story.push(ItemBody::Assistant { text, streaming });
            }
            Record::Stopped => self.story.interrupted(),
            Record::Compacted => {
                self.story.push(ItemBody::Compacted {
                    state: CompactState::Done,
                    before: None,
                    after: None,
                    reason: None,
                });
            }
            Record::Step(kind, payload) => self.step(kind, payload),
            Record::User(_) => {}
        }
    }

    fn step(&mut self, kind: &str, payload: &Value) {
        let id = payload["call_id"].as_str().unwrap_or_default();
        match kind {
            "reasoning" => {
                let text = text_of(&payload["summary"]);
                if !text.trim().is_empty() {
                    let streaming = false;
                    self.story.push(ItemBody::Reasoning { text, streaming });
                }
            }
            "function_call" | "custom_tool_call" => {
                let name = payload["name"].as_str().unwrap_or_default();
                let input = arguments(payload);
                if name == "update_plan" {
                    self.todo(&input["plan"]);
                } else {
                    self.call(id, item(name, payload["namespace"].as_str(), &input));
                }
            }
            "local_shell_call" => {
                let command = command_of(&payload["action"]["command"]);
                self.call(id, json!({"type": "commandExecution", "command": command}));
            }
            "web_search_call" => {
                let query = &payload["action"]["query"];
                if query.is_string() {
                    let item = json!({"type": "webSearch", "query": query, "status": "completed"});
                    self.call("", item);
                }
            }
            "function_call_output" | "custom_tool_call_output" => self.result(id, payload),
            _ => {}
        }
    }

    fn call(&mut self, id: &str, item: Value) {
        if let Shape::Tool(call) = items::shape(&item, &self.root, false, 0) {
            let place = self.story.push(ItemBody::Tool(*call));
            if !id.is_empty() {
                self.calls.insert(id.to_owned(), (place, item));
            }
        }
    }

    fn result(&mut self, id: &str, payload: &Value) {
        let Some((place, mut item)) = self.calls.remove(id) else {
            return;
        };
        let (code, output) = output(&payload["output"]);
        let failed = code.is_some_and(|code| code != 0) || payload["success"] == false;
        item["status"] = json!(if failed { "failed" } else { "completed" });
        match item["type"].as_str() {
            Some("commandExecution") => {
                item["aggregatedOutput"] = json!(output);
                item["exitCode"] = json!(code);
            }
            Some("mcpToolCall") => {
                item["result"] = json!({"content": [{"type": "text", "text": output}]});
            }
            _ => item["contentItems"] = json!([{"type": "text", "text": output}]),
        }
        if let Shape::Tool(call) = items::shape(&item, &self.root, true, 0) {
            self.story
                .complete(place, |body| *body = ItemBody::Tool(*call));
        }
    }

    fn todo(&mut self, plan: &Value) {
        let steps = plan.as_array().into_iter().flatten();
        let steps = steps
            .filter_map(|step| {
                Some(PlanStep {
                    text: step["step"].as_str()?.to_owned(),
                    status: match step["status"].as_str() {
                        Some("completed") => StepStatus::Done,
                        Some("in_progress") => StepStatus::Active,
                        _ => StepStatus::Pending,
                    },
                })
            })
            .collect();
        let turn = self.story.turns();
        match self.todo {
            Some((of, place)) if of == turn => {
                self.story
                    .complete(place, |body| *body = ItemBody::Todo { steps });
            }
            _ => self.todo = Some((turn, self.story.push(ItemBody::Todo { steps }))),
        }
    }
}

/// Written as JSON inside a text, or as plain text by tools that take that.
fn arguments(payload: &Value) -> Value {
    let given = payload["arguments"].as_str().or(payload["input"].as_str());
    let given = given.unwrap_or_default();
    serde_json::from_str(given).unwrap_or_else(|_| json!({ "input": given }))
}

/// A call in the form that a running Codex reports it in.
fn item(name: &str, namespace: Option<&str>, input: &Value) -> Value {
    let server = namespace.or_else(|| name.starts_with("mcp__").then_some(name));
    let mcp = server.and_then(|server| server.strip_prefix("mcp__"));
    match name {
        "shell" | "shell_command" | "exec_command" | "container.exec" => {
            let command = match &input["command"] {
                Value::Null => &input["cmd"],
                command => command,
            };
            let command = command_of(command);
            match command.split_once("*** Begin Patch") {
                Some((before, patch)) if before.trim_start().starts_with("apply_patch") => {
                    json!({"type": "fileChange", "changes": changes(patch)})
                }
                _ => json!({"type": "commandExecution", "command": command}),
            }
        }
        "apply_patch" => {
            let patch = input["input"].as_str().unwrap_or_default();
            json!({"type": "fileChange", "changes": changes(patch)})
        }
        "view_image" => json!({"type": "imageView", "path": input["path"]}),
        _ => match mcp {
            Some(server) => {
                let (server, tool) = server.split_once("__").unwrap_or((server, name));
                let tool = if tool.is_empty() { name } else { tool };
                json!({"type": "mcpToolCall", "server": server, "tool": tool, "arguments": input})
            }
            None => json!({"type": "dynamicToolCall", "tool": name, "arguments": input}),
        },
    }
}

fn command_of(command: &Value) -> String {
    match command {
        Value::String(command) => command.clone(),
        Value::Array(words) => {
            let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
            match words[..] {
                [_, "-lc" | "-c" | "-Command", script] | [_, "-NoProfile", "-Command", script] => {
                    script.to_owned()
                }
                _ => words.join(" "),
            }
        }
        _ => String::new(),
    }
}

/// The files of a patch in Codex's own format, which has no line numbers.
fn changes(patch: &str) -> Value {
    struct File<'a> {
        kind: &'static str,
        path: &'a str,
        moved: Option<&'a str>,
        lines: Vec<&'a str>,
    }
    let mut files: Vec<File<'_>> = Vec::new();
    for line in patch.lines() {
        let start = [
            ("add", "*** Add File: "),
            ("delete", "*** Delete File: "),
            ("update", "*** Update File: "),
        ]
        .into_iter()
        .find_map(|(kind, mark)| Some((kind, line.strip_prefix(mark)?)));
        if let Some((kind, path)) = start {
            files.push(File {
                kind,
                path: path.trim(),
                moved: None,
                lines: Vec::new(),
            });
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if let Some(moved) = line.strip_prefix("*** Move to: ") {
            file.moved = Some(moved.trim());
        } else if !line.starts_with("*** ") {
            file.lines.push(line);
        }
    }
    let files = files.iter().map(|file| {
        let diff = match file.kind {
            "add" => file
                .lines
                .iter()
                .filter_map(|line| line.strip_prefix('+'))
                .flat_map(|line| [line, "\n"])
                .collect(),
            "update" => hunks(&file.lines),
            _ => String::new(),
        };
        json!({"path": file.path, "diff": diff, "kind": {"type": file.kind, "movePath": file.moved}})
    });
    files.collect()
}

fn hunks(lines: &[&str]) -> String {
    let mut text = String::new();
    for hunk in lines.split(|line| line.starts_with("@@")) {
        let starts = |mark| hunk.iter().filter(|line| line.starts_with(mark)).count();
        let (added, removed) = (starts('+'), starts('-'));
        if added + removed == 0 {
            continue;
        }
        let (old, new) = (hunk.len() - added, hunk.len() - removed);
        text.push_str(&format!("@@ -1,{old} +1,{new} @@\n"));
        for line in hunk {
            // Empty lines come without the space that marks them as unchanged.
            text.push_str(if line.is_empty() { " " } else { line });
            text.push('\n');
        }
    }
    text
}

/// The exit code and the text of a result, which Codex wrote in several ways over time.
fn output(output: &Value) -> (Option<i64>, String) {
    let Some(text) = output.as_str() else {
        return (None, text_of(output));
    };
    if let Ok(Value::Object(result)) = serde_json::from_str(text)
        && let Some(printed) = result.get("output").and_then(Value::as_str)
    {
        let code = result
            .get("metadata")
            .and_then(|meta| meta["exit_code"].as_i64());
        return (code, printed.to_owned());
    }
    let (head, printed) = match text.split_once("Output:\n") {
        Some((head, printed)) if head.is_empty() || head.ends_with('\n') => (head, printed),
        _ => return (None, text.to_owned()),
    };
    let code = head.lines().find_map(|line| {
        let code = line
            .strip_prefix("Exit code: ")
            .or_else(|| line.strip_prefix("Process exited with code "))?;
        code.trim().parse().ok()
    });
    (code, printed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const ID: &str = "11111111-2222-4333-8444-555555555555";
    /// As the system that the tests run on writes it.
    const FOLDER: &str = if cfg!(windows) {
        r"C:\work\app"
    } else {
        "/work/app"
    };

    fn line(second: u32, kind: &str, payload: Value) -> String {
        let stamp = format!("2026-12-01T10:00:{second:02}Z");
        format!(
            "{}\n",
            json!({"timestamp": stamp, "type": kind, "payload": payload})
        )
    }

    fn message(second: u32, role: &str, text: &str) -> String {
        let content = json!([{"type": "input_text", "text": text}]);
        line(
            second,
            "response_item",
            json!({"type": "message", "role": role, "content": content}),
        )
    }

    fn event(second: u32, text: &str) -> String {
        line(
            second,
            "event_msg",
            json!({"type": "user_message", "message": text}),
        )
    }

    fn call(name: &str, id: &str, arguments: Value) -> String {
        let arguments = arguments.to_string();
        line(
            3,
            "response_item",
            json!({"type": "function_call", "name": name, "call_id": id, "arguments": arguments}),
        )
    }

    fn result(id: &str, output: &str) -> String {
        line(
            4,
            "response_item",
            json!({"type": "function_call_output", "call_id": id, "output": output}),
        )
    }

    fn meta(source: Value) -> String {
        line(
            0,
            "session_meta",
            json!({"id": ID, "cwd": FOLDER, "source": source, "git": {"branch": "dev"},
                "instructions": "é".repeat(50_000)}),
        )
    }

    fn file(dir: &tempfile::TempDir, text: &str) -> SessionFile {
        let path = dir
            .path()
            .join(format!("rollout-2026-12-01T10-00-00-{ID}.jsonl"));
        fs::write(&path, text).unwrap();
        SessionFile {
            id: ID.into(),
            size: text.len() as u64,
            modified: 1,
            path,
        }
    }

    #[test]
    fn names_of_files() {
        let stem = format!("rollout-2026-12-01T10-00-00-{ID}");
        assert_eq!(id_of(&stem), Some(ID));
        assert_eq!(id_of(ID), None);
        assert_eq!(id_of("rollout-é"), None);
        // The cut falls inside a character.
        assert_eq!(id_of(&format!("é{}", "x".repeat(35))), None);
    }

    #[test]
    fn a_conversation_is_told_once() {
        let dir = tempfile::tempdir().unwrap();
        let text = [
            meta(json!("cli")),
            message(1, "user", "<environment_context>x</environment_context>"),
            message(1, "user", "Fix it"),
            event(1, "Fix it"),
            line(1, "turn_context", json!({"model": "gpt-test"})),
            call("shell", "a", json!({"command": ["bash", "-lc", "make"]})),
            result("a", "{\"output\":\"boom\",\"metadata\":{\"exit_code\":2}}"),
            call(
                "update_plan",
                "p",
                json!({"plan": [{"step": "One", "status": "completed"}]}),
            ),
            message(5, "assistant", "Done"),
            event(6, "Fix it"),
            message(6, "user", "Fix it"),
            line(7, "event_msg", json!({"type": "turn_aborted"})),
        ]
        .concat();
        let file = file(&dir, &text);
        let found = glance(&file).unwrap().unwrap();
        assert_eq!(
            (
                found.title.as_str(),
                found.branch.as_deref(),
                found.model.as_deref()
            ),
            ("Fix it", Some("dev"), Some("gpt-test"))
        );
        assert_eq!(found.last_active - found.started_at, 6_000);
        let tally = count(&file.path, Tally::default()).unwrap();
        assert_eq!((tally.messages, tally.bytes), (3, file.size));
        let told = read(&file.path, Path::new(FOLDER), Story::new(&|_| {}, 0)).unwrap();
        assert_eq!(told.model.as_deref(), Some("gpt-test"));
        assert_eq!(told.turns.len(), 2);
        assert!(!told.turns[0].interrupted && told.turns[1].interrupted);
        assert_eq!(told.turns[0].rows.len(), 4);
        let ItemBody::Tool(call) = &told.turns[0].rows[1].body else {
            panic!("a command")
        };
        assert_eq!(
            (call.title.as_str(), call.output.as_str()),
            ("make", "boom")
        );
        assert_eq!((call.status, call.exit_code), (ToolStatus::Failed, Some(2)));
    }

    #[test]
    fn subagents_and_silent_sessions_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let glance = |text: String| glance(&file(&dir, &text)).unwrap();
        assert_eq!(glance(meta(json!("cli"))), None);
        let hello = event(1, "Hi");
        assert_eq!(glance(hello.clone()), None, "nothing says where it ran");
        let of_agent = meta(json!({"subagent": {"thread_spawn": {}}}));
        assert_eq!(glance(of_agent + &hello), None);
        assert!(glance(meta(json!("exec")) + &hello).is_some());
    }

    #[test]
    fn what_the_user_wrote() {
        let agents = "# AGENTS.md instructions for /work\n\n<INSTRUCTIONS>\nx\n</INSTRUCTIONS>";
        assert_eq!(said(agents), None);
        assert_eq!(
            said(&format!("{agents}\n## My request for Codex:\nHi")),
            Some("Hi")
        );
        assert_eq!(said("# AGENTS.md instructions"), None);
        assert_eq!(said("<image name=\"a\">"), Some("<image name=\"a\">"));
        assert_eq!(title("<user_shell_command>ls</user_shell_command>"), None);
    }

    #[test]
    fn patches_get_line_counts() {
        let patch = "*** Begin Patch\n*** Add File: a\n+1\n+2\n*** Update File: b\n*** Move to: c\n@@ fn x\n one\n\n-two\n+2\n+3\n*** Delete File: d\n*** End Patch";
        let root = Root::new(Path::new("/work"));
        let changes = super::super::patch::changes(&changes(patch), &root);
        let kinds: Vec<_> = changes
            .iter()
            .map(|change| (change.path.as_str(), change.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("a", ChangeKind::Added),
                ("c", ChangeKind::Renamed),
                ("d", ChangeKind::Deleted)
            ]
        );
        let update = changes[1].patch.as_deref().unwrap();
        assert!(
            update.contains("@@ -1,3 +1,4 @@\n one\n \n-two\n+2\n+3\n"),
            "{update}"
        );
        assert_eq!(super::changes("no patch"), json!([]));
    }

    #[test]
    fn results_of_every_age() {
        let of = |text: &str| output(&json!(text));
        assert_eq!(of("plain"), (None, "plain".into()));
        assert_eq!(
            of("Exit code: 1\nWall time: 1s\nOutput:\nno"),
            (Some(1), "no".into())
        );
        assert_eq!(
            of("Chunk ID: x\nProcess exited with code 0\nOutput:\n"),
            (Some(0), String::new())
        );
        assert_eq!(of("the Output:\nx"), (None, "the Output:\nx".into()));
        assert_eq!(
            output(&json!([{"type": "input_text", "text": "a"}])),
            (None, "a".into())
        );
        assert_eq!(output(&Value::Null), (None, String::new()));
    }

    #[test]
    fn commands_come_without_their_shell() {
        let of = |words: Value| command_of(&words);
        assert_eq!(of(json!(["bash", "-lc", "make all"])), "make all");
        assert_eq!(of(json!(["pwsh.exe", "-Command", "dir"])), "dir");
        let full = json!(["powershell.exe", "-NoProfile", "-Command", r"dir C:\x"]);
        assert_eq!(of(full), r"dir C:\x");
        assert_eq!(of(json!(["git", "log", "-c", "x"])), "git log -c x");
        assert_eq!(of(json!("make")), "make");
        assert_eq!(of(json!([])), "");
    }

    #[test]
    fn calls_of_other_tools() {
        let kind = |name: &str, space: Option<&str>| item(name, space, &json!({}))["type"].clone();
        assert_eq!(kind("mcp__git__log", None), "mcpToolCall");
        assert_eq!(kind("log", Some("mcp__git__")), "mcpToolCall");
        assert_eq!(kind("wait", None), "dynamicToolCall");
        assert_eq!(item("log", Some("mcp__git__"), &json!({}))["tool"], "log");
        assert_eq!(item("mcp__git__log", None, &json!({}))["tool"], "log");
    }

    #[test]
    fn the_last_name_wins() {
        let dir = tempfile::tempdir().unwrap();
        assert!(names(dir.path()).is_empty());
        let index = "{\"id\":\"a\",\"thread_name\":\"One\"}\nbroken\n{\"id\":\"a\",\"thread_name\":\"Two\"}\n{\"id\":\"a\",\"thread_name\":\" \"}\n";
        fs::write(dir.path().join("session_index.jsonl"), index).unwrap();
        assert_eq!(names(dir.path())["a"], "Two");
    }
}
