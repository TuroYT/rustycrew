//! SQLite persistence.
//!
//! [`Store`] is a cheap handle to one writer thread that owns the connection
//! (WAL, foreign keys on). Every method is one transaction.

use rustycrew_proto::*;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("stored data could not be read: {0}")]
    Decode(#[from] serde_json::Error),
    #[error(
        "the database was written by a newer RustyCrew (schema {found}, supported {supported})"
    )]
    TooNew { found: i64, supported: i64 },
    #[error("the database thread stopped")]
    Closed,
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// The agent-side conversation a thread continues.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeSession {
    pub agent: AgentId,
    pub native_id: String,
}

/// Turns left running by a previous process, now closed.
#[derive(Clone, Debug, Default)]
pub struct Recovery {
    pub interrupted: Vec<ThreadId>,
}

#[derive(Clone)]
pub struct Store {}

#[allow(unused_variables, clippy::todo)]
impl Store {
    /// Opens or creates the database and migrates it.
    pub fn open(path: &Path) -> Result<Self> {
        todo!()
    }

    /// To call once at startup: running turns become `Interrupted`, running tools
    /// `Cancelled`, streaming text is closed, requests are dropped, threads that were
    /// busy become idle, and non-empty queues are paused.
    pub async fn recover(&self, now: Millis) -> Result<Recovery> {
        todo!()
    }

    // Projects, ordered by position
    pub async fn projects(&self) -> Result<Vec<Project>> {
        todo!()
    }
    pub async fn project(&self, id: &ProjectId) -> Result<Option<Project>> {
        todo!()
    }
    pub async fn project_by_path(&self, path: &str) -> Result<Option<Project>> {
        todo!()
    }
    pub async fn project_save(&self, project: &Project) -> Result<()> {
        todo!()
    }
    /// Also deletes its threads. Returns their ids.
    pub async fn project_delete(&self, id: &ProjectId) -> Result<Vec<ThreadId>> {
        todo!()
    }

    // Threads, most recent activity first
    pub async fn threads(&self, archived: bool) -> Result<Vec<Thread>> {
        todo!()
    }
    pub async fn thread(&self, id: &ThreadId) -> Result<Option<Thread>> {
        todo!()
    }
    pub async fn thread_save(&self, thread: &Thread) -> Result<()> {
        todo!()
    }
    pub async fn thread_delete(&self, id: &ThreadId) -> Result<()> {
        todo!()
    }
    pub async fn session(&self, id: &ThreadId) -> Result<Option<NativeSession>> {
        todo!()
    }
    pub async fn session_set(&self, id: &ThreadId, session: Option<NativeSession>) -> Result<()> {
        todo!()
    }

    // Timeline
    pub async fn turns(&self, thread: &ThreadId) -> Result<Vec<Turn>> {
        todo!()
    }
    pub async fn turn_save(&self, turn: &Turn) -> Result<()> {
        todo!()
    }
    /// The newest `limit` items older than `before`, returned oldest first, and whether older ones remain.
    pub async fn items_before(
        &self,
        thread: &ThreadId,
        before: Option<i64>,
        limit: u32,
    ) -> Result<(Vec<Item>, bool)> {
        todo!()
    }
    /// User and assistant items only, oldest first, for transcripts and exports.
    pub async fn messages(&self, thread: &ThreadId) -> Result<Vec<Item>> {
        todo!()
    }
    /// Insert or replace, all in one transaction. Keeps the search index current.
    pub async fn items_save(&self, thread: &ThreadId, items: Vec<Item>) -> Result<()> {
        todo!()
    }
    /// Highest item ordinal used, 0 when empty.
    pub async fn last_ordinal(&self, thread: &ThreadId) -> Result<i64> {
        todo!()
    }
    /// Deletes the turn with this ordinal, every later turn, and their items.
    pub async fn truncate(
        &self,
        thread: &ThreadId,
        turn_ordinal: u32,
    ) -> Result<(Vec<TurnId>, Vec<ItemId>)> {
        todo!()
    }
    /// Copies turns up to `turn_ordinal` and their items into `to`, under fresh ids.
    pub async fn copy_history(
        &self,
        from: &ThreadId,
        to: &ThreadId,
        turn_ordinal: u32,
    ) -> Result<()> {
        todo!()
    }

