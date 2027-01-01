//! SQLite persistence.
//!
//! [`Store`] is a cheap handle to one writer thread that owns the connection
//! (WAL, foreign keys on). Every method is one transaction.
//!
//! Lists leave out a row that cannot be read, log it and keep it as it is.
//!
//! JSON is encoded before a job is sent to that thread and decoded after its rows come
//! back, so the thread only runs SQL. Dropping the last handle lets queued jobs finish,
//! checkpoints the WAL and closes the file.

mod access;
mod attachments;
mod codec;
mod connect;
mod counted;
mod crew;
mod db;
pub mod foreign;
mod history;
mod items;
mod keys;
mod open;
mod past;
#[cfg(test)]
mod plans;
mod projects;
mod queue;
mod recovery;
mod requests;
mod schema;
mod search;
mod settings;
mod threads;
mod together;
mod turns;
mod usage;

use db::Db;
use rustycrew_proto::*;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

pub use access::{Credential, Paired, PairingCode};
pub use connect::ConnectAccount;
pub use counted::{CountedFile, CountedRequest};
pub use past::{Import, KnownFile};
pub use settings::{KnownAgent, ScheduleMaker};
pub use together::Together;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[source] rusqlite::Error),
    #[error(
        "the database is damaged ({0}). Move the file away to start with an empty one, or put a backup in its place"
    )]
    Damaged(rusqlite::Error),
    #[error("stored data could not be read: {0}")]
    Decode(#[from] serde_json::Error),
    #[error(
        "the database was written by a newer RustyCrew (schema {found}, supported {supported})"
    )]
    TooNew { found: i64, supported: i64 },
    #[error("the database thread stopped")]
    Closed,
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
        match error.sqlite_error_code() {
            Some(DatabaseCorrupt | NotADatabase) => Self::Damaged(error),
            _ => Self::Sqlite(error),
        }
    }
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
pub struct Store {
    db: Arc<Db>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

/// Without the rows that cannot be read: one of them must not hide the others.
fn decode_all<R, T>(
    table: &str,
    rows: Vec<R>,
    id: fn(&R) -> &str,
    decode: fn(R) -> Result<T>,
) -> Vec<T> {
    let read = rows.into_iter().filter_map(|row| {
        let id = id(&row).to_owned();
        let read = decode(row);
        read.inspect_err(|error| codec::pass_over(table, &id, error))
            .ok()
    });
    read.collect()
}

impl Store {
    /// Opens or creates the database and migrates it. The file and, if it has to be
    /// created, its folder are private to the current user.
    pub fn open(path: &Path) -> Result<Self> {
        let conn = open::connect(path)?;
        Ok(Self {
            db: Arc::new(Db::spawn(conn)?),
        })
    }

    /// To call once at startup: running turns become `Interrupted`, running tools
    /// `Cancelled`, streaming text is closed, requests are dropped, threads that were
    /// busy become idle, and non-empty queues are paused. A turn whose end snapshot was
    /// still pending is marked `Unavailable`, as the snapshot will not come.
    pub async fn recover(&self, now: Millis) -> Result<Recovery> {
        self.db.run(move |c| recovery::recover(c, now)).await
    }

    /// Every project. Fails when one cannot be read, like [`Store::threads_strict`].
    pub async fn projects_strict(&self) -> Result<Vec<Project>> {
        let rows = self.db.run(|c| projects::all_strict(c)).await?;
        rows.into_iter().map(projects::ProjectRow::decode).collect()
    }

    // Projects, ordered by position
    pub async fn projects(&self) -> Result<Vec<Project>> {
        let rows = self.db.run(|c| projects::all(c)).await?;
        Ok(decode_all(
            "projects",
            rows,
            |row| &row.id,
            projects::ProjectRow::decode,
        ))
    }
    pub async fn project(&self, id: &ProjectId) -> Result<Option<Project>> {
        let id = id.clone();
        let row = self.db.run(move |c| projects::by_id(c, &id)).await?;
        row.map(projects::ProjectRow::decode).transpose()
    }
    pub async fn project_by_path(&self, path: &str) -> Result<Option<Project>> {
        let path = path.to_owned();
        let row = self.db.run(move |c| projects::by_path(c, &path)).await?;
        row.map(projects::ProjectRow::decode).transpose()
    }
    pub async fn project_save(&self, project: &Project) -> Result<()> {
        let row = projects::ProjectRow::encode(project)?;
        self.db.run(move |c| projects::save(c, &row)).await
    }
    /// Also deletes its threads. Returns their ids.
    pub async fn project_delete(&self, id: &ProjectId) -> Result<Vec<ThreadId>> {
        let id = id.clone();
        self.db.run(move |c| projects::delete(c, &id)).await
    }

