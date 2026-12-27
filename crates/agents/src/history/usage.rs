//! How many tokens the conversations on disk used, request by request.
//!
//! Only counts, models, ids and dates are taken from a line: what was said is skipped by the
//! parser and never kept, not even in an error.

use super::{Lines, Source};
use memchr::memmem;
use rustycrew_proto::{Driver, Millis, TokenUsage};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

/// Nothing was said to an agent before 2020: an older date is a broken one.
const EARLIEST: Millis = 1_577_836_800_000;
/// No request uses more. A larger number is nonsense that would spoil every total.
const MOST_TOKENS: u64 = 1_000_000_000_000;
/// A fork copies the history of its parent at once; its own first request takes longer.
const FORK_GAP: Millis = 1_000;
/// Stands for a model in messages that Claude Code writes itself.
const SYNTHETIC: &str = "<synthetic>";

/// What one request used.
#[derive(Clone, Debug, PartialEq)]
pub struct Spent {
    /// The same request has the same key wherever it is written, so it counts once.
    pub key: String,
    pub at: Millis,
    pub model: String,
    /// The conversation it was made in; subagents have that of their parent.
    pub session: String,
    pub usage: TokenUsage,
    /// It ended an answer to the person.
    pub turn: bool,
}

/// A file with usage in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageFile {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Millis,
}

/// How far a file is read, and what has to be remembered to go on from there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cursor {
    /// Bytes up to the end of the last whole line that was read.
    pub offset: u64,
    codex: Codex,
}

impl Source {
    /// Every file that may tell of usage, those of subagents and of workflows too. The newest
    /// come first. Links are not followed.
    pub fn usage_files(&self) -> Vec<UsageFile> {
        let mut files = Vec::new();
        match self.driver {
            Driver::Claude => walk(&self.root.join("projects"), 0, &mut files),
            Driver::Codex => {
                walk(&self.root.join("sessions"), 0, &mut files);
                walk(&self.root.join("archived_sessions"), 0, &mut files);
            }
            _ => {}
        }
        files.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.path.cmp(&b.path)));
        files
    }

    /// Reads on from `cursor` until about `most` requests were found. The second value tells
    /// whether there is more to read.
    pub fn usage(
        &self,
        path: &Path,
        cursor: &mut Cursor,
        most: usize,
    ) -> io::Result<(Vec<Spent>, bool)> {
        let stem = path.file_name().and_then(|name| name.to_str());
        let stem = stem.and_then(|name| name.split('.').next()).unwrap_or("");
        if path.extension().is_some_and(|kind| kind == "zst") {
            // There is no going on in the middle of a compressed file: all of it, at once.
            let file = BufReader::new(fs::File::open(path)?);
            let decoder =
                ruzstd::decoding::StreamingDecoder::new(file).map_err(io::Error::other)?;
            let mut lines = Lines::of(BufReader::new(decoder));
            *cursor = Cursor::default();
            return self.parse(&mut lines, stem, cursor, usize::MAX);
        }
        let mut lines = Lines::open(path, cursor.offset)?;
        let found = self.parse(&mut lines, stem, cursor, most)?;
        cursor.offset = lines.read();
        Ok(found)
    }

    fn parse<R: BufRead>(
        &self,
        lines: &mut Lines<R>,
        stem: &str,
        cursor: &mut Cursor,
        most: usize,
    ) -> io::Result<(Vec<Spent>, bool)> {
        let mut found = Vec::new();
        let claude = self.driver == Driver::Claude;
        let marks: &[&str] = if claude {
            &["\"usage\""]
        } else {
            &["\"token_count\"", "\"turn_context\"", "\"session_meta\""]
        };
        let marks: Vec<_> = marks.iter().map(memmem::Finder::new).collect();
        while found.len() < most {
            let Some(line) = lines.next()? else {
                return Ok((found, false));
            };
            // Half written: it is read again once it is whole.
            if !line.ends_with(b"\n") {
                return Ok((found, false));
            }
            if !marks.iter().any(|mark| mark.find(line).is_some()) {
                continue;
            }
            if claude {
                claude_line(line, stem, &mut found);
            } else {
                cursor.codex.line(line, stem, &mut found);
            }
        }
        Ok((found, true))
    }
}

fn walk(folder: &Path, depth: u8, files: &mut Vec<UsageFile>) {
    // Projects, conversations, subagents, workflows: no layout goes this deep.
    if depth > 8 {
        return;
    }
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            walk(&path, depth + 1, files);
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !kind.is_file() || !(name.ends_with(".jsonl") || name.ends_with(".jsonl.zst")) {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            files.push(UsageFile {
                size: meta.len(),
                modified: super::modified(&meta),
                path,
            });
        }
    }
}

