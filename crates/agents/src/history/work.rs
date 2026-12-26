//! What one member of a workflow wrote and did, from the file its agent keeps.

use super::{Source, Story};
use crate::claude;
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::*;
use std::{
    io,
    path::{Path, PathBuf},
};

impl Source {
    /// The file belongs to this agent. The path was given by the agent, and an agent can be
    /// talked into naming any file.
    fn own(&self, file: &Path) -> io::Result<PathBuf> {
        let root = canonicalize(self.root.join("projects"))?;
        let file = canonicalize(file)?;
        let name = file.file_name().and_then(|name| name.to_str());
        let is_transcript =
            name.is_some_and(|name| name.starts_with("agent-") && name.ends_with(".jsonl"));
        if self.driver == Driver::Claude && is_transcript && file.starts_with(&root) {
            return Ok(file);
        }
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "this file does not belong to the agent",
        ))
    }

    /// Reads the work of a member from the row with this ordinal on. `open` tells that the
    /// member is still at it. Paths are shown relative to `folder`, and `trim` makes each row
    /// as short as the caller sends it.
    pub fn work(
        &self,
        file: &Path,
        folder: &Path,
        member: &CrewId,
        from: i64,
        open: bool,
        trim: &dyn Fn(&mut ItemBody),
    ) -> io::Result<CrewWork> {
        let file = self.own(file)?;
        let story = claude::history::work(&file, folder, Story::new(trim, Millis::MIN))?;
        let (prompt, rows) = story.rows();
        let first = rows.first().map_or(0, |(ordinal, _)| *ordinal);
        let name = format!("{}/{}", member.row, member.index.unwrap_or_default());
        let items = rows.into_iter().filter(|(ordinal, _)| *ordinal >= from);
        let items = items.map(|(ordinal, row)| {
            let mut item = Item {
                id: format!("{name}/{ordinal}").into(),
                turn_id: None,
                parent_id: None,
                ordinal,
                created_at: row.at,
                ended_at: (!row.body.is_open()).then_some(row.ended_at),
                body: row.body,
            };
            if !open {
                item.close(row.ended_at);
            }
            item
        });
        Ok(CrewWork {
            prompt,
            items: items.collect(),
            // Row 0 is the prompt.
            cut: first > from.max(1),
            open,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn record(kind: &str, second: u32, content: serde_json::Value) -> String {
        let message = json!({ "role": kind, "content": content, "model": "claude-opus-5-6" });
        let record = json!({
            "type": kind, "isSidechain": true, "agentId": "a1", "message": message,
            "timestamp": format!("2026-12-26T10:00:{second:02}.000Z"),
        });
        format!("{record}\n")
    }

    struct Place {
        home: tempfile::TempDir,
        source: Source,
    }

    impl Place {
        fn new() -> Self {
            let home = tempfile::tempdir().unwrap();
            let root = home.path().join("config");
            fs::create_dir_all(root.join("projects/p/s/subagents/workflows/wf_1")).unwrap();
            let driver = Driver::Claude;
            Self {
                source: Source { driver, root },
                home,
            }
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let path = self.home.path().join(name);
            fs::write(&path, text).unwrap();
            path
        }

        fn read(&self, file: &Path, from: i64, open: bool) -> io::Result<CrewWork> {
            let member = CrewId {
                row: "row".into(),
                index: Some(3),
            };
            let folder = Path::new("/work");
            self.source.work(file, folder, &member, from, open, &|_| {})
        }
    }

    const FILE: &str = "config/projects/p/s/subagents/workflows/wf_1/agent-a1.jsonl";

    #[test]
    fn the_work_of_a_member_grows_with_its_file() {
        let place = Place::new();
        let call = json!([{ "type": "tool_use", "id": "t1", "name": "Bash",
            "input": { "command": "ls" } }]);
        let begun = [
            record("user", 0, "Look around".into()),
            record(
                "assistant",
                2,
                json!([{ "type": "text", "text": "I look." }]),
            ),
            record("assistant", 3, call),
        ]
        .concat();
        // The last line is being written.
        let file = place.write(FILE, &format!("{begun}{{\"type\":\"us"));
        let work = place.read(&file, 0, true).unwrap();
        assert_eq!(work.prompt.as_deref(), Some("Look around"));
        assert!(work.open && !work.cut);
        let ids: Vec<_> = work.items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, ["row/3/1", "row/3/2"]);
        assert!(work.items[1].body.is_open() && work.items[1].ended_at.is_none());

        let result = json!([{ "type": "tool_result", "tool_use_id": "t1", "content": "a" }]);
        let more = record("user", 5, result);
        let file = place.write(FILE, &format!("{begun}{more}"));
        let work = place.read(&file, 2, true).unwrap();
        assert_eq!((work.items.len(), work.items[0].ordinal), (1, 2));
        assert!(!work.items[0].body.is_open() && !work.cut);

        // One that was stopped has nothing going on.
        let file = place.write(FILE, &begun);
        let work = place.read(&file, 0, false).unwrap();
        assert!(!work.items[1].body.is_open() && !work.open);
        let empty = place.write(FILE, "");
        assert_eq!(place.read(&empty, 0, false).unwrap(), CrewWork::default());
    }

    #[test]
    fn only_transcripts_of_the_agent_are_read() {
        let place = Place::new();
        let secret = place.write("agent-a1.jsonl", &record("user", 0, "secret".into()));
        assert!(place.read(&secret, 0, false).is_err(), "elsewhere");
        let winding = place
            .home
            .path()
            .join("config/projects/../../agent-a1.jsonl");
        assert!(place.read(&winding, 0, false).is_err(), "a way out");
        let other = place.write("config/projects/p/session.jsonl", "");
        assert!(place.read(&other, 0, false).is_err(), "not a member");
        assert!(place.read(Path::new(FILE), 0, false).is_err(), "missing");
        #[cfg(unix)]
        {
            let link = place.home.path().join(FILE);
            std::os::unix::fs::symlink(&secret, &link).unwrap();
            assert!(place.read(&link, 0, false).is_err(), "a link out");
        }
        let codex = Source {
            driver: Driver::Codex,
            ..place.source.clone()
        };
        assert!(codex.own(&secret).is_err());
    }
}
