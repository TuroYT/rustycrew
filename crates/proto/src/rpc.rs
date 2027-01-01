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
            /// Refuses a call holding a value that only a newer client knows.
            pub fn check(&self) -> Result<(), RpcError> {
                if version::is_known(self) {
                    return Ok(());
                }
                Err(RpcError::new(
                    ErrorCode::Invalid,
                    "This server is older than the app and does not know this choice. Update RustyCrew on the server's machine, then try again.",
                ))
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

/// Paths that one [`FilesResolve`] can ask for.
pub const RESOLVE_LIMIT: usize = 500;
/// Folders that one [`FoldersUntrusted`] can ask for.
pub const TRUST_LIMIT: usize = 1_000;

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
    /// What to ask a person before these folders become projects. One answer for each path: `None`
    /// needs no question, or cannot be read. At most [`TRUST_LIMIT`].
    private FoldersUntrusted { paths: Vec<String> } -> Vec<Option<UntrustedFolder>>;
    /// Registers an existing folder. Adding a known path returns the existing project.
    /// A new one is refused with [`RpcError::untrusted`] until a person vouched for it.
    write ProjectAdd {
        path: String,
        /// What the person said yes to, as the server told it. Anything else is refused, a yes
        /// that leaves out the repository too.
        #[serde(default)]
        trust: Option<UntrustedFolder>,
    } -> Project;
    /// Creates a folder with `git init` and a first commit.
    write ProjectCreate { parent: String, name: String } -> Project;
    /// Always refused with [`RpcError::untrusted`] once the copy is there: [`ProjectAdd`] opens it.
    /// Clones nothing where a project already is.
    write ProjectClone { url: String, parent: String } -> Project;
    /// The project of threads that have none, made when it is first asked for.
    write ProjectScratch {} -> Project;
    /// Makes a project of the folder that a thread without a project works in.
    write ProjectFromThread { thread_id: ThreadId } -> Project;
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
        /// `base_branch` is a branch of the remote: fetch it and start from its tip, not from
        /// a local branch of the same name that may be behind.
        #[serde(default)]
        start_from_remote: bool,
        /// First message, sent right away.
        message: Option<MessageInput>,
    } -> Thread;
    /// Starts a thread in the worktree that another one of the project works in.
    write ThreadCreateBeside {
        worktree_of: ThreadId,
        config: RunConfig,
        message: Option<MessageInput>,
    } -> Thread;
    write ThreadUpdate { id: ThreadId, patch: ThreadPatch } -> Thread;
    /// The user looked at the thread: it is no longer Done, Failed or Woke.
    write ThreadVisit { id: ThreadId } -> Thread;
    /// Puts the thread right above `before`, or last. Moving to another section also pins it,
    /// or unpins, wakes and reopens it.
    write ThreadReorder { id: ThreadId, section: ThreadSection, before: Option<ThreadId> } -> Thread;
    /// Names the thread again from its conversation.
    write ThreadRetitle { id: ThreadId } -> Thread;
    /// The thread goes on in the folder of another project. Its files stay where they are.
    write ThreadMove { id: ThreadId, project_id: ProjectId } -> Thread;
    write ThreadDelete { id: ThreadId, delete_worktree: bool } -> ();
    /// New thread holding the conversation up to and including `turn_id`.
    write ThreadFork { id: ThreadId, turn_id: TurnId } -> Thread;
    /// Opens a side conversation about the thread: it knows what was said there, works in the
    /// same folder, and neither interrupts the thread nor adds to it. `message` is sent right
    /// away.
    write ThreadSide { id: ThreadId, message: Option<MessageInput> } -> Thread;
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
    write RequestRespond {
        thread_id: ThreadId,
        request_id: RequestId,
        answer: RequestAnswer,
        /// Refused later than this after the connection was opened, so that an answer that was held up
        /// on its way cannot arrive once its sender has given up.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        within_ms: Option<u64>,
    } -> ();
    /// Puts a secret that was pasted in a message in a private file of the server, and gives its
    /// path. It is deleted after a day, or with the thread.
    write SecretKeep {
        /// `None` for a thread that has not started.
        thread_id: Option<ThreadId>,
        value: SecretText,
    } -> String;
    write QueueEdit { thread_id: ThreadId, id: QueuedId, message: MessageInput } -> ();
    /// Puts the message right before another one, or last.
    write QueueMove { thread_id: ThreadId, id: QueuedId, before: Option<QueuedId> } -> ();
    write QueueRemove { thread_id: ThreadId, id: QueuedId } -> ();
    /// Sends it into the running turn, or starts a turn with it.
    write QueueSendNow { thread_id: ThreadId, id: QueuedId } -> ();
    write QueueResume { thread_id: ThreadId } -> ();
    /// Goes on now instead of waiting for the usage limit, see [`crate::AutoResume`].
    write ResumeNow { thread_id: ThreadId } -> ();
    /// Does not go on by itself once the usage limit is over.
    write ResumeCancel { thread_id: ThreadId } -> ();
    /// Goes back to the state before `turn_id`: later turns are removed, and files restored if asked.
    write ThreadRevert { thread_id: ThreadId, turn_id: TurnId, restore_files: bool } -> ();
    /// Stops the agent process. The next message starts a fresh one that resumes the conversation.
    write SessionRestart { thread_id: ThreadId } -> ();

    // Subagents and workflows
    /// What one member wrote and did, from the row with this ordinal on. 0 asks for everything.
    read CrewWorkGet { thread_id: ThreadId, id: CrewId, from: i64 } -> CrewWork;
    /// Asks the agent to stop a run or a member with [`CrewMember::can_stop`]. The others go on.
    write CrewStop { thread_id: ThreadId, id: CrewId } -> ();

    // Git
    read GitStatusGet { thread_id: ThreadId } -> GitStatus;
    read GitDiffGet {
        thread_id: ThreadId,
        scope: DiffScope,
        ignore_whitespace: bool,
        /// For [`DiffScope::Branch`]: the branch to compare with instead of the one the
        /// thread started from.
        #[serde(default)]
        base: Option<String>,
    } -> Diff;
    /// Files and lines of a scope without its text: cheap on large repositories.
    read GitTotals {
        thread_id: ThreadId,
        scope: DiffScope,
        #[serde(default)]
        base: Option<String>,
    } -> DiffTotals;
    /// Lines `from..=to` of the newer side of a file of the scope, for what hides between hunks.
    private GitFileLines { thread_id: ThreadId, scope: DiffScope, path: String, from: u32, to: u32 } -> FileLines;
    read GitCommits { thread_id: ThreadId, limit: u32 } -> Vec<Commit>;
    /// Branches whose name contains `query`, `limit` at a time (0 means 50, at most 200).
    read GitBranches {
        project_id: ProjectId,
        #[serde(default)]
        query: String,
        /// The `next_cursor` of the previous page.
        #[serde(default)]
        cursor: Option<String>,
        #[serde(default)]
        limit: u32,
    } -> BranchPage;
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
    /// The pull request of the thread's branch, or the one with this number, in full.
    read PrDetailGet { thread_id: ThreadId, #[serde(default)] number: Option<u64> } -> Option<PrDetail>;
    /// Pull requests of the project's repository whose title or number matches `query`,
    /// newest first. An empty query lists the open ones.
    private PrSearch { project_id: ProjectId, query: String, limit: u32 } -> Vec<PrSummary>;
    /// Merges it on GitHub. `head` is the commit the person saw: with a newer one it is refused.
    /// Keeps the branch, here and there.
    write PrMerge { thread_id: ThreadId, number: u64, method: MergeMethod, head: String } -> ();
    /// Writes in its conversation. At most [`MAX_PR_TEXT`] characters.
    write PrCommentAdd { thread_id: ThreadId, number: u64, body: String } -> ();
    /// Only an approval can do without a text. `head` as in [`PrMerge`].
    write PrReviewAdd {
        thread_id: ThreadId,
        number: u64,
        verdict: PrVerdict,
        body: String,
        head: String,
    } -> ();
    /// Switches the folder of the thread to the branch of a pull request, forks included.
    write PrCheckout { thread_id: ThreadId, number: u64 } -> GitStatus;
    /// A new thread in a new worktree, on the branch of a pull request. No setup command of the
    /// project runs there: they would run code that nobody here has read.
    write PrThread { project_id: ProjectId, number: u64 } -> Thread;
    /// Stops a push, a pull, a pull request creation or a clone that is running.
    write GitCancel { target: GitTarget } -> bool;

    /// Looks again for git and `gh` on the server's machine.
    private SourceToolsGet {} -> SourceTools;

    // Files, relative to the thread's workspace
    private FilesList { thread_id: ThreadId, path: String } -> Vec<DirEntry>;
    /// Fuzzy file names for `@` mentions. `thread_id: None` needs `project_id`.
    private FilesSearch { project_id: ProjectId, thread_id: Option<ThreadId>, query: String, limit: u32 } -> Vec<String>;
    /// Finds files that a message names, at most [`RESOLVE_LIMIT`]. One answer for each path:
    /// the path itself when there is such a file, else that of the only file it is the end
    /// of, else `None`.
    private FilesResolve { thread_id: ThreadId, paths: Vec<String> } -> Vec<Option<String>>;
    private FileRead { thread_id: ThreadId, path: String } -> FileContent;
    /// What a picture, video or sound file is, before it is loaded. Its bytes come from
    /// `GET /api/threads/{id}/media`.
    private FileMedia { thread_id: ThreadId, path: String } -> MediaInfo;
    /// How many pages a PDF has. Their pictures come from `GET /api/threads/{id}/pdf`.
    private PdfInfo { thread_id: ThreadId, path: String } -> PdfPages;
    /// Fails with `Conflict` when the file no longer matches `version`. `None` creates it.
    write FileWrite { thread_id: ThreadId, path: String, text: String, version: Option<String> } -> String;
    /// Searches the text of the files git would list: `.gitignore` is respected.
    private FilesGrep {
        project_id: ProjectId,
        thread_id: Option<ThreadId>,
        query: String,
        case_sensitive: bool,
        whole_word: bool,
        /// `query` is a regular expression. Its running time grows with the text, never faster.
        regex: bool,
        /// Matches to return, at most 500.
        limit: u32,
    } -> GrepResult;
    /// Editors that can open files on the server's machine. Empty for a browser on another one.
    private EditorsList {} -> Vec<Editor>;
    /// Opens a file of the folder, or the folder itself, in `editor`.
    write EditorOpen { folder: FolderRef, editor: String, path: Option<String>, line: Option<u32> } -> ();
    /// Skills the agent offers in this project, and the user's own.
    private SkillsList { project_id: ProjectId, agent: Option<AgentId> } -> Vec<Skill>;
    /// The MCP servers and skills that an agent starts with, in a project or in any.
    private AgentToolsGet { agent: AgentId, project_id: Option<ProjectId> } -> AgentTools;
    /// Repositories on the machine that are not projects yet. Reads, never changes.
    private ProjectsScan {} -> Vec<RepoCandidate>;
    /// Conversations that agents keep on the machine and that were not started here.
    private SessionsList {} -> SessionList;
    /// Makes a thread of one of them, which goes on with the same conversation. One that was
    /// imported before is brought up to date instead: nothing is imported twice.
    write SessionImport {
        agent: AgentId,
        id: String,
        /// Where the thread goes. `None` takes the project of the folder the session ran in,
        /// which becomes one if needed.
        project_id: Option<ProjectId>,
        /// As in [`ProjectAdd`], for a folder that becomes a project.
        #[serde(default)]
        trust: Option<UntrustedFolder>,
    } -> Thread;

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

    // The machine of the server
    read AwakeGet {} -> Awake;
    /// What the last look found. It asks nobody.
    read UpdateGet {} -> UpdateStatus;
    /// Asks GitHub for the latest release now.
    write UpdateCheck {} -> UpdateStatus;

    // The browser of a thread
    private BrowserHostGet {} -> BrowserHost;
    /// Programs that the terminals and the agent of the thread started and that listen.
    private DevServersList { thread_id: ThreadId } -> Vec<DevServer>;
    /// Without an address the tab is empty.
    write BrowserOpen { thread_id: ThreadId, address: Option<String> } -> BrowserTab;
    write BrowserClose { id: BrowserTabId } -> ();
    write BrowserGo { id: BrowserTabId, to: BrowserMove } -> ();
    /// Starts sending [`BrowserFrame`]s to this client, and the browser when it is not
    /// running. Asked again, only the size changes: that of the panel, in its pixels.
    write BrowserWatch { id: BrowserTabId, width: u32, height: u32, scale: f64 } -> ();
    write BrowserUnwatch { id: BrowserTabId } -> ();
    /// The frame of this number is on the screen: the next one may come.
    write BrowserSeen { id: BrowserTabId, number: u64 } -> ();
    write BrowserInput { id: BrowserTabId, input: Vec<PageInput> } -> ();
    write BrowserLookSet { id: BrowserTabId, look: BrowserLook } -> ();
    /// Takes control from the agent, or gives it back.
    write BrowserHold { id: BrowserTabId, held: bool } -> ();
    write BrowserDialogAnswer { id: BrowserTabId, accept: bool, text: Option<String> } -> ();
    /// `None` closes the list without a choice.
    write BrowserMenuPick { id: BrowserTabId, index: Option<usize> } -> ();
    write BrowserNoticeDismiss { id: BrowserTabId } -> ();
    /// A PNG in base64 of what is visible, or of a part of it.
    private BrowserPicture { id: BrowserTabId, area: Option<PageArea> } -> String;
    /// The text selected on the page. `cut` also removes it.
    write BrowserCopy { id: BrowserTabId, cut: bool } -> String;
    /// The element at a place of the page.
    private BrowserElementAt { id: BrowserTabId, x: f64, y: f64 } -> Option<PageElement>;

    // Schedules
    write ScheduleSave { id: Option<ScheduleId>, spec: ScheduleSpec } -> Schedule;
    write ScheduleDelete { id: ScheduleId } -> ();
    write ScheduleRunNow { id: ScheduleId } -> ();

    // Server
    /// Changes only what the patch names.
    write SettingsSave { changes: SettingsPatch } -> Settings;
    write AgentsRefresh {} -> Vec<AgentInfo>;
    /// What the server can do to install, sign in or update an agent. Changes nothing.
    private AgentSetupGet { agent: AgentId } -> AgentSetup;
    /// Does it in a terminal of the project, where the person follows it. The server chooses the
    /// command; one that runs already is returned. The agents are checked again once it ends.
    write AgentSetupRun {
        agent: AgentId,
        action: SetupAction,
        project_id: ProjectId,
        cols: u16,
        rows: u16,
    } -> TerminalInfo;
    /// Looks for the data of T3 Code on this machine.
    private ImportFind {} -> ImportSource;
    /// What T3 Code was set up with, next to what is set here. Changes nothing. Without a
    /// folder it takes the one of [`ImportFind`].
    private ImportPreview { folder: Option<String> } -> ImportPlan;
    /// Takes over the lines of the preview that are named, read again. Those with a
    /// [`ImportPref`] are for the client to write.
    write ImportApply {
        folder: Option<String>,
        lines: Vec<String>,
        /// Each [`ImportLine::untrusted`] that the person said yes to. The others fail.
        #[serde(default)]
        trust: Vec<UntrustedFolder>,
    } -> ImportResult;
    /// `utc_offset_minutes` is east-positive and sets where days begin.
    read UsageGet {
        since: Millis,
        utc_offset_minutes: i32,
        #[serde(default)]
        bucket: UsageBucket,
    } -> UsageReport;
    /// Asks the company behind `agent` which rate limit resets its subscription holds. Only
    /// when the person asks: this reaches the internet.
    write UsageResets { agent: AgentId } -> Resets;
    /// Spends one reset. Only one that the last `UsageResets` named can be spent.
    write UsageReset { agent: AgentId, credit: String } -> ResetOutcome;
    private DevicesList {} -> Vec<Device>;
    /// What kind each device is and which ones are connected now.
    private DevicesStatus {} -> Vec<DeviceStatus>;
    write DeviceRevoke { id: DeviceId } -> ();
    /// `origin` is the address the new device will open, e.g. `http://192.168.1.4:4577`.
    write PairingCreate { origin: String, access: Access } -> Pairing;
    /// Addresses other devices may reach this server at.
    private ServerAddresses {} -> Vec<String>;

    // Dictation
    /// Keeps the key of OpenRouter, or forgets it when it is empty. No client ever gets it back.
    write DictationKeySave { key: String } -> ();
    /// Reads the lists of OpenRouter. Needs the key.
    write DictationModelsList {} -> DictationModels;
    /// One at a time for the whole server. OpenRouter is not reached before the first sound.
    write DictationStart { id: DictationId } -> ();
    /// Sound in base64, in the order it was recorded. See [`dictation`].
    write DictationAudio { id: DictationId, data: String } -> ();
    /// No more sound comes. The last words follow, then [`DictationEvent::Ended`].
    write DictationStop { id: DictationId } -> ();
    /// Ends it at once, without the words that were not written yet.
    write DictationCancel { id: DictationId } -> ();

    // Connect
    private ConnectStatusGet {} -> ConnectStatus;
    /// Asks the Connect server at `url` to list this machine, in place of an earlier request.
    /// Returns with the code that a person opens there.
    write ConnectStart { url: String } -> ConnectStatus;
    /// Answers [`ConnectStep::Asked`], or gives a request up. `code` is the one of the request.
    write ConnectAnswer { code: String, accept: bool } -> ConnectStatus;
    /// Works also when the server cannot be reached. `None` when there was no link.
    write ConnectUnlink {} -> Option<ConnectUnlinked>;
    /// Decides for the browsers that come through Connect, and closes their connections.
    write ConnectBrowsers { rule: BrowserRule } -> ConnectStatus;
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
    /// Marks the thread unread, or read like [`ThreadVisit`].
    pub unread: Option<bool>,
    /// Snoozes until this date, or wakes the thread with `Some(None)`.
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<Option<Millis>>,
    pub auto_settle: Option<bool>,
    /// See [`Thread::watch_pull_request`]. `Some(None)` follows the settings again.
    #[serde(deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub watch_pull_request: Option<Option<bool>>,
}

/// Tells `null` from a missing field.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Where threads can be arranged by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadSection {
    Pinned,
    Active,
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
    /// The matching message, `None` when the title or branch matched.
    pub message: Option<MessageHit>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageHit {
    pub item_id: ItemId,
    /// To load the page around it, see [`ItemsBefore`].
    pub ordinal: i64,
    pub role: MessageRole,
    pub created_at: Millis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    User,
    /// Also what a newer peer says that this version does not know.
    #[serde(other)]
    Assistant,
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
    fn a_patch_tells_waking_from_not_touching_the_snooze() {
        let read = |json: &str| serde_json::from_str::<ThreadPatch>(json).unwrap();
        assert_eq!(read("{}").snoozed_until, None);
        assert_eq!(read(r#"{"snoozed_until":null}"#).snoozed_until, Some(None));
        for snoozed_until in [None, Some(None), Some(Some(5))] {
            let patch = ThreadPatch {
                snoozed_until,
                ..Default::default()
            };
            let json = serde_json::to_string(&patch).unwrap();
            assert_eq!(read(&json), patch);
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
