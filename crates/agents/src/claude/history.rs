//! Claude Code's own transcripts: one file of JSON lines per conversation, in a folder named
//! after the one it ran in.

use super::{
    branches,
    machine::is_quiet,
    tasks::{self, Tasks},
    tools,
};
use crate::{
    PromptImage,
    changes::Root,
    history::{self, Glance, History, Lines, SessionFile, Story, Tally, date, without_block},
    text::cut,
};
use memchr::memmem;
use rustycrew_proto::*;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    io::{self, BufRead},
    path::{Path, PathBuf},
};

/// Read at both ends of a file for its title and dates.
const END_BYTES: u64 = 64 * 1024;
/// Read when that was not enough, e.g. because a message holds an image.
const MOST_END_BYTES: u64 = 2 * 1024 * 1024;
const UNTITLED: &str = "Untitled session";
/// Stands for a model in messages that Claude Code writes itself.
const SYNTHETIC: &str = "<synthetic>";
/// Claude Code cuts longer names of folders and adds a hash.
const MAX_FOLDER_NAME: usize = 200;

/// Written around what the user did not type.
const NOISE: [&str; 9] = [
    "local-command-stdout",
    "local-command-stderr",
    "local-command-caveat",
    "bash-stdout",
    "bash-stderr",
    "task-notification",
    "system-reminder",
    "ide_opened_file",
    "ide_selection",
];

pub(crate) fn id_of(stem: &str) -> Option<&str> {
    history::is_uuid(stem).then_some(stem)
}

/// Something the user wrote.
#[derive(Debug, PartialEq)]
struct Said {
    text: String,
    /// Slash commands without arguments say nothing about the conversation.
    title: Option<String>,
}

/// What the user wrote, without what Claude Code adds. `None` when nothing is left.
fn said(text: &str) -> Option<Said> {
    let mut text = text.trim();
    while let Some(rest) = NOISE.iter().find_map(|name| without_block(text, name)) {
        text = rest;
    }
    if text.is_empty() || is_interruption(text) {
        return None;
    }
    if let Some(command) = inside(text, "command-name") {
        let command = format!("/{}", command.trim().trim_start_matches('/'));
        let args = inside(text, "command-args").unwrap_or_default().trim();
        return Some(Said {
            text: format!("{command} {args}").trim_end().to_owned(),
            title: history::title(args),
        });
    }
    let text = match inside(text, "bash-input") {
        Some(command) if text.starts_with('<') => format!("!{command}"),
        _ => text.to_owned(),
    };
    let title = history::title(&text);
    Some(Said { text, title })
}

/// The content of `<name>…</name>` in a text that begins with such blocks.
fn inside<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    if !text.starts_with("<command-") && !text.starts_with("<bash-") {
        return None;
    }
    let rest = text.split_once(&format!("<{name}>"))?.1;
    Some(rest.split_once(&format!("</{name}>"))?.0)
}

fn is_interruption(text: &str) -> bool {
    text.starts_with("[Request interrupted by user")
}

/// Part of the conversation the user had: not a subagent's, nor written for the model only.
fn is_shown(record: &Value) -> bool {
    !is_set(&record["isSidechain"]) && !is_meta(record)
}

fn is_meta(record: &Value) -> bool {
    is_set(&record["isMeta"])
        || is_set(&record["isCompactSummary"])
        || is_set(&record["attachment"]["isMeta"])
}

fn is_set(value: &Value) -> bool {
    value.as_bool().unwrap_or(false)
}

/// One line of the file, as far as the conversation is concerned.
enum Record<'a> {
    /// With results of tools, or something the user wrote.
    User(&'a Value),
    Assistant(&'a Value),
    /// Sent while Claude was at work.
    Queued(&'a Value),
    Compacted(&'a Value),
}

impl<'a> Record<'a> {
    fn of(record: &'a Value) -> Option<Self> {
        if !is_shown(record) {
            return None;
        }
        Self::any(record)
    }

    fn any(record: &'a Value) -> Option<Self> {
        let attachment = &record["attachment"];
        match record["type"].as_str()? {
            "user" => Some(Self::User(&record["message"]["content"])),
            "assistant" => Some(Self::Assistant(&record["message"])),
            "attachment"
                if attachment["type"] == "queued_command"
                    && attachment["commandMode"]
                        .as_str()
                        .is_none_or(|mode| mode == "prompt") =>
            {
                Some(Self::Queued(&attachment["prompt"]))
            }
            "system" if record["subtype"] == "compact_boundary" => {
                Some(Self::Compacted(&record["compactMetadata"]))
            }
            _ => None,
        }
    }
}

/// The text blocks of a message, joined.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => {
            let texts = blocks.iter().filter(|block| block["type"] == "text");
            let texts = texts.filter_map(|block| block["text"].as_str());
            // Each may begin with a block of its own that the user did not write.
            texts.collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    }
}

fn images_of(content: &Value) -> Vec<PromptImage> {
    let blocks = content.as_array().into_iter().flatten();
    blocks
        .filter(|block| block["type"] == "image")
        .filter_map(|block| {
            let source = &block["source"];
            history::image(source["media_type"].as_str()?, source["data"].as_str()?)
        })
        .collect()
}

fn has_image(content: &Value) -> bool {
    let blocks = content.as_array();
    blocks.is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "image"))
}