    // Threads, most recent activity first
    pub async fn threads(&self, archived: bool) -> Result<Vec<Thread>> {
        let rows = self.db.run(move |c| threads::list(c, archived)).await?;
        Ok(decode_all(
            "threads",
            rows,
            |row| &row.id,
            threads::ThreadRow::decode,
        ))
    }
    /// Every thread, archived or not. Fails when one cannot be read, which [`Store::threads`]
    /// leaves out: for a caller that is about to delete something they may use.
    pub async fn threads_strict(&self) -> Result<Vec<Thread>> {
        let rows = self.db.run(|c| threads::all(c)).await?;
        rows.into_iter().map(threads::ThreadRow::decode).collect()
    }
    pub async fn thread(&self, id: &ThreadId) -> Result<Option<Thread>> {
        let id = id.clone();
        let row = self.db.run(move |c| threads::get(c, &id)).await?;
        row.map(threads::ThreadRow::decode).transpose()
    }
    pub async fn thread_save(&self, thread: &Thread) -> Result<()> {
        let row = threads::ThreadRow::encode(thread)?;
        self.db.run(move |c| threads::save(c, &row)).await
    }
    pub async fn thread_delete(&self, id: &ThreadId) -> Result<()> {
        let id = id.clone();
        self.db.run(move |c| threads::delete(c, &id)).await
    }
    pub async fn session(&self, id: &ThreadId) -> Result<Option<NativeSession>> {
        let id = id.clone();
        self.db.run(move |c| threads::session(c, &id)).await
    }
    pub async fn session_set(&self, id: &ThreadId, session: Option<NativeSession>) -> Result<()> {
        let id = id.clone();
        self.db
            .run(move |c| threads::session_set(c, &id, session.as_ref()))
            .await
    }

    // Sessions that agents keep on disk
    pub async fn session_files(&self) -> Result<Vec<KnownFile>> {
        self.db.run(|c| past::files(c)).await
    }
    pub async fn session_files_save(
        &self,
        changed: Vec<KnownFile>,
        gone: Vec<String>,
    ) -> Result<()> {
        self.db
            .run(move |c| past::files_save(c, &changed, &gone))
            .await
    }
    pub async fn imports(&self) -> Result<Vec<Import>> {
        self.db.run(|c| past::imports(c)).await
    }
    pub async fn import(&self, thread: &ThreadId) -> Result<Option<Import>> {
        let thread = thread.clone();
        self.db.run(move |c| past::import(c, &thread)).await
    }
    /// Fails when another thread was made of the same session.
    pub async fn import_save(&self, import: &Import) -> Result<()> {
        let import = import.clone();
        self.db.run(move |c| past::import_save(c, &import)).await
    }
    /// The native conversations that began here, whatever became of their threads. An import
    /// has to be saved before its conversation is set, or it counts as one of them.
    pub async fn own_sessions(&self) -> Result<HashSet<String>> {
        self.db.run(|c| past::own_sessions(c)).await
    }
    /// The native conversation of every thread that has one.
    pub async fn sessions(&self) -> Result<Vec<(ThreadId, NativeSession)>> {
        self.db.run(|c| past::sessions(c)).await
    }