fn date(text: Option<&str>) -> Option<Millis> {
    let date: jiff::Timestamp = text?.parse().ok()?;
    Some(date.as_millisecond()).filter(|at| *at >= EARLIEST)
}

#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    #[serde(rename = "sessionId")]
    session: Option<String>,
    #[serde(rename = "requestId")]
    request: Option<String>,
    #[serde(rename = "isSidechain")]
    sidechain: Option<bool>,
    #[serde(rename = "costUSD")]
    cost: Option<f64>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    stop_reason: Option<String>,
    usage: Option<ClaudeUsage>,
}

#[derive(Deserialize)]
struct ClaudeUsage {
    #[serde(flatten)]
    counts: ClaudeCounts,
    iterations: Option<Vec<Iteration>>,
}

#[derive(Deserialize)]
struct Iteration {
    #[serde(rename = "type")]
    kind: Option<String>,
    model: Option<String>,
    #[serde(flatten)]
    counts: ClaudeCounts,
}

#[derive(Deserialize)]
struct ClaudeCounts {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
}

impl ClaudeCounts {
    fn usage(&self, cost: Option<f64>) -> TokenUsage {
        let count = |value: Option<u64>| value.unwrap_or(0).min(MOST_TOKENS);
        TokenUsage {
            input: count(self.input_tokens),
            output: count(self.output_tokens),
            cache_read: count(self.cache_read_input_tokens),
            cache_write: count(self.cache_creation_input_tokens),
            cost_usd: cost.filter(|cost| cost.is_finite() && *cost >= 0.0),
        }
    }
}

/// One message is written once per part of its content, and again while it streams: all have
/// its id, and the one with the largest counts is the whole request.
fn claude_line(line: &[u8], stem: &str, found: &mut Vec<Spent>) {
    let Ok(line) = serde_json::from_slice::<ClaudeLine>(line) else {
        return;
    };
    let (Some("assistant"), Some(message)) = (line.kind.as_deref(), line.message) else {
        return;
    };
    let (Some(at), Some(usage)) = (date(line.timestamp.as_deref()), message.usage) else {
        return;
    };
    let Some(model) = message.model.filter(|model| !model.is_empty()) else {
        return;
    };
    let Some(id) = message.id.or(line.request).filter(|id| !id.is_empty()) else {
        return;
    };
    if model == SYNTHETIC {
        return;
    }
    let session = line.session.unwrap_or_else(|| stem.to_owned());
    let turn = line.sidechain != Some(true) && message.stop_reason.as_deref() == Some("end_turn");
    // Calls of an advisor run on another model, and only show among the iterations.
    for (index, one) in usage.iterations.into_iter().flatten().enumerate() {
        let Some(model) = one
            .model
            .filter(|_| one.kind.as_deref() == Some("advisor_message"))
        else {
            continue;
        };
        found.push(Spent {
            key: format!("{id}:advisor:{index}"),
            at,
            model,
            session: session.clone(),
            usage: one.counts.usage(None),
            turn: false,
        });
    }
    let usage = usage.counts.usage(line.cost);
    if usage.total() > 0 || turn {
        found.push(Spent {
            key: id,
            at,
            model,
            session,
            usage,
            turn,
        });
    }
}

/// Codex's `TokenUsage`, as written in its rollout files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Counts {
    input_tokens: u64,
    cached_input_tokens: u64,
    cache_write_input_tokens: u64,
    output_tokens: u64,
    total_tokens: Option<u64>,
}

impl Counts {
    fn total(&self) -> u64 {
        self.total_tokens
            .unwrap_or_else(|| self.input_tokens.saturating_add(self.output_tokens))
    }

    fn all(&self) -> [u64; 5] {
        [
            self.input_tokens,
            self.cached_input_tokens,
            self.cache_write_input_tokens,
            self.output_tokens,
            self.total(),
        ]
    }

    fn is_sound(&self) -> bool {
        let cached = self
            .cached_input_tokens
            .saturating_add(self.cache_write_input_tokens);
        cached <= self.input_tokens
            && self.total() >= self.input_tokens.saturating_add(self.output_tokens)
            && self.all().iter().all(|count| *count <= MOST_TOKENS)
    }

    fn plus(&self, other: &Self) -> Self {
        Self {
            input_tokens: self.input_tokens + other.input_tokens,
            cached_input_tokens: self.cached_input_tokens + other.cached_input_tokens,
            cache_write_input_tokens: self.cache_write_input_tokens
                + other.cache_write_input_tokens,
            output_tokens: self.output_tokens + other.output_tokens,
            total_tokens: Some(self.total() + other.total()),
        }
    }
}

#[derive(Deserialize)]
struct CodexLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    payload: Option<Payload>,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<String>,
    session_id: Option<String>,
    model: Option<String>,
    forked_from_id: Option<serde_json::Value>,
    source: Option<serde_json::Value>,
    info: Option<Info>,
}

