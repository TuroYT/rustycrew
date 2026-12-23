//! Every operation a client can ask for.
//!
//! Each call is a struct whose [`Rpc::Output`] is the type of its reply:
//!
//! ```
//! use rustycrew_proto::rpc::{Rpc, TurnInterrupt};
//! let call = TurnInterrupt { thread_id: "t1".into() }.into_call();
//! assert!(call.needs_full_access());
//! assert_eq!(call.name(), "turn_interrupt");
//! ```

use crate::*;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

pub trait Rpc: Serialize + Send + 'static {
    type Output: Serialize + DeserializeOwned + Send + 'static;
    /// Refused for [`Access::ReadOnly`] devices.
    const FULL_ACCESS: bool;
    fn into_call(self) -> Call;
}

macro_rules! rpcs {
    ($(
        $(#[$doc:meta])*
        $access:ident $name:ident { $($(#[$fdoc:meta])* $field:ident : $ty:ty),* $(,)? } -> $out:ty;
    )+) => {
        $(
            $(#[$doc])*
            #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
            pub struct $name { $($(#[$fdoc])* pub $field: $ty),* }

            impl Rpc for $name {
                type Output = $out;
                const FULL_ACCESS: bool = rpcs!(@full_access $access);
                fn into_call(self) -> Call { Call::$name(self) }
            }
        )+

        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "method", content = "params", rename_all = "snake_case")]
        pub enum Call { $($name($name)),+ }

        impl Call {
            /// Changes something, or reveals more of the machine than the conversations.
            pub fn needs_full_access(&self) -> bool {
                match self { $(Self::$name(_) => <$name as Rpc>::FULL_ACCESS),+ }
            }
            pub fn name(&self) -> String {
                snake(match self { $(Self::$name(_) => stringify!($name)),+ })
            }
        }
    };
    // Follows conversations.
    (@full_access read) => { false };
    // Changes nothing, but shows files or devices.
    (@full_access private) => { true };
    (@full_access write) => { true };
}

fn snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (index, c) in name.char_indices() {
        if c.is_ascii_uppercase() && index > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

rpcs! {
    /// Keeps the connection alive.
    read Ping {} -> ();

    // Projects
    /// Lists folders of the server to pick a project. `None` starts at the home folder.
    private FoldersBrowse { path: Option<String> } -> FolderListing;
    /// Registers an existing folder. Adding a known path returns the existing project.
    write ProjectAdd { path: String } -> Project;
    /// Creates a folder with `git init` and a first commit.
    write ProjectCreate { parent: String, name: String } -> Project;
    write ProjectClone { url: String, parent: String } -> Project;
    write ProjectUpdate { project: Project } -> Project;
    /// Forgets the project and its threads. Never deletes the folder.
    write ProjectRemove { id: ProjectId } -> ();
    write ProjectReorder { ids: Vec<ProjectId> } -> ();

    // Threads
    write ThreadCreate {
        project_id: ProjectId,
        config: RunConfig,
        workspace: WorkspaceKind,
        /// Branch to start the worktree from. `None` uses the project's current branch.
        base_branch: Option<String>,
        /// First message, sent right away.
        message: Option<MessageInput>,
    } -> Thread;
    write ThreadUpdate { id: ThreadId, patch: ThreadPatch } -> Thread;
    write ThreadDelete { id: ThreadId, delete_worktree: bool } -> ();
    /// New thread holding the conversation up to and including `turn_id`.
    write ThreadFork { id: ThreadId, turn_id: TurnId } -> Thread;
    read ThreadsArchived {} -> Vec<Thread>;
    /// Matches titles, branches and message text, archived threads excluded.
    read ThreadsSearch { query: String, limit: u32 } -> Vec<SearchHit>;
    /// Returns the thread and starts sending its [`ThreadChange`]s.
    read ThreadSubscribe { id: ThreadId } -> ThreadView;
    read ThreadUnsubscribe { id: ThreadId } -> ();
    read ItemsBefore { thread_id: ThreadId, ordinal: i64, limit: u32 } -> ItemPage;

    // Turns
    /// Starts a turn, or while one runs queues or steers. Settled threads become active again.
    write MessageSend {
        thread_id: ThreadId,
        /// Retrying with the same key never sends twice.
        client_key: String,
        message: MessageInput,
        delivery: Delivery,
    } -> ();
    write TurnInterrupt { thread_id: ThreadId } -> ();
    write RequestRespond { thread_id: ThreadId, request_id: RequestId, answer: RequestAnswer } -> ();
    write QueueEdit { thread_id: ThreadId, id: QueuedId, text: String } -> ();
    write QueueRemove { thread_id: ThreadId, id: QueuedId } -> ();
    /// Sends it into the running turn, or starts a turn with it.
    write QueueSendNow { thread_id: ThreadId, id: QueuedId } -> ();
    write QueueResume { thread_id: ThreadId } -> ();
    /// Goes back to the state before `turn_id`: later turns are removed, and files restored if asked.
    write ThreadRevert { thread_id: ThreadId, turn_id: TurnId, restore_files: bool } -> ();
    /// Stops the agent process. The next message starts a fresh one that resumes the conversation.
    write SessionRestart { thread_id: ThreadId } -> ();

    // Git
    read GitStatusGet { thread_id: ThreadId } -> GitStatus;
    read GitDiffGet { thread_id: ThreadId, scope: DiffScope, ignore_whitespace: bool } -> Diff;
    read GitCommits { thread_id: ThreadId, limit: u32 } -> Vec<Commit>;
    read GitBranches { project_id: ProjectId } -> Vec<Branch>;
    write GitSwitch { thread_id: ThreadId, branch: String, create: bool } -> GitStatus;
    /// Drafts a commit message for the uncommitted changes.
    write GitDraftMessage { thread_id: ThreadId } -> String;
    /// `paths: None` commits everything.
    write GitCommit { thread_id: ThreadId, message: String, paths: Option<Vec<String>> } -> Commit;
    write GitPush { thread_id: ThreadId } -> GitStatus;
    write GitPull { thread_id: ThreadId } -> GitStatus;
    /// Throws away uncommitted changes of these files.
    write GitDiscard { thread_id: ThreadId, paths: Vec<String> } -> GitStatus;
    /// Drafts a title and body for the branch.
    write PrDraft { thread_id: ThreadId } -> PrText;
    /// Pushes if needed, then opens the pull request.
    write PrCreate { thread_id: ThreadId, text: PrText, draft: bool } -> PullRequest;
    read PrRefresh { thread_id: ThreadId } -> Option<PullRequest>;

    // Files, relative to the thread's workspace
    private FilesList { thread_id: ThreadId, path: String } -> Vec<DirEntry>;
    /// Fuzzy file names for `@` mentions. `thread_id: None` needs `project_id`.
    private FilesSearch { project_id: ProjectId, thread_id: Option<ThreadId>, query: String, limit: u32 } -> Vec<String>;
    private FileRead { thread_id: ThreadId, path: String } -> FileContent;
    /// Fails with `Conflict` when the file no longer matches `version`. `None` creates it.
    write FileWrite { thread_id: ThreadId, path: String, text: String, version: Option<String> } -> String;

    // Terminals
    write TerminalOpen {
        project_id: ProjectId,
        thread_id: Option<ThreadId>,
        cols: u16,
        rows: u16,
        /// Typed into the shell once it starts.
        command: Option<String>,
    } -> TerminalInfo;
    /// Returns retained output and starts sending [`TerminalEvent`]s.
    write TerminalAttach { id: TerminalId } -> TerminalReplay;
    write TerminalDetach { id: TerminalId } -> ();
    /// Base64 bytes.
    write TerminalInput { id: TerminalId, data: String } -> ();
    write TerminalResize { id: TerminalId, cols: u16, rows: u16 } -> ();
    write TerminalClose { id: TerminalId } -> ();

    // Schedules
    write ScheduleSave { id: Option<ScheduleId>, spec: ScheduleSpec } -> Schedule;
    write ScheduleDelete { id: ScheduleId } -> ();
    write ScheduleRunNow { id: ScheduleId } -> ();

    // Server
    write SettingsSave { settings: Settings } -> Settings;
    write AgentsRefresh {} -> Vec<AgentInfo>;
    /// `utc_offset_minutes` is east-positive and sets where days begin.
    read UsageGet { since: Millis, utc_offset_minutes: i32 } -> UsageReport;
    private DevicesList {} -> Vec<Device>;
    write DeviceRevoke { id: DeviceId } -> ();
    /// `origin` is the address the new device will open, e.g. `http://192.168.1.4:4577`.
    write PairingCreate { origin: String, access: Access } -> Pairing;
    /// Addresses other devices may reach this server at.
    private ServerAddresses {} -> Vec<String>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    /// Wait for the running turn to end.
    #[default]
    Queue,
    /// Hand it to the agent now. Falls back to the queue when unsupported.
    Steer,
}

/// Only the fields present change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadPatch {
    pub title: Option<String>,
    /// Applies from the next turn; permission mode applies at once when the agent allows it.
    pub config: Option<RunConfig>,
    pub pinned: Option<bool>,
    pub settled: Option<bool>,
    pub archived: Option<bool>,
    pub unread: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderListing {
    pub path: String,
    pub parent: Option<String>,
    pub folders: Vec<DirEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ItemPage {
    /// Oldest first.
    pub items: Vec<Item>,
    pub has_older: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub thread_id: ThreadId,
    pub title: String,
    pub project_id: ProjectId,
    /// Matching text around the hit, empty when the title matched.
    pub snippet: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrText {
    pub title: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalReplay {
    pub info: TerminalInfo,
    /// Offset of the first retained byte.
    pub offset: u64,
    /// Base64 bytes.
    pub data: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_round_trip_and_name_themselves() {
        let frame = ClientFrame {
            id: 7,
            call: MessageSend {
                thread_id: "t".into(),
                client_key: "k".into(),
                message: MessageInput {
                    text: "hé".into(),
                    ..Default::default()
                },
                delivery: Delivery::Steer,
            }
            .into_call(),
        };
        let json = serde_json::to_string(&frame).unwrap();
        assert!(json.contains(r#""method":"message_send""#), "{json}");
        assert_eq!(serde_json::from_str::<ClientFrame>(&json).unwrap(), frame);
        assert!(frame.call.needs_full_access());
        assert_eq!(frame.call.name(), "message_send");
    }

    #[test]
    fn calls_without_fields_round_trip() {
        let json = serde_json::to_string(&Ping {}.into_call()).unwrap();
        assert_eq!(json, r#"{"method":"ping","params":{}}"#);
        assert!(
            !serde_json::from_str::<Call>(&json)
                .unwrap()
                .needs_full_access()
        );
    }

    #[test]
    fn read_only_devices_cannot_look_around_the_machine() {
        let id = ThreadId::new("t");
        let path = String::from(".env");
        assert!(FoldersBrowse { path: None }.into_call().needs_full_access());
        assert!(
            FileRead {
                thread_id: id.clone(),
                path
            }
            .into_call()
            .needs_full_access()
        );
        assert!(!ThreadSubscribe { id }.into_call().needs_full_access());
    }

    #[test]
    fn replies_flatten_their_outcome() {
        for outcome in [
            Outcome::Ok(serde_json::Value::Null),
            Outcome::Ok(serde_json::json!({"a": 1})),
            Outcome::Err(RpcError::new(ErrorCode::Conflict, "busy")),
        ] {
            let frame = ServerFrame::Reply { id: 3, outcome };
            let json = serde_json::to_string(&frame).unwrap();
            assert_eq!(
                serde_json::from_str::<ServerFrame>(&json).unwrap(),
                frame,
                "{json}"
            );
        }
    }

    #[test]
    fn settings_fill_missing_fields() {
        let settings: Settings = serde_json::from_str(r#"{"branch_prefix":"x/"}"#).unwrap();
        assert_eq!(settings.branch_prefix, "x/");
        assert_eq!(settings.default_config.agent.as_str(), "claude");
        assert!(settings.agent_tools);
    }
}