    // Timeline
    pub async fn turns(&self, thread: &ThreadId) -> Result<Vec<Turn>> {
        let thread = thread.clone();
        let rows = self.db.run(move |c| turns::list(c, &thread)).await?;
        Ok(decode_all(
            "turns",
            rows,
            |row| &row.id,
            turns::TurnRow::decode,
        ))
    }
    /// Ordinal of the newest turn, also of one that [`Store::turns`] leaves out.
    pub async fn last_turn_ordinal(&self, thread: &ThreadId) -> Result<u32> {
        let thread = thread.clone();
        self.db.run(move |c| turns::last_ordinal(c, &thread)).await
    }
    pub async fn turn_save(&self, turn: &Turn) -> Result<()> {
        let row = turns::TurnRow::encode(turn)?;
        self.db.run(move |c| turns::save(c, &row)).await
    }
    /// The newest `limit` items older than `before`, returned oldest first, and whether older ones remain.
    pub async fn items_before(
        &self,
        thread: &ThreadId,
        before: Option<i64>,
        limit: u32,
    ) -> Result<(Vec<Item>, bool)> {
        let thread = thread.clone();
        let (rows, has_older) = self
            .db
            .run(move |c| items::before(c, &thread, before, limit))
            .await?;
        Ok((
            decode_all("items", rows, |row| &row.id, items::StoredItem::decode),
            has_older,
        ))
    }
    /// User and assistant items only, oldest first, for transcripts and exports.
    pub async fn messages(&self, thread: &ThreadId) -> Result<Vec<Item>> {
        let thread = thread.clone();
        let rows = self.db.run(move |c| items::messages(c, &thread)).await?;
        Ok(decode_all(
            "items",
            rows,
            |row| &row.id,
            items::StoredItem::decode,
        ))
    }
    /// Insert or replace, all in one transaction. Keeps the search index current.
    ///
    /// Saving a streaming item again and again is cheap: while text streams it is not
    /// indexed, and a save that leaves the item where it is rewrites three columns.
    pub async fn items_save(&self, thread: &ThreadId, items: Vec<Item>) -> Result<()> {
        let thread = thread.clone();
        let rows = items
            .iter()
            .map(items::NewItem::encode)
            .collect::<Result<Vec<_>>>()?;
        self.db
            .run(move |c| items::save_all(c, &thread, &rows))
            .await
    }
    pub async fn item(&self, thread: &ThreadId, id: &ItemId) -> Result<Option<Item>> {
        let (thread, id) = (thread.clone(), id.clone());
        let row = self.db.run(move |c| items::one(c, &thread, &id)).await?;
        row.map(items::StoredItem::decode).transpose()
    }

    /// Highest item ordinal used, 0 when empty.
    pub async fn last_ordinal(&self, thread: &ThreadId) -> Result<i64> {
        let thread = thread.clone();
        self.db.run(move |c| items::last_ordinal(c, &thread)).await
    }
    /// Deletes the turn with this ordinal, every later turn, and their items.
    ///
    /// Requests waiting on those turns go too. Items outside any turn go when they sit
    /// after the first removed item. Attachments left without a use count as uploaded
    /// `now`, which keeps them for as long as a fresh upload.
    pub async fn truncate(
        &self,
        thread: &ThreadId,
        turn_ordinal: u32,
        now: Millis,
    ) -> Result<(Vec<TurnId>, Vec<ItemId>)> {
        let thread = thread.clone();
        self.db
            .run(move |c| history::truncate(c, &thread, turn_ordinal, now))
            .await
    }
    /// Copies turns up to `turn_ordinal` and their items into `to`, under fresh ids.
    ///
    /// Rows are copied as they are, state included: close them first if they are live.
    pub async fn copy_history(
        &self,
        from: &ThreadId,
        to: &ThreadId,
        turn_ordinal: u32,
    ) -> Result<()> {
        let (from, to) = (from.clone(), to.clone());
        self.db
            .run(move |c| history::copy(c, &from, &to, turn_ordinal))
            .await
    }

    // Subagents and workflows
    pub async fn crew(&self, thread: &ThreadId) -> Result<Crew> {
        let thread = thread.clone();
        let entries = self.db.run(move |c| crew::list(c, &thread)).await?;
        Ok(crew::decode(entries))
    }
    /// Saves who changed. `files` tells where an agent writes down what a member does.
    pub async fn crew_save(
        &self,
        thread: &ThreadId,
        crew: &Crew,
        files: &[(CrewId, String)],
    ) -> Result<()> {
        let thread = thread.clone();
        let entries = crew::NewEntry::all(crew, files)?;
        self.db.run(move |c| crew::save(c, &thread, &entries)).await
    }
    pub async fn crew_file(&self, thread: &ThreadId, id: &CrewId) -> Result<Option<String>> {
        let (thread, id) = (thread.clone(), id.clone());
        self.db.run(move |c| crew::file(c, &thread, &id)).await
    }
    /// Every row inside the row of a subagent, oldest first, also those of agents it started.
    pub async fn crew_work(&self, thread: &ThreadId, row: &ItemId) -> Result<Vec<Item>> {
        let (thread, row) = (thread.clone(), row.clone());
        let rows = self.db.run(move |c| crew::work(c, &thread, &row)).await?;
        let mut items = decode_all("items", rows, |row| &row.id, items::StoredItem::decode);
        items.sort_by_key(|item| item.ordinal);
        Ok(items)
    }