#[derive(Deserialize)]
struct Info {
    last_token_usage: Option<Counts>,
    total_token_usage: Option<Counts>,
}

/// What has to be remembered of the lines above: a count names no model, and tells how much
/// the whole conversation used beside what the last request did.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Codex {
    session: String,
    model: String,
    seen_meta: bool,
    previous: Option<Counts>,
    last: Option<Counts>,
    /// The date and counts of the request a restarted counter began with.
    restart: Option<(Millis, Counts)>,
    /// Set while the copy of a parent's history is passed over: the date of its last line.
    copying: Option<Millis>,
    turn: bool,
}

impl Codex {
    fn line(&mut self, line: &[u8], stem: &str, found: &mut Vec<Spent>) {
        let Ok(line) = serde_json::from_slice::<CodexLine>(line) else {
            return;
        };
        let Some(payload) = line.payload else { return };
        let at = date(line.timestamp.as_deref());
        match line.kind.as_deref() {
            // Only the first one is of this conversation: forks copy those of their parents.
            Some("session_meta") if !self.seen_meta => {
                self.seen_meta = true;
                let spawned = payload.source.as_ref().is_some_and(|source| {
                    source["subagent"]["thread_spawn"]["parent_thread_id"].is_string()
                });
                if payload.forked_from_id.is_some_and(|id| id.is_string()) || spawned {
                    self.copying = at;
                }
                self.session = payload.id.or(payload.session_id).unwrap_or_default();
            }
            Some("turn_context") => {
                self.turn = true;
                if let Some(model) = payload.model {
                    self.model = model;
                }
            }
            _ if payload.kind.as_deref() == Some("token_count") => {
                if let (Some(at), Some(info)) = (at, payload.info) {
                    self.count(at, info, stem, found);
                }
            }
            _ => {}
        }
    }

    fn count(&mut self, at: Millis, info: Info, stem: &str, found: &mut Vec<Spent>) {
        if self.model.is_empty() {
            return;
        }
        let sound = |counts: &Counts| counts.is_sound();
        let last = info.last_token_usage.filter(sound);
        let total = info.total_token_usage.filter(sound);
        if let Some(anchor) = self.copying {
            if at - anchor < FORK_GAP {
                // Billed in the parent already, but it says where this one's counter starts.
                self.copying = Some(at);
                if info.total_token_usage.is_some() {
                    self.previous = total.or(self.previous);
                } else if let Some(last) = last.filter(|last| self.last != Some(*last)) {
                    self.previous = Some(self.previous.unwrap_or_default().plus(&last));
                }
                self.last = last;
                return;
            }
            self.copying = None;
            self.last = None;
        }
        let previous = self.previous;
        if let Some(total) = total {
            self.previous = Some(total);
            if total.input_tokens + total.output_tokens == 0 {
                self.restart = None;
            }
        }
        let has_total = info.total_token_usage.is_some();
        let Some(last) = last.filter(|_| !has_total || total.is_some()) else {
            return;
        };
        // No request: it only tells the size of the context.
        if last.input_tokens + last.output_tokens == 0 {
            self.last = None;
            return;
        }
        // Said again.
        if total.is_some() && previous.map(|p| p.all()) == total.map(|t| t.all()) {
            return;
        }
        if last.total() != last.input_tokens + last.output_tokens {
            return;
        }
        if let Some(total) = total {
            // A conversation that another process goes on with counts from zero again.
            let restarted = total.all() == last.all();
            if restarted && self.restart == Some((at, last)) {
                self.previous = previous;
                return;
            }
            let before = previous.unwrap_or_default();
            let mut parts = total.all().into_iter().zip(before.all()).zip(last.all());
            let adds_up = parts.all(|((total, before), last)| match previous {
                Some(_) => total.checked_sub(before) == Some(last),
                None => total >= last,
            });
            if !restarted && !adds_up {
                return;
            }
            if restarted {
                self.restart = Some((at, last));
            }
        } else {
            if self.last == Some(last) {
                return;
            }
            self.previous = Some(previous.unwrap_or_default().plus(&last));
        }
        self.last = Some(last);
        let session = if self.session.is_empty() {
            stem
        } else {
            &self.session
        };
        let [input, cached, written, output, _] = last.all();
        found.push(Spent {
            key: format!("codex:{session}:{at}:{input}:{cached}:{output}"),
            at,
            model: self.model.clone(),
            session: session.to_owned(),
            usage: TokenUsage {
                input: input - cached - written,
                output,
                cache_read: cached,
                cache_write: written,
                cost_usd: None,
            },
            turn: std::mem::take(&mut self.turn),
        });
    }
}

#[cfg(test)]
mod tests;
