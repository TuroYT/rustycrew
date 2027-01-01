//! Conversations that Claude Code and Codex keep on disk, whoever started them.
//!
//! Everything here only reads. Files are read as streams: a transcript can be larger than
//! memory should hold, may be written to right now, and may hold lines that make no sense.

mod lines;
mod open;
mod story;
mod usage;
mod work;
pub use usage::{Cursor, Spent, UsageFile};

use crate::{Launch, claude, codex, process::is_ours};
pub(crate) use lines::Lines;
use rustycrew_proto::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
pub use story::{PastRow, PastTurn};
pub(crate) use story::{Place, Story};

/// Characters of a title taken from a message.
const TITLE_CHARS: usize = 100;

/// Where one agent keeps its conversations.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Source {
    driver: Driver,
    root: PathBuf,
}

/// One conversation on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFile {
    pub id: String,
    pub path: PathBuf,
    pub size: u64,
    pub modified: Millis,
}

/// What its beginning and its end tell about a conversation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Glance {
    pub folder: PathBuf,
    pub title: String,
    pub branch: Option<String>,
    pub model: Option<String>,
    pub started_at: Millis,
    /// Date of the last message.
    pub last_active: Millis,
}

/// How far the messages of a file are counted. Files only grow, so counting goes on from there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    pub messages: u32,
    pub bytes: u64,
}

/// A whole conversation, or its first message and its most recent part.
#[derive(Debug, Default)]
pub struct History {
    pub turns: Vec<PastTurn>,
    pub model: Option<String>,
}

/// How to go on with a conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Continuation {
    /// For [`crate::SessionSpec::resume`].
    pub resume: String,
    /// Another program has it open: only a copy can go on without harm.
    pub open_in: Option<SessionHolder>,
}

/// The variable that moves the folder of an account, and the name that folder has in the home
/// of the user without it. `None` for agents that keep their sign-in in a way of their own.
pub fn account_folder(driver: Driver) -> Option<(&'static str, &'static str)> {
    match driver {
        Driver::Claude => Some(("CLAUDE_CONFIG_DIR", ".claude")),
        Driver::Codex => Some(("CODEX_HOME", ".codex")),
        _ => None,
    }
}

impl Source {
    /// `None` for agents whose files are not known.
    pub fn of(launch: &Launch) -> Option<Self> {
        let (variable, folder) = account_folder(launch.driver)?;
        let named = match launch.env.get(variable) {
            Some(named) => Some(PathBuf::from(named)),
            None => std::env::var_os(variable).map(PathBuf::from),
        };
        let root = named
            .filter(|path| path.is_absolute())
            .or_else(|| Some(std::env::home_dir()?.join(folder)))?;
        let driver = launch.driver;
        Some(Self { driver, root })
    }

    /// The folder of the account: its sign-in, its configuration and its conversations.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Every conversation, the one used last first.
    pub fn files(&self) -> Vec<SessionFile> {
        let mut files = Vec::new();
        match self.driver {
            Driver::Claude => {
                for folder in entries(&self.root.join("projects")) {
                    collect(&folder, 0, claude::history::id_of, &mut files);
                }
            }
            Driver::Codex => {
                let folder = self.root.join("sessions");
                collect(&folder, 3, codex::history::id_of, &mut files);
            }
            _ => {}
        }
        files.sort_by(|a, b| {
            let key = |file: &SessionFile| (file.modified, file.size);
            key(b).cmp(&key(a)).then_with(|| a.path.cmp(&b.path))
        });
        // One that moved with its folder is there twice.
        let mut seen = std::collections::HashSet::new();
        files.retain(|file| seen.insert(file.id.clone()));
        files
    }

    /// Titles that the user gave, for agents that keep them apart. By conversation.
    pub fn names(&self) -> HashMap<String, String> {
        match self.driver {
            Driver::Codex => codex::history::names(&self.root),
            _ => HashMap::new(),
        }
    }

    /// `None` when nothing was said in it, or when an agent held it with itself.
    pub fn glance(&self, file: &SessionFile) -> io::Result<Option<Glance>> {
        match self.driver {
            Driver::Claude => claude::history::glance(file),
            _ => codex::history::glance(file),
        }
    }

    /// Counts what was added since `tally`.
    pub fn count(&self, file: &SessionFile, tally: Tally) -> io::Result<Tally> {
        match self.driver {
            Driver::Claude => claude::history::count(&file.path, tally),
            _ => codex::history::count(&file.path, tally),
        }
    }

    /// One conversation, by its id.
    pub fn file(&self, id: &str) -> Option<SessionFile> {
        // Ids are compared, never made into a path.
        self.files().into_iter().find(|file| file.id == id)
    }

    /// Reads the turns that began at `since` or later. Paths are shown relative to `folder`,
    /// and `trim` makes each row as short as the caller stores it.
    pub fn read(
        &self,
        file: &SessionFile,
        folder: &Path,
        since: Millis,
        trim: &dyn Fn(&mut ItemBody),
    ) -> io::Result<History> {
        let story = Story::new(trim, since);
        match self.driver {
            Driver::Claude => claude::history::read(&file.path, folder, story),
            _ => codex::history::read(&file.path, folder, story),
        }
    }