    /// Writes changes that only make sense together: all of them, or none.
    pub async fn save_together(&self, thread: &ThreadId, changes: &Together) -> Result<()> {
        let thread = thread.clone();
        let rows = together::Rows::encode(changes)?;
        self.db
            .run(move |c| together::save(c, &thread, &rows))
            .await
    }

    // Pending requests
    pub async fn requests(&self, thread: &ThreadId) -> Result<Vec<Request>> {
        let thread = thread.clone();
        let rows = self.db.run(move |c| requests::list(c, &thread)).await?;
        Ok(decode_all(
            "requests",
            rows,
            |row| &row.id,
            requests::RequestRow::decode,
        ))
    }
    pub async fn request_save(&self, request: &Request) -> Result<()> {
        let row = requests::RequestRow::encode(request)?;
        self.db.run(move |c| requests::save(c, &row)).await
    }
    pub async fn request_delete(&self, id: &RequestId) -> Result<()> {
        let id = id.clone();
        self.db.run(move |c| requests::delete(c, &id)).await
    }

    // Queue, in order
    pub async fn queue(&self, thread: &ThreadId) -> Result<Vec<QueuedMessage>> {
        let thread = thread.clone();
        let rows = self.db.run(move |c| queue::list(c, &thread)).await?;
        Ok(decode_all(
            "queue",
            rows,
            |row| &row.id,
            queue::QueuedRow::decode,
        ))
    }
    pub async fn queue_set(&self, thread: &ThreadId, queue: Vec<QueuedMessage>) -> Result<()> {
        let thread = thread.clone();
        let rows = queue
            .iter()
            .map(queue::QueuedRow::encode)
            .collect::<Result<Vec<_>>>()?;
        self.db.run(move |c| queue::set(c, &thread, &rows)).await
    }

    pub async fn key_claimed(&self, thread: &ThreadId, key: &str, now: Millis) -> Result<bool> {
        let (thread, key) = (thread.clone(), key.to_owned());
        self.db
            .run(move |c| keys::is_claimed(c, &thread, &key, now))
            .await
    }

    /// True the first time a key is seen for a thread. Keys are kept for 7 days.
    pub async fn claim_key(&self, thread: &ThreadId, key: &str, now: Millis) -> Result<bool> {
        let (thread, key) = (thread.clone(), key.to_owned());
        self.db
            .run(move |c| keys::claim(c, &thread, &key, now))
            .await
    }

    // Attachments (metadata; bytes live on disk)
    pub async fn attachment_add(&self, attachment: &Attachment, now: Millis) -> Result<()> {
        let attachment = attachment.clone();
        self.db
            .run(move |c| attachments::add(c, &attachment, now))
            .await
    }
    /// In the order asked. Unknown ids are left out.
    pub async fn attachments(&self, ids: &[AttachmentId]) -> Result<Vec<Attachment>> {
        let ids = ids.to_vec();
        self.db.run(move |c| attachments::get(c, &ids)).await
    }
    /// Deletes and returns uploads older than `before` that no item or queued message uses.
    pub async fn attachments_prune(&self, before: Millis) -> Result<Vec<AttachmentId>> {
        self.db.run(move |c| attachments::prune(c, before)).await
    }

    pub async fn settings(&self) -> Result<Settings> {
        let stored = self
            .db
            .run(|c| settings::get(c, settings::SETTINGS_KEY))
            .await?;
        settings::decode(stored)
    }
    pub async fn settings_save(&self, settings: &Settings) -> Result<()> {
        let settings = settings.clone();
        self.db
            .run(move |c| settings::save(c, settings::SETTINGS_KEY, &settings))
            .await
    }

    /// The request id of a rate limit reset that may or may not have been used.
    pub async fn reset_request(&self, reset: &str) -> Result<Option<String>> {
        let key = settings::reset_key(reset);
        let stored = self.db.run(move |c| settings::get(c, &key)).await?;
        stored.map(|json| codec::from_json(&json)).transpose()
    }
    /// `None` forgets it: the reset is known to be used or not.
    pub async fn reset_request_set(&self, reset: &str, request: Option<&str>) -> Result<()> {
        let key = settings::reset_key(reset);
        let request = request.map(str::to_owned);
        self.db
            .run(move |c| match request {
                Some(request) => settings::save(c, &key, &request),
                None => settings::remove(c, &key),
            })
            .await
    }