    // Pending requests
    pub async fn requests(&self, thread: &ThreadId) -> Result<Vec<Request>> {
        todo!()
    }
    pub async fn request_save(&self, request: &Request) -> Result<()> {
        todo!()
    }
    pub async fn request_delete(&self, id: &RequestId) -> Result<()> {
        todo!()
    }

    // Queue, in order
    pub async fn queue(&self, thread: &ThreadId) -> Result<Vec<QueuedMessage>> {
        todo!()
    }
    pub async fn queue_set(&self, thread: &ThreadId, queue: Vec<QueuedMessage>) -> Result<()> {
        todo!()
    }

    /// True the first time a key is seen for a thread. Keys are kept for 7 days.
    pub async fn claim_key(&self, thread: &ThreadId, key: &str, now: Millis) -> Result<bool> {
        todo!()
    }

    // Attachments (metadata; bytes live on disk)
    pub async fn attachment_add(&self, attachment: &Attachment, now: Millis) -> Result<()> {
        todo!()
    }
    /// In the order asked. Unknown ids are left out.
    pub async fn attachments(&self, ids: &[AttachmentId]) -> Result<Vec<Attachment>> {
        todo!()
    }
    /// Deletes and returns uploads older than `before` that no item or queued message uses.
    pub async fn attachments_prune(&self, before: Millis) -> Result<Vec<AttachmentId>> {
        todo!()
    }

    pub async fn settings(&self) -> Result<Settings> {
        todo!()
    }
    pub async fn settings_save(&self, settings: &Settings) -> Result<()> {
        todo!()
    }

    pub async fn schedules(&self) -> Result<Vec<Schedule>> {
        todo!()
    }
    pub async fn schedule_save(&self, schedule: &Schedule) -> Result<()> {
        todo!()
    }
    pub async fn schedule_delete(&self, id: &ScheduleId) -> Result<()> {
        todo!()
    }

    // Devices. Hashes are hex SHA-256 computed by the caller.
    pub async fn pairing_add(
        &self,
        code_hash: &str,
        access: Access,
        expires_at: Millis,
    ) -> Result<()> {
        todo!()
    }
    /// Consumes the code. `None` when unknown, used or expired.
    pub async fn pairing_take(&self, code_hash: &str, now: Millis) -> Result<Option<Access>> {
        todo!()
    }
    pub async fn device_add(&self, device: &Device, token_hash: &str) -> Result<()> {
        todo!()
    }
    /// Finds the device and updates `last_seen_at`. `None` when idle for more than 30 days.
    pub async fn device_by_token(&self, token_hash: &str, now: Millis) -> Result<Option<Device>> {
        todo!()
    }
    pub async fn devices(&self) -> Result<Vec<Device>> {
        todo!()
    }
    pub async fn device_delete(&self, id: &DeviceId) -> Result<()> {
        todo!()
    }

    /// Ended turns grouped by day, agent and model. Revert and delete keep past usage.
    pub async fn usage(&self, since: Millis, utc_offset_minutes: i32) -> Result<Vec<UsageRow>> {
        todo!()
    }
    pub async fn usage_add(
        &self,
        at: Millis,
        agent: &AgentId,
        model: &str,
        usage: &TokenUsage,
    ) -> Result<()> {
        todo!()
    }
    pub async fn limits(&self) -> Result<Vec<LimitWindow>> {
        todo!()
    }
    /// Replaces every window of the agents present in `limits`.
    pub async fn limits_save(&self, limits: Vec<LimitWindow>) -> Result<()> {
        todo!()
    }

    /// Case-insensitive, every word must match, `"quoted"` for a phrase. User text is
    /// escaped, so no input is a syntax error. One hit per thread, best first.
    pub async fn search(&self, query: &str, limit: u32) -> Result<Vec<SearchHit>> {
        todo!()
    }
}

pub use rustycrew_proto::rpc::SearchHit;