    /// Conversations that another program has open at this moment, as far as the agent or the
    /// system tells. The agents that run here do not count.
    pub fn open(&self) -> HashMap<String, SessionHolder> {
        match self.driver {
            Driver::Claude => open::claude(&self.root.join("sessions"), is_ours),
            #[cfg(target_os = "linux")]
            Driver::Codex => open::codex(&self.root.join("sessions"), is_ours),
            _ => HashMap::new(),
        }
    }

    /// How an agent started in `folder` goes on with a conversation that may have begun
    /// elsewhere.
    pub fn continuation(&self, id: &str, folder: &Path) -> Continuation {
        let resume = match self.driver {
            Driver::Claude => claude::history::resume(&self.root.join("projects"), id, folder),
            _ => id.to_owned(),
        };
        let open_in = self.open().remove(id);
        Continuation { resume, open_in }
    }
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten();
    entries.flatten().map(|entry| entry.path()).collect()
}

/// The conversations `depth` folders below `folder`.
fn collect(
    folder: &Path,
    depth: usize,
    id_of: fn(&str) -> Option<&str>,
    files: &mut Vec<SessionFile>,
) {
    if depth > 0 {
        for folder in entries(folder) {
            collect(&folder, depth - 1, id_of, files);
        }
        return;
    }
    for path in entries(folder) {
        let is_transcript = path.extension().is_some_and(|kind| kind == "jsonl");
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        let Some(id) = stem.filter(|_| is_transcript).and_then(id_of) else {
            continue;
        };
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.is_file() && meta.len() > 0 {
            files.push(SessionFile {
                id: id.to_owned(),
                size: meta.len(),
                modified: modified(&meta),
                path,
            });
        }
    }
}

fn modified(meta: &fs::Metadata) -> Millis {
    let time = meta.modified().ok();
    let since = time.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    since.map_or(0, |since| {
        Millis::try_from(since.as_millis()).unwrap_or(Millis::MAX)
    })
}

/// The canonical form of ids, which no other file in these folders has.
pub(crate) fn is_uuid(text: &str) -> bool {
    text.len() == 36 && uuid::Uuid::try_parse(text).is_ok()
}

pub(crate) fn date(record: &Value) -> Option<Millis> {
    let date: jiff::Timestamp = record["timestamp"].as_str()?.parse().ok()?;
    Some(date.as_millisecond())
}

/// The first line of a message that says something.
pub(crate) fn title(text: &str) -> Option<String> {
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    Some(claude::one_line(line, TITLE_CHARS))
}

/// `text` without the block `<name …>…</name>` it begins with.
pub(crate) fn without_block<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let rest = text.strip_prefix('<')?.strip_prefix(name)?;
    if !rest.starts_with(['>', ' ', '\n']) {
        return None;
    }
    let end = format!("</{name}>");
    let at = rest.find(&end)?;
    Some(rest[at + end.len()..].trim_start())
}

/// An image that a message holds as text, `data` being base64.
pub(crate) fn image(mime: &str, data: &str) -> Option<crate::PromptImage> {
    use base64::{Engine, prelude::BASE64_STANDARD};
    let known = matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    );
    let data = BASE64_STANDARD.decode(data).ok().filter(|_| known)?;
    (!data.is_empty() && data.len() <= MAX_ATTACHMENT_BYTES).then(|| crate::PromptImage {
        mime: mime.to_owned(),
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_taken_off_whole() {
        assert_eq!(without_block("<a>x</a>\n rest", "a"), Some("rest"));
        assert_eq!(without_block("<a b=\"c\">x</a>", "a"), Some(""));
        assert_eq!(without_block("<ab>x</ab>", "a"), None);
        assert_eq!(without_block("<a>never closed", "a"), None);
        assert_eq!(without_block("x<a>y</a>", "a"), None);
    }

    #[test]
    fn titles_are_one_line() {
        assert_eq!(title("\n \n  Fix   it\nnow").as_deref(), Some("Fix it"));
        assert_eq!(title(" \n"), None);
        let long = title(&"é".repeat(TITLE_CHARS + 1)).unwrap();
        assert_eq!(long.chars().count(), TITLE_CHARS);
        let fits = "é".repeat(TITLE_CHARS);
        assert_eq!(title(&fits), Some(fits));
    }

    #[test]
    fn only_images_that_can_be_shown_are_kept() {
        assert_eq!(image("image/png", "aGk=").unwrap().data, b"hi");
        assert!(image("image/png", "not base64!").is_none());
        assert!(image("image/png", "").is_none());
        assert!(image("application/pdf", "aGk=").is_none());
    }

    #[test]
    fn dates() {
        let of = |text: &str| date(&serde_json::json!({ "timestamp": text }));
        assert_eq!(of("1970-01-01T00:00:01.5Z"), Some(1500));
        assert_eq!(of("yesterday"), None);
        assert_eq!(date(&Value::Null), None);
    }
}
