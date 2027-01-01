//! Builders shared by the integration tests.
#![allow(dead_code)]

use rustycrew_proto::*;
use rustycrew_store::Store;
use std::path::PathBuf;
use tempfile::TempDir;

pub struct Fixture {
    pub dir: TempDir,
    pub store: Store,
}

impl Fixture {
    pub fn path(&self) -> PathBuf {
        self.dir.path().join("rustycrew.sqlite")
    }
}

pub fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Store::open(&dir.path().join("rustycrew.sqlite")).expect("open");
    Fixture { dir, store }
}

/// A fixture with project `p` and thread `t` already saved.
pub async fn with_thread() -> Fixture {
    let fx = fixture();
    fx.store
        .project_save(&project("p", "/work/p"))
        .await
        .expect("project");
    fx.store
        .thread_save(&thread("t", "p"))
        .await
        .expect("thread");
    fx
}

pub fn config() -> RunConfig {
    RunConfig {
        agent: "claude".into(),
        model: Some("opus".into()),
        effort: None,
        mode: PermissionMode::Supervised,
        plan: false,
        options: Default::default(),
    }
}

pub fn project(id: &str, path: &str) -> Project {
    Project {
        id: id.into(),
        name: format!("Project {id}"),
        path: path.into(),
        is_git: true,
        default_branch: Some("main".into()),
        missing: false,
        position: 0,
        pinned: false,
        created_at: 1_000,
        default_config: Some(config()),
        default_workspace: Some(WorkspaceKind::Worktree),
        scratch: false,
        agent_browser: Some(AgentBrowser::General),
        actions: vec![ProjectAction {
            name: "test".into(),
            command: "cargo test".into(),
            on_worktree: true,
            ..ProjectAction::default()
        }],
    }
}

pub fn thread(id: &str, project: &str) -> Thread {
    let workspace = Workspace {
        kind: WorkspaceKind::Local,
        path: "/work/p".into(),
        branch: None,
        base_branch: None,
        borrowed: false,
    };
    Thread::new(
        id.into(),
        project.into(),
        format!("Thread {id}"),
        config(),
        workspace,
        1_000,
    )
}

pub fn turn(thread: &str, id: &str, ordinal: u32) -> Turn {
    Turn {
        id: id.into(),
        thread_id: thread.into(),
        ordinal,
        status: TurnStatus::Completed,
        error: None,
        failure: None,
        config: config(),
        started_at: 2_000 + i64::from(ordinal),
        ended_at: Some(3_000 + i64::from(ordinal)),
        usage: None,
        checkpoint: Checkpoint::Unavailable,
    }
}

pub fn item(id: &str, turn: Option<&str>, ordinal: i64, body: ItemBody) -> Item {
    Item {
        id: id.into(),
        turn_id: turn.map(Into::into),
        parent_id: None,
        ordinal,
        created_at: 4_000 + ordinal,
        ended_at: Some(4_500 + ordinal),
        body,
    }
}

pub fn user(id: &str, turn: Option<&str>, ordinal: i64, text: &str) -> Item {
    item(
        id,
        turn,
        ordinal,
        ItemBody::User {
            text: text.into(),
            attachments: Vec::new(),
            comments: Vec::new(),
            fresh: false,
            state: MessageState::Sent,
        },
    )
}

pub fn assistant(id: &str, turn: Option<&str>, ordinal: i64, text: &str, streaming: bool) -> Item {
    item(
        id,
        turn,
        ordinal,
        ItemBody::Assistant {
            text: text.into(),
            streaming,
        },
    )
}

pub fn tool(id: &str, turn: Option<&str>, ordinal: i64, status: ToolStatus) -> Item {
    item(
        id,
        turn,
        ordinal,
        ItemBody::Tool(ToolCall {
            status,
            input: serde_json::json!({"command": "ls"}),
            output: "out".into(),
            ..ToolCall::new("Bash", ToolKind::Command, "ls")
        }),
    )
}

pub fn compacted() -> ItemBody {
    ItemBody::Compacted {
        state: CompactState::Done,
        before: Some(90_000),
        after: Some(12_000),
        reason: None,
    }
}

pub fn attachment(id: &str) -> Attachment {
    Attachment {
        id: id.into(),
        name: format!("{id}.png"),
        mime: "image/png".into(),
        size: 12,
    }
}

pub fn ids(items: &[Item]) -> Vec<&str> {
    items.iter().map(|i| i.id.as_str()).collect()
}

/// A raw read-only look at the file, for what the public API hides.
pub fn raw(path: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).expect("raw connection")
}