    /// What the watch over the pull request at `url` remembers, in its own form.
    pub async fn pull_request_watch<T>(&self, url: &str) -> Result<Option<T>>
    where
        T: serde::de::DeserializeOwned,
    {
        let key = settings::watch_key(url);
        let stored = self.db.run(move |c| settings::get(c, &key)).await?;
        stored.map(|json| codec::from_json(&json)).transpose()
    }
    /// `None` forgets it.
    pub async fn pull_request_watch_set<T>(&self, url: &str, watch: Option<&T>) -> Result<()>
    where
        T: serde::Serialize + Clone + Send + 'static,
    {
        let key = settings::watch_key(url);
        let watch = watch.cloned();
        self.db
            .run(move |c| match watch {
                Some(watch) => settings::save(c, &key, &watch),
                None => settings::remove(c, &key),
            })
            .await
    }

    /// The agents that answered the last time they were asked.
    pub async fn known_agents(&self) -> Result<Vec<KnownAgent>> {
        let stored = self
            .db
            .run(|c| settings::get(c, settings::AGENTS_KEY))
            .await?;
        stored.map_or(Ok(Vec::new()), |json| codec::from_json(&json))
    }
    pub async fn known_agents_save(&self, agents: Vec<KnownAgent>) -> Result<()> {
        self.db
            .run(move |c| settings::save(c, settings::AGENTS_KEY, &agents))
            .await
    }

    pub async fn schedules(&self) -> Result<Vec<Schedule>> {
        let rows = self.db.run(|c| settings::schedules(c)).await?;
        let read = rows.iter().enumerate().filter_map(|(at, json)| {
            codec::from_json(json)
                .inspect_err(|error| codec::pass_over("schedules", &at.to_string(), error))
                .ok()
        });
        Ok(read.collect())
    }
    pub async fn schedule_save(&self, schedule: &Schedule) -> Result<()> {
        let schedule = schedule.clone();
        self.db
            .run(move |c| settings::schedule_save(c, &schedule))
            .await
    }
    /// Saves a schedule together with who made it: an agent, or a person (`None`).
    /// [`Store::schedule_save`] leaves the maker as it is.
    pub async fn schedule_save_by(
        &self,
        schedule: &Schedule,
        maker: Option<&ScheduleMaker>,
    ) -> Result<()> {
        let (schedule, maker) = (schedule.clone(), maker.cloned());
        self.db
            .run(move |c| {
                settings::schedule_save(c, &schedule)?;
                settings::schedule_set_maker(c, &schedule.id, maker.as_ref())
            })
            .await
    }
    pub async fn schedule_maker(&self, id: &ScheduleId) -> Result<Option<ScheduleMaker>> {
        let id = id.clone();
        let stored = self
            .db
            .run(move |c| settings::schedule_maker(c, &id))
            .await?;
        stored.map(|json| codec::from_json(&json)).transpose()
    }
    pub async fn schedule_delete(&self, id: &ScheduleId) -> Result<()> {
        let id = id.clone();
        self.db
            .run(move |c| settings::schedule_delete(c, &id))
            .await
    }

    // Devices. Hashes are computed by the caller.
    /// The Connect server that this machine is linked to.
    pub async fn connect(&self) -> Result<Option<ConnectAccount>> {
        self.db.run(|c| connect::get(c)).await
    }
    pub async fn connect_set(&self, link: Option<ConnectAccount>) -> Result<()> {
        self.db.run(move |c| connect::set(c, link.as_ref())).await
    }
    /// What browsers may do that come through Connect.
    pub async fn connect_browsers(&self) -> Result<BrowserRule> {
        self.db.run(|c| connect::browsers(c)).await
    }
    pub async fn connect_browsers_set(&self, rule: BrowserRule) -> Result<()> {
        self.db.run(move |c| connect::set_browsers(c, rule)).await
    }

