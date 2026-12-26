//! Conversations kept on disk, so that a new process can resume them.
//!
//! They live in `$RUSTYCREW_FAKE_HOME`, else in a folder of the system's temp folder.

use serde_json::{Value, json};
use std::{
    fs,
    hash::{BuildHasher, Hasher, RandomState},
    path::PathBuf,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub id: String,
    /// Everything the user said, oldest first.
    pub prompts: Vec<String>,
    pub cost: f64,
    pub output_tokens: u64,
}

/// Where Claude Code keeps its transcripts.
fn projects() -> Option<PathBuf> {
    let own = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let own = own.or_else(|| Some(PathBuf::from(std::env::var_os(home)?).join(".claude")));
    Some(own?.join("projects"))
}

impl Session {
    pub fn new() -> Self {
        Self {
            id: new_id(),
            ..Self::default()
        }
    }

    pub fn load(id: &str) -> Option<Self> {
        let data: Value = serde_json::from_slice(&fs::read(path(id)?).ok()?).ok()?;
        Some(Self {
            id: id.to_owned(),
            prompts: data["prompts"]
                .as_array()?
                .iter()
                .filter_map(|prompt| prompt.as_str().map(str::to_owned))
                .collect(),
            cost: data["cost"].as_f64()?,
            output_tokens: data["output_tokens"].as_u64()?,
        })
    }

    /// A conversation from a transcript of Claude Code. It is found as Claude Code does: by
    /// its id in the folder named after the current one, or by the path of the file.
    pub fn from_transcript(target: &str) -> Option<Self> {
        let file = if target.ends_with(".jsonl") {
            PathBuf::from(target)
        } else {
            let folder: String = std::env::current_dir()
                .ok()?
                .to_str()?
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect();
            projects()?.join(folder).join(format!("{target}.jsonl"))
        };
        let text = fs::read_to_string(&file).ok()?;
        let records = text
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok());
        Some(Self {
            id: file.file_stem()?.to_str()?.to_owned(),
            prompts: records
                .filter(|record| record["type"] == "user")
                .filter_map(|record| Some(record["message"]["content"].as_str()?.to_owned()))
                .collect(),
            ..Self::default()
        })
    }

    /// The same conversation under a new id.
    pub fn fork(self) -> Self {
        Self {
            id: new_id(),
            ..self
        }
    }

    pub fn save(&self) {
        let data = json!({
            "prompts": self.prompts,
            "cost": self.cost,
            "output_tokens": self.output_tokens,
        });
        let saved = path(&self.id)
            .ok_or("invalid id".to_owned())
            .and_then(|path| {
                let folder = path.parent().map_or(Ok(()), fs::create_dir_all);
                folder
                    .and_then(|()| fs::write(&path, data.to_string()))
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = saved {
            eprintln!("could not save the conversation: {error}");
        }
    }
}

fn path(id: &str) -> Option<PathBuf> {
    let safe = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    safe.then(|| home().join(format!("{id}.json")))
}

pub fn home() -> PathBuf {
    std::env::var_os("RUSTYCREW_FAKE_HOME").map_or_else(
        || std::env::temp_dir().join("rustycrew-fake-agent"),
        PathBuf::from,
    )
}

/// Leaves a file named after this process in `$RUSTYCREW_FAKE_PIDS`, for tests that check
/// that no agent outlives its server.
pub fn record_process() {
    let Some(folder) = std::env::var_os("RUSTYCREW_FAKE_PIDS").map(PathBuf::from) else {
        return;
    };
    let file = folder.join(std::process::id().to_string());
    if let Err(error) = fs::create_dir_all(folder).and_then(|()| fs::write(file, "")) {
        eprintln!("could not record this process: {error}");
    }
}

/// A random UUID.
pub fn new_id() -> String {
    let random = || RandomState::new().build_hasher().finish();
    let (high, low) = (random(), random());
    format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        high >> 32,
        high >> 16 & 0xffff,
        high & 0xfff,
        low >> 48 & 0xfff,
        low & 0xffff_ffff_ffff
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_look_like_uuids_and_differ() {
        let (a, b) = (new_id(), new_id());
        assert_eq!(a.len(), 36);
        assert_ne!(a, b);
    }

    #[test]
    fn unsafe_ids_have_no_path() {
        assert!(path("").is_none());
        assert!(path("../secret").is_none());
        assert!(path(&new_id()).is_some());
        assert_eq!(Session::load("no-such-session"), None);
    }
}