fn answers(message: &Value) -> impl Iterator<Item = &Value> {
    let real = message["model"] != SYNTHETIC;
    let blocks = message["content"].as_array().filter(|_| real);
    blocks.into_iter().flatten()
}

fn has_text(block: &Value) -> bool {
    block["type"] == "text"
        && block["text"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
}

/// What the lines at both ends of a file tell.
#[derive(Default)]
struct Look {
    folder: Option<PathBuf>,
    branch: Option<String>,
    model: Option<String>,
    first: Option<Millis>,
    last: Option<Millis>,
    said: Option<String>,
    wrote: bool,
    answered: bool,
    /// Given by the user, `Some("")` when taken back.
    custom: Option<String>,
    written: Option<String>,
}

impl Look {
    fn note(&mut self, record: &Value) {
        let text = |key: &str| record[key].as_str().map(|text| text.trim().to_owned());
        match record["type"].as_str() {
            Some("custom-title") => self.custom = text("customTitle"),
            Some("ai-title") => self.written = text("aiTitle").or(self.written.take()),
            _ => {}
        }
        let Some(entry) = Record::of(record) else {
            return;
        };
        if self.folder.is_none() {
            self.folder = record["cwd"].as_str().map(PathBuf::from);
        }
        if let Some(branch) = record["gitBranch"].as_str() {
            // What git calls a commit without a branch.
            let named = !branch.is_empty() && branch != "HEAD";
            self.branch = named.then(|| branch.to_owned());
        }
        let at = date(record);
        self.first = self.first.or(at);
        self.last = self.last.max(at);
        match entry {
            Record::User(content) | Record::Queued(content) => {
                let said = said(&text_of(content));
                self.wrote |= said.is_some() || has_image(content);
                if self.said.is_none() {
                    self.said = said.and_then(|said| said.title);
                }
            }
            Record::Assistant(message) => {
                self.answered |= answers(message).next().is_some();
                let model = message["model"].as_str();
                if let Some(model) = model.filter(|model| *model != SYNTHETIC) {
                    self.model = Some(model.to_owned());
                }
            }
            Record::Compacted(_) => {}
        }
    }

    fn note_all<R: BufRead>(&mut self, lines: &mut Lines<R>) -> io::Result<()> {
        while let Some(record) = lines.record(|_| true)? {
            self.note(&record);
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
        for limit in [END_BYTES, MOST_END_BYTES] {
            let before = look.last.take();
            look.note_all(&mut Lines::tail(&file.path, limit)?)?;
            if look.last.is_some() {
                break;
            }
            look.last = before;
        }
    }
    // Nothing but commands of Claude Code itself, or a message that was never answered by it.
    let is_conversation = look.said.is_some() || (look.wrote && look.answered);
    let Some(folder) = look
        .folder
        .filter(|folder| folder.is_absolute() && is_conversation)
    else {
        return Ok(None);
    };
    let named = |title: Option<String>| title.and_then(|title| history::title(&title));
    let title = named(look.custom)
        .or_else(|| named(look.written))
        .or(look.said)
        .unwrap_or_else(|| UNTITLED.to_owned());
    let last_active = look.last.unwrap_or(file.modified);
    Ok(Some(Glance {
        folder,
        title,
        branch: look.branch,
        model: look.model,
        started_at: look.first.unwrap_or(last_active).min(last_active),
        last_active,
    }))
}

/// Finds the few lines that hold messages without parsing the others, which are most of a file.
struct Finder {
    user: memmem::Finder<'static>,
    result: memmem::Finder<'static>,
    assistant: memmem::Finder<'static>,
    text: memmem::Finder<'static>,
    queued: memmem::Finder<'static>,
}

impl Finder {
    /// Quotes inside a text are escaped, so none of these can come from one.
    fn new() -> Self {
        Self {
            user: memmem::Finder::new(br#""type":"user""#),
            result: memmem::Finder::new(br#""toolUseResult":"#),
            assistant: memmem::Finder::new(br#""type":"assistant""#),
            text: memmem::Finder::new(br#""type":"text""#),
            queued: memmem::Finder::new(br#""type":"queued_command""#),
        }
    }

    fn may_say(&self, line: &[u8]) -> bool {
        let has = |what: &memmem::Finder<'_>| what.find(line).is_some();
        if has(&self.assistant) {
            return has(&self.text);
        }
        (has(&self.user) && !has(&self.result)) || has(&self.queued)
    }
}

pub(crate) fn count(path: &Path, tally: Tally) -> io::Result<Tally> {
    let finder = Finder::new();
    let mut lines = Lines::open(path, tally.bytes)?;
    let mut messages = tally.messages;
    while let Some(record) = lines.record(|line| finder.may_say(line))? {
        let found = match Record::of(&record) {
            Some(Record::User(content) | Record::Queued(content)) => {
                usize::from(said(&text_of(content)).is_some() || has_image(content))
            }
            Some(Record::Assistant(message)) => {
                answers(message).filter(|block| has_text(block)).count()
            }
            _ => 0,
        };
        messages = messages.saturating_add(u32::try_from(found).unwrap_or(u32::MAX));
    }
    let bytes = lines.read();
    Ok(Tally { messages, bytes })
}

struct Reader<'a> {
    story: Story<'a>,
    root: Root,
    /// Calls without a result, with their row.
    calls: HashMap<String, history::Place>,
    /// Calls that make no row of their own, with their input.
    quiet: HashMap<String, (String, Value)>,
    tasks: Tasks,
    /// The to-do list of a turn.
    todo: Option<(usize, history::Place)>,
    model: Option<String>,
}

pub(crate) fn read(path: &Path, folder: &Path, story: Story<'_>) -> io::Result<History> {
    let mut reader = Reader::new(folder, story);
    let gone = branches::taken_back(path)?;
    let is_gone = |record: &Value| {
        let id = record["uuid"].as_str().and_then(|id| id.parse().ok());
        id.is_some_and(|id| gone.contains(&id))
    };
    let mut lines = Lines::open(path, 0)?;
    while let Some(record) = lines.record(|_| true)? {
        if is_shown(&record) && (gone.is_empty() || !is_gone(&record)) {
            reader.note(&record);
        }
    }
    Ok(History {
        turns: reader.story.finish(),
        model: reader.model,
    })
}

/// The transcript of a subagent, which has a file of its own.
pub(crate) fn work<'a>(path: &Path, folder: &Path, story: Story<'a>) -> io::Result<Story<'a>> {
    let mut reader = Reader::new(folder, story);
    let mut lines = Lines::open(path, 0)?;
    while let Some(record) = lines.record(|_| true)? {
        if !is_meta(&record) {
            reader.note(&record);
        }
    }
    Ok(reader.story)
}

impl<'a> Reader<'a> {
    fn new(folder: &Path, story: Story<'a>) -> Self {
        Self {
            story,
            root: Root::new(folder),
            calls: HashMap::new(),
            quiet: HashMap::new(),
            tasks: Tasks::default(),
            todo: None,
            model: None,
        }
    }

    fn note(&mut self, record: &Value) {
        let Some(entry) = Record::any(record) else {
            return;
        };
        self.story.at(date(record));
        match entry {
            Record::User(content) => {
                // The model did not read what the calls of a script returned.
                let returned = Some(&record["hostContent"])
                    .filter(|kept| record["isVirtual"] == true && kept.is_array());
                self.results(returned.unwrap_or(content), &record["toolUseResult"]);
                self.message(content, false);
            }
            Record::Queued(content) => self.message(content, true),
            Record::Assistant(message) if message["model"] == SYNTHETIC => {
                if record["isApiErrorMessage"].as_bool().unwrap_or(false) {
                    self.story.push(ItemBody::Notice {
                        level: NoticeLevel::Error,
                        text: tools::output(&message["content"]),
                    });
                }
            }
            Record::Assistant(message) => self.answer(message),
            Record::Compacted(about) => {
                self.story.push(ItemBody::Compacted {
                    state: CompactState::Done,
                    before: about["preTokens"].as_u64(),
                    after: about["postTokens"].as_u64(),
                    reason: None,
                });
            }
        }
    }

    fn message(&mut self, content: &Value, meanwhile: bool) {
        let text = text_of(content);
        if is_interruption(text.trim()) {
            self.story.interrupted();
        }
        let (said, images) = (said(&text), images_of(content));
        if said.is_none() && images.is_empty() {
            return;
        }
        let text = said.map(|said| said.text).unwrap_or_default();
        if meanwhile {
            self.story.steer(text, images);
        } else {
            self.tasks.clear_finished();
            self.story.prompt(text, images);
        }
    }

    fn answer(&mut self, message: &Value) {
        if let Some(model) = message["model"].as_str() {
            self.model = Some(model.to_owned());
        }
        for block in answers(message) {
            match block["type"].as_str().unwrap_or_default() {
                "text" if has_text(block) => {
                    let text = block["text"].as_str().unwrap_or_default().to_owned();
                    let streaming = false;
                    self.story.push(ItemBody::Assistant { text, streaming });
                }
                "thinking" => {
                    let text = block["thinking"].as_str().unwrap_or_default().to_owned();
                    if !text.trim().is_empty() {
                        let streaming = false;
                        self.story.push(ItemBody::Reasoning { text, streaming });
                    }
                }
                "tool_use" => self.call(block),
                _ => {}
            }
        }
    }

    fn call(&mut self, block: &Value) {
        let (Some(id), Some(name)) = (block["id"].as_str(), block["name"].as_str()) else {
            return;
        };
        let input = block["input"].clone();
        if is_quiet(name) {
            match name {
                "TodoWrite" => self.todo(tasks::todo_steps(&input)),
                "ExitPlanMode" => {
                    if let Some(plan) = input["plan"].as_str().filter(|plan| !plan.is_empty()) {
                        let markdown = plan.to_owned();
                        self.story.push(ItemBody::Plan { markdown });
                    }
                }
                _ => {}
            }
            self.quiet.insert(id.to_owned(), (name.to_owned(), input));
            return;
        }
        let kind = tools::kind(name);
        let call = ToolCall {
            changes: tools::recorded(name, &input, &self.root),
            agent: (kind == ToolKind::Subagent).then(|| tools::subagent(name, &input)),
            ..ToolCall::new(name, kind, tools::title(name, &input, &self.root))
        };
        let row = ItemBody::Tool(ToolCall { input, ..call });
        self.calls.insert(id.to_owned(), self.story.push(row));
    }

    fn results(&mut self, content: &Value, result: &Value) {
        let blocks = content.as_array().into_iter().flatten();
        for block in blocks.filter(|block| block["type"] == "tool_result") {
            let id = block["tool_use_id"].as_str().unwrap_or_default();
            if let Some((name, input)) = self.quiet.remove(id) {
                self.quiet_result(&name, &input, block, result);
            } else if let Some(place) = self.calls.remove(id) {
                // The user said no, or stopped the turn.
                let stopped = result.as_str().is_some_and(|text| {
                    text.contains("User rejected") || text.contains("doesn't want")
                });
                let root = &self.root;
                self.story.complete(place, |body| {
                    if let ItemBody::Tool(call) = body {
                        tools::settle(call, block, result, root, stopped);
                    }
                });
            }
        }
    }

    fn quiet_result(&mut self, name: &str, input: &Value, block: &Value, result: &Value) {
        let failed = block["is_error"].as_bool().unwrap_or(false);
        if name == "AskUserQuestion" {
            let questions = tools::questions(input);
            let answers = answered(&questions, &result["answers"]);
            self.story.push(ItemBody::Answered { questions, answers });
        } else if !failed && self.tasks.apply(name, input, result) {
            self.todo(self.tasks.steps());
        }
    }

    /// One row per turn, changed in place.
    fn todo(&mut self, steps: Vec<PlanStep>) {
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

/// Claude Code files answers under the text of their question.
fn answered(questions: &[Question], answers: &Value) -> BTreeMap<String, Vec<String>> {
    let given = questions.iter().filter_map(|question| {
        let given = match &answers[&question.text] {
            Value::String(answer) => vec![answer.clone()],
            Value::Array(all) => all
                .iter()
                .filter_map(|one| one.as_str().map(str::to_owned))
                .collect(),
            _ => return None,
        };
        Some((question.id.clone(), given))
    });
    given.collect()
}

/// What `--resume` needs to find a conversation from `folder`: its id where Claude Code looks
/// by itself, else the file.
pub(crate) fn resume(projects: &Path, id: &str, folder: &Path) -> String {
    let name = format!("{id}.jsonl");
    if projects.join(folder_name(folder)).join(&name).is_file() {
        return id.to_owned();
    }
    let elsewhere = std::fs::read_dir(projects).into_iter().flatten().flatten();
    let newest = elsewhere
        .map(|folder| folder.path().join(&name))
        .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
        .max();
    let path = newest.and_then(|(_, path)| path.to_str().map(str::to_owned));
    path.unwrap_or_else(|| id.to_owned())
}

/// The folder in which Claude Code keeps the conversations of `folder`.
fn folder_name(folder: &Path) -> String {
    let path = folder.to_string_lossy();
    let name: String = path
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    cut(&name, MAX_FOLDER_NAME).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::PastTurn;
    use serde_json::json;
    use std::fs;

    const ID: &str = "11111111-2222-4333-8444-555555555555";
    /// As the system that the tests run on writes it.
    const FOLDER: &str = if cfg!(windows) {
        r"C:\work\app"
    } else {
        "/work/app"
    };

    fn in_folder(name: &str) -> String {
        let path = Path::new(FOLDER).join(name);
        path.to_str().unwrap().to_owned()
    }

    fn stamp(second: u32) -> String {
        format!("2026-12-01T10:00:{second:02}.000Z")
    }

    fn user(second: u32, content: impl Into<Value>) -> Value {
        json!({"type": "user", "cwd": FOLDER, "gitBranch": "main", "timestamp": stamp(second),
            "message": {"role": "user", "content": content.into()}})
    }

    fn assistant(second: u32, blocks: Value) -> Value {
        json!({"type": "assistant", "cwd": FOLDER, "gitBranch": "main",
            "timestamp": stamp(second),
            "message": {"id": "m", "model": "claude-test-1", "content": blocks}})
    }

    fn text(second: u32, text: &str) -> Value {
        assistant(second, json!([{"type": "text", "text": text}]))
    }

    fn call(second: u32, id: &str, name: &str, input: Value) -> Value {
        assistant(
            second,
            json!([{"type": "tool_use", "id": id, "name": name, "input": input}]),
        )
    }

    fn result(second: u32, id: &str, content: &str, failed: bool, about: Value) -> Value {
        let block = json!([{"type": "tool_result", "tool_use_id": id, "content": content,
            "is_error": failed}]);
        let mut record = user(second, block);
        record["toolUseResult"] = about;
        record
    }

    struct Session {
        _dir: tempfile::TempDir,
        file: SessionFile,
    }

    fn session_of(text: &[u8]) -> Session {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{ID}.jsonl"));
        fs::write(&path, text).unwrap();
        Session {
            _dir: dir,
            file: SessionFile {
                id: ID.into(),
                size: text.len() as u64,
                modified: 42,
                path,
            },
        }
    }

    fn session(records: &[Value]) -> Session {
        let lines: String = records.iter().map(|record| format!("{record}\n")).collect();
        session_of(lines.as_bytes())
    }

    impl Session {
        fn glance(&self) -> Option<Glance> {
            glance(&self.file).unwrap()
        }

        fn title(&self) -> Option<String> {
            self.glance().map(|glance| glance.title)
        }

        fn count(&self) -> u32 {
            count(&self.file.path, Tally::default()).unwrap().messages
        }

        fn turns(&self) -> Vec<PastTurn> {
            let story = Story::new(&|_| {}, 0);
            let read = read(&self.file.path, Path::new(FOLDER), story);
            read.unwrap().turns
        }

        /// The rows of the only turn.
        fn rows(&self) -> Vec<ItemBody> {
            let mut turns = self.turns();
            assert_eq!(turns.len(), 1);
            let rows = turns.remove(0).rows.into_iter();
            rows.map(|row| row.body).collect()
        }
    }

    #[test]
    fn what_the_user_wrote() {
        let shown = |text: &str| said(text).map(|said| (said.text, said.title));
        let same = |text: &str| Some((text.to_owned(), Some(text.to_owned())));
        assert_eq!(shown("hi"), same("hi"));
        assert_eq!(
            shown("<system-reminder>\nbe nice</system-reminder>\n hi "),
            same("hi")
        );
        for nothing in [
            "",
            " \n",
            "[Request interrupted by user]",
            "[Request interrupted by user for tool use]",
            "<local-command-stdout>x</local-command-stdout>",
            "<bash-stdout>x</bash-stdout><bash-stderr></bash-stderr>",
            "<task-notification>\n<id>1</id></task-notification>",
        ] {
            assert_eq!(shown(nothing), None, "{nothing}");
        }
        assert_eq!(shown("<bash-input>ls</bash-input>"), same("!ls"));
        let command =
            "<command-message>review</command-message>\n<command-name>/review</command-name>";
        assert_eq!(shown(command), Some(("/review".into(), None)));
        let command = format!("{command}\n<command-args>the api </command-args>");
        assert_eq!(
            shown(&command),
            Some(("/review the api".into(), Some("the api".into())))
        );
        // Written about, not run.
        assert_eq!(
            shown("what is <command-name>x</command-name>?"),
            same("what is <command-name>x</command-name>?")
        );
    }

    #[test]
    fn a_glance_tells_folder_dates_branch_and_model() {
        let found = session(&[
            json!({"type": "mode", "mode": "x"}),
            user(1, "Fix the é\nplease"),
            text(5, "Done"),
        ])
        .glance()
        .unwrap();
        assert_eq!(found.title, "Fix the é");
        assert_eq!(found.folder, Path::new(FOLDER));
        assert_eq!(found.branch.as_deref(), Some("main"));
        assert_eq!(found.model.as_deref(), Some("claude-test-1"));
        assert_eq!(found.last_active - found.started_at, 4_000);
    }

    #[test]
    fn titles_given_later_win_until_taken_back() {
        let ai = json!({"type": "ai-title", "aiTitle": "Written"});
        let own = |title: &str| json!({"type": "custom-title", "customTitle": title});
        let first = user(1, "First");
        let title = |records: &[&Value]| {
            let records: Vec<Value> = records.iter().map(|record| (*record).clone()).collect();
            session(&records).title().unwrap()
        };
        assert_eq!(title(&[&first]), "First");
        assert_eq!(title(&[&first, &ai]), "Written");
        assert_eq!(title(&[&first, &own("Mine"), &ai]), "Mine");
        assert_eq!(title(&[&first, &own("Mine"), &ai, &own("")]), "Written");
    }

    #[test]
    fn sessions_without_a_conversation_are_left_out() {
        let clear = "<command-name>/clear</command-name>";
        let mut aside = user(1, "Look around");
        aside["isSidechain"] = json!(true);
        for nothing in [
            vec![],
            vec![json!({"type": "summary", "summary": "x"})],
            vec![user(1, clear)],
            vec![aside.clone(), {
                let mut answer = text(2, "ok");
                answer["isSidechain"] = json!(true);
                answer
            }],
        ] {
            assert_eq!(session(&nothing).glance(), None);
        }
        let answered = session(&[user(1, clear), text(2, "Hello")]);
        assert_eq!(answered.title().as_deref(), Some(UNTITLED));
        let mut elsewhere = user(1, "hi");
        elsewhere["cwd"] = json!("relative");
        assert_eq!(session(&[elsewhere]).glance(), None);
    }

    #[test]
    fn long_sessions_are_known_by_their_ends() {
        let filler = text(3, &"é".repeat(40_000));
        let mut records = vec![user(1, "x".repeat(150_000)), user(2, "Second")];
        records.extend(std::iter::repeat_n(filler, 4));
        records.push(json!({"type": "custom-title", "customTitle": "Named"}));
        records.push(text(9, "End"));
        let found = session(&records).glance().unwrap();
        assert_eq!(found.title, "Named");
        assert_eq!(found.last_active - found.started_at, 8_000);
        // The last message alone is longer than what is read first.
        records.push(text(12, &"y".repeat(200_000)));
        records.push(json!({"type": "last-prompt"}));
        let found = session(&records).glance().unwrap();
        assert_eq!(found.last_active - found.started_at, 11_000);
    }

    #[test]
    fn lines_that_make_no_sense_are_passed_over() {
        let good = format!("{}\n", user(1, "Hi"));
        let mut text = b"\n{\"type\":\"user\"\nnull\n[1]\n\xff\xfe\n".to_vec();
        text.extend(good.as_bytes());
        // Being written right now.
        let half = format!("{}", super::tests::text(2, "Never whole"));
        text.extend(&half.as_bytes()[..half.len() - 4]);
        let session = session_of(&text);
        assert_eq!(session.title().as_deref(), Some("Hi"));
        assert_eq!(session.count(), 1);
        assert_eq!(session.rows().len(), 1);
    }

    #[test]
    fn counting_goes_on_where_it_stopped() {
        let records = [
            user(1, "One"),
            text(2, "Two"),
            call(3, "t", "Bash", json!({"command": "ls"})),
            result(4, "t", "a \"type\":\"text\"", false, json!({"stdout": "a"})),
            text(5, "Three"),
        ];
        let session = session(&records);
        let first = count(&session.file.path, Tally::default()).unwrap();
        assert_eq!((first.messages, first.bytes), (3, session.file.size));
        let more = format!("{}\n", user(6, "Four"));
        let mut all = fs::read(&session.file.path).unwrap();
        all.extend(&more.as_bytes()[..20]);
        fs::write(&session.file.path, &all).unwrap();
        assert_eq!(count(&session.file.path, first).unwrap(), first);
        all.extend(&more.as_bytes()[20..]);
        fs::write(&session.file.path, &all).unwrap();
        let second = count(&session.file.path, first).unwrap();
        assert_eq!((second.messages, second.bytes), (4, all.len() as u64));
    }

    #[test]
    fn a_conversation_with_tools_and_edits() {
        let session = session(&[
            user(1, "Change it"),
            assistant(
                2,
                json!([{"type": "thinking", "thinking": "Hm"}, {"type": "thinking", "thinking": ""}]),
            ),
            call(3, "a", "Bash", json!({"command": "make"})),
            result(4, "a", "Exit code 2\nboom", true, json!("Error: x")),
            call(
                5,
                "b",
                "Edit",
                json!({"file_path": in_folder("a.rs"), "old_string": "x", "new_string": "y"}),
            ),
            result(
                6,
                "b",
                "ok",
                false,
                json!({"filePath": in_folder("a.rs"), "structuredPatch": [{"oldStart": 7,
                    "oldLines": 1, "newStart": 7, "newLines": 1, "lines": ["-x", "+y"]}]}),
            ),
            call(7, "c", "Read", json!({"file_path": in_folder("b.rs")})),
            text(8, "Done"),
        ]);
        let rows = session.rows();
        assert_eq!(rows.len(), 6);
        assert!(matches!(&rows[1], ItemBody::Reasoning { text, .. } if text == "Hm"));
        let ItemBody::Tool(failed) = &rows[2] else {
            panic!("a command")
        };
        assert_eq!(
            (failed.status, failed.exit_code, failed.output.as_str()),
            (ToolStatus::Failed, Some(2), "boom")
        );
        let ItemBody::Tool(edit) = &rows[3] else {
            panic!("an edit")
        };
        assert_eq!((&*edit.title, &*edit.changes[0].path), ("a.rs", "a.rs"));
        assert!(
            edit.changes[0]
                .patch
                .as_ref()
                .unwrap()
                .contains("@@ -7,1 +7,1 @@")
        );
        let ItemBody::Tool(open) = &rows[4] else {
            panic!("a call without a result")
        };
        assert_eq!(open.status, ToolStatus::Cancelled);
    }

    #[test]
    fn a_script_comes_back_with_the_calls_it_made() {
        let ran = json!({"code": "await read('b.rs')", "result": "[1]", "stdout": "one file",
            "stderr": "", "toolsUsed": ["Read"]});
        let mut inner = call(
            4,
            "toolu_cc_1",
            "Read",
            json!({"file_path": in_folder("b.rs")}),
        );
        inner["isVirtual"] = json!(true);
        let mut read = result(5, "toolu_cc_1", "", false, Value::Null);
        read["isVirtual"] = json!(true);
        read["hostContent"] = json!([{"type": "tool_result", "tool_use_id": "toolu_cc_1",
            "content": "fn main() {}"}]);
        let asked = json!({"code": "await read('b.rs')", "description": "Read a file"});
        let rows = session(&[
            user(1, "Go"),
            call(2, "s", "REPL", asked),
            result(3, "s", "[1]", false, ran),
            inner,
            read,
        ])
        .rows();
        let [_, ItemBody::Tool(script), ItemBody::Tool(read)] = &rows[..] else {
            panic!("{rows:?}")
        };
        assert_eq!(script.title, "Read a file");
        assert_eq!(script.input["code"], "await read('b.rs')");
        assert_eq!(
            (script.status, script.output.as_str()),
            (ToolStatus::Completed, "one file\n[1]")
        );
        assert_eq!(
            (read.status, read.output.as_str()),
            (ToolStatus::Completed, "fn main() {}")
        );
    }

    #[test]
    fn stops_steers_compactions_and_errors() {
        let steer = json!({"type": "attachment", "timestamp": stamp(3), "attachment":
            {"type": "queued_command", "commandMode": "prompt", "prompt": "And this"}});
        let notice = json!({"type": "attachment", "timestamp": stamp(3), "attachment":
            {"type": "queued_command", "commandMode": "task-notification", "prompt": "x"}});
        let mut summary = user(5, "This session is being continued");
        summary["isCompactSummary"] = json!(true);
        let mut error = assistant(6, json!([{"type": "text", "text": "API Error"}]));
        error["message"]["model"] = json!(SYNTHETIC);
        error["isApiErrorMessage"] = json!(true);
        let turns = session(&[
            user(1, "Go"),
            steer,
            notice,
            json!({"type": "system", "subtype": "compact_boundary", "timestamp": stamp(4),
                "compactMetadata": {"preTokens": 9, "postTokens": 2}}),
            summary,
            error,
            user(
                7,
                json!([{"type": "text", "text": "[Request interrupted by user]"}]),
            ),
            user(8, "Again"),
        ])
        .turns();
        assert_eq!(turns.len(), 2);
        assert!(turns[0].interrupted && !turns[1].interrupted);
        let rows: Vec<&ItemBody> = turns[0].rows.iter().map(|row| &row.body).collect();
        assert!(matches!(
            rows[1],
            ItemBody::User {
                state: MessageState::Read,
                ..
            }
        ));
        assert!(matches!(
            rows[2],
            ItemBody::Compacted {
                before: Some(9),
                after: Some(2),
                ..
            }
        ));
        assert!(
            matches!(rows[3], ItemBody::Notice { level: NoticeLevel::Error, text } if text == "API Error")
        );
        assert_eq!(rows.len(), 4);
    }

    #[test]
    fn what_was_taken_back_is_not_part_of_the_conversation() {
        let linked = |mut record: Value, name: u128, before: Option<u128>| {
            record["uuid"] = json!(uuid::Uuid::from_u128(name));
            record["parentUuid"] = json!(before.map(uuid::Uuid::from_u128));
            record
        };
        let turns = session(&[
            linked(user(1, "Start"), 1, None),
            linked(text(2, "Ok"), 2, Some(1)),
            linked(user(3, "Wrong"), 3, Some(2)),
            linked(text(4, "Taken back"), 4, Some(3)),
            linked(user(5, "Right"), 5, Some(2)),
            linked(text(6, "Good"), 6, Some(5)),
        ])
        .turns();
        let said: Vec<&str> = turns
            .iter()
            .flat_map(|turn| &turn.rows)
            .filter_map(|row| match &row.body {
                ItemBody::User { text, .. } | ItemBody::Assistant { text, .. } => Some(&**text),
                _ => None,
            })
            .collect();
        assert_eq!(said, ["Start", "Ok", "Right", "Good"]);
    }

    #[test]
    fn images_plans_lists_and_questions() {
        let image = json!([{"type": "text", "text": "See"}, {"type": "image", "source":
            {"type": "base64", "media_type": "image/png", "data": "aGk="}}]);
        let todo = |status: &str| json!({"todos": [{"content": "One", "status": status}]});
        let session = session(&[
            user(1, image),
            call(2, "a", "TodoWrite", todo("in_progress")),
            result(2, "a", "ok", false, json!({})),
            call(3, "b", "TodoWrite", todo("completed")),
            call(4, "c", "ExitPlanMode", json!({"plan": "# Plan"})),
            call(
                5,
                "d",
                "AskUserQuestion",
                json!({"questions": [
                {"header": "h", "question": "Which?", "options": [{"label": "A"}, {"label": "B"}]}]}),
            ),
            result(6, "d", "ok", false, json!({"answers": {"Which?": "B"}})),
        ]);
        assert_eq!(session.turns()[0].rows[0].images[0].data, b"hi");
        let rows = session.rows();
        assert_eq!(rows.len(), 4);
        let ItemBody::Todo { steps } = &rows[1] else {
            panic!("a list")
        };
        assert_eq!(steps[0].status, StepStatus::Done);
        assert!(matches!(&rows[2], ItemBody::Plan { markdown } if markdown == "# Plan"));
        let ItemBody::Answered { answers, .. } = &rows[3] else {
            panic!("an answer")
        };
        assert_eq!(answers["0"], ["B"]);
    }

    #[test]
    fn a_conversation_from_elsewhere_is_resumed_by_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let place = |folder: &str| dir.path().join(folder).join(format!("{ID}.jsonl"));
        let resume = |folder: &str| resume(dir.path(), ID, Path::new(folder));
        assert_eq!(
            resume("/work/my app"),
            ID,
            "Claude Code says that it is gone"
        );
        fs::create_dir_all(dir.path().join("-old-app")).unwrap();
        fs::write(place("-old-app"), "x").unwrap();
        assert_eq!(resume("/work/my app"), place("-old-app").to_str().unwrap());
        assert_eq!(resume("/old/app"), ID);
        fs::create_dir_all(dir.path().join("-work-my-app")).unwrap();
        fs::write(place("-work-my-app"), "x").unwrap();
        assert_eq!(resume("/work/my app"), ID);
    }

    #[test]
    fn other_files_are_no_sessions() {
        assert_eq!(id_of(ID), Some(ID));
        for other in ["agent-1", "", "11111111222243338444555555555555"] {
            assert_eq!(id_of(other), None);
        }
    }
}