    pub async fn pairing_add(&self, code: PairingCode) -> Result<()> {
        self.db.run(move |c| access::pairing_add(c, &code)).await
    }
    /// The hash and the key of each code that is valid now. One may be used or end meanwhile:
    /// only [`Store::pair`] decides.
    pub async fn pairing_keys(&self, now: Millis) -> Result<Vec<(String, [u8; 32])>> {
        self.db.run(move |c| access::pairing_keys(c, now)).await
    }
    /// Consumes the code and adds the device, whose access becomes the one of the code. `None`
    /// when the code is unknown, used or expired.
    pub async fn pair(
        &self,
        code_hash: &str,
        device: &Device,
        credential: Credential,
        now: Millis,
    ) -> Result<Option<Paired>> {
        let (code_hash, device) = (code_hash.to_owned(), device.clone());
        self.db
            .run(move |c| access::pair(c, &code_hash, device, &credential, now))
            .await
    }
    pub async fn device_add(&self, device: &Device, credential: Credential) -> Result<()> {
        let device = device.clone();
        self.db
            .run(move |c| access::device_add(c, &device, &credential))
            .await
    }
    /// Finds the device and updates `last_seen_at`. `None` when idle for more than 30 days.
    pub async fn device_by(&self, credential: Credential, now: Millis) -> Result<Option<Device>> {
        let row = self
            .db
            .run(move |c| access::device_by(c, &credential, now))
            .await?;
        row.map(access::DeviceRow::decode).transpose()
    }
    pub async fn devices(&self) -> Result<Vec<Device>> {
        let rows = self.db.run(|c| access::devices(c)).await?;
        Ok(decode_all(
            "devices",
            rows,
            |row| &row.id,
            access::DeviceRow::decode,
        ))
    }
    pub async fn device_delete(&self, id: &DeviceId) -> Result<()> {
        let id = id.clone();
        self.db.run(move |c| access::device_delete(c, &id)).await
    }

    /// Ended turns grouped by day, agent and model. Revert and delete keep past usage.
    pub async fn usage(&self, since: Millis, utc_offset_minutes: i32) -> Result<Vec<UsageRow>> {
        self.db
            .run(move |c| usage::by_day(c, since, utc_offset_minutes))
            .await
    }
    /// Like [`Store::usage`] for the 24 hours from `since`, cut at local hours.
    pub async fn usage_by_hour(
        &self,
        since: Millis,
        utc_offset_minutes: i32,
    ) -> Result<Vec<UsageRow>> {
        self.db
            .run(move |c| usage::by_hour(c, since, utc_offset_minutes))
            .await
    }
    pub async fn usage_add(
        &self,
        at: Millis,
        agent: &AgentId,
        model: &str,
        usage: &TokenUsage,
    ) -> Result<()> {
        let (agent, model, usage) = (agent.clone(), model.to_owned(), *usage);
        self.db
            .run(move |c| usage::add(c, at, &agent, &model, &usage))
            .await
    }
    /// How far the files of the agents were read for their usage, by path.
    pub async fn counted_files(&self) -> Result<std::collections::HashMap<String, CountedFile>> {
        self.db.run(|c| counted::files(c)).await
    }
    /// Requests read from a file of `agent`, and how far that file is read now.
    pub async fn counted_save(
        &self,
        agent: &AgentId,
        requests: Vec<CountedRequest>,
        file: CountedFile,
    ) -> Result<()> {
        let agent = agent.clone();
        self.db
            .run(move |c| counted::save(c, &agent, &requests, &file))
            .await
    }
    /// A turn was recorded with its usage: what its files tell of that time is not counted again.
    pub async fn usage_recorded(
        &self,
        thread: &ThreadId,
        since: Millis,
        until: Millis,
    ) -> Result<()> {
        let thread = thread.clone();
        self.db
            .run(move |c| counted::recorded(c, &thread, since, until))
            .await
    }
    pub async fn limits(&self) -> Result<Vec<LimitWindow>> {
        self.db.run(|c| usage::limits(c)).await
    }
    /// Replaces every window of the agents present in `limits`.
    pub async fn limits_save(&self, limits: Vec<LimitWindow>) -> Result<()> {
        self.db.run(move |c| usage::limits_save(c, &limits)).await
    }

    /// Case-insensitive, every word must match, `"quoted"` for a phrase. User text is
    /// escaped, so no input is a syntax error. One hit per thread, best first.
    ///
    /// Titles and branches are searched too, and come before message text. A word must
    /// be found whole, in one title or one message. Archived threads are left out.
    pub async fn search(&self, query: &str, limit: u32) -> Result<Vec<SearchHit>> {
        let Some(expression) = search::match_expression(query).filter(|_| limit > 0) else {
            return Ok(Vec::new());
        };
        self.db
            .run(move |c| search::run(c, &expression, limit))
            .await
    }
}

pub use rustycrew_proto::rpc::SearchHit;
