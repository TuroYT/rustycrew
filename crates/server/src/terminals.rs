//! Terminals of every project and thread, and which clients watch them.

use crate::util::lock;
use crate::{
    Shared,
    api::{is_pending, trust},
    hub::{ClientId, Hub},
    util::{first_chars, internal, new_id, now},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rustycrew_platform::program::Program;
use rustycrew_proto::{rpc::*, *};
use rustycrew_term::{TermError, TermEvent, TermSpec, Terminal};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    time::Duration,
};
use tokio::{
    sync::broadcast::{self, error::RecvError, error::TryRecvError},
    task::AbortHandle,
};

const MAX_TERMINALS: usize = 64;
const MAX_TITLE: usize = 60;
/// Output joined into one frame while a program prints a lot.
const MAX_CHUNK: usize = 64 * 1024;
/// A client with more unread frames than this gets no terminal output until it catches up.
/// A flood then skips old output instead of making the client lose its other frames.
const MAX_WAITING: usize = 32;
const WAITING_POLL: Duration = Duration::from_millis(20);
/// How often the program in front of each shell is looked at.
const FOREGROUND_POLL: Duration = Duration::from_millis(700);
/// Slightly more than the time a closing terminal gives its programs.
const SHUTDOWN_WAIT: Duration = Duration::from_millis(2500);

#[derive(Default)]
pub struct Terminals {
    // Ids sort by creation time.
    entries: Mutex<BTreeMap<TerminalId, Entry>>,
}

struct Entry {
    info: TerminalInfo,
    /// The title while the shell is in front: `Terminal 2`, or the command it was opened with.
    base: String,
    terminal: Terminal,
    watchers: HashMap<ClientId, AbortHandle>,
}

impl Drop for Entry {
    fn drop(&mut self) {
        for watcher in self.watchers.values() {
            watcher.abort();
        }
    }
}

impl Terminals {
    pub fn new() -> Self {
        Self::default()
    }

    fn entries(&self) -> MutexGuard<'_, BTreeMap<TerminalId, Entry>> {
        lock(&self.entries)
    }

    pub fn list(&self) -> Vec<TerminalInfo> {
        self.entries().values().map(|e| e.info.clone()).collect()
    }

    pub async fn open(&self, app: &Shared, call: TerminalOpen) -> Result<TerminalInfo, RpcError> {
        self.check_room()?;
        let cwd = folder(app, &call.project_id, call.thread_id.as_ref()).await?;
        let shell = app.store.settings().await.map_err(internal)?.shell;
        let (cols, rows) = clamp(call.cols, call.rows);
        let command = call.command.filter(|command| !command.trim().is_empty());
        let base = self.base_title(
            command.as_deref(),
            &call.project_id,
            call.thread_id.as_ref(),
        );
        let info = TerminalInfo {
            id: TerminalId::new(new_id("term")),
            project_id: call.project_id,
            thread_id: call.thread_id,
            title: base.clone(),
            busy: false,
            cwd: cwd.to_string_lossy().into_owned(),
            cols,
            rows,
            exit_code: None,
            created_at: now(),
        };
        let spec = TermSpec {
            cwd,
            shell,
            env: BTreeMap::new(),
            cols,
            rows,
            command,
        };
        let terminal = tokio::task::spawn_blocking(move || Terminal::open(spec))
            .await
            .map_err(internal)?
            .map_err(explain)?;

        Ok(self.add(app, info, base, terminal))
    }

    /// Runs one program in a terminal of the project, named `title`, and ends with it. While one
    /// of this name runs, that one is returned.
    pub(crate) async fn run(
        &self,
        app: &Shared,
        project: ProjectId,
        title: &str,
        spec: TermSpec,
        program: Program,
    ) -> Result<(TerminalInfo, Option<Terminal>), RpcError> {
        /// Two clicks must not start the same program twice.
        static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _alone = STARTING.lock().await;
        let same = |entry: &&Entry| entry.base == title && entry.info.exit_code.is_none();
        if let Some(entry) = self.entries().values().find(same) {
            return Ok((entry.info.clone(), None));
        }
        self.check_room()?;
        folder(app, &project, None).await?;
        let (cols, rows) = clamp(spec.cols, spec.rows);
        let info = TerminalInfo {
            id: TerminalId::new(new_id("term")),
            project_id: project,
            thread_id: None,
            title: title.to_owned(),
            busy: false,
            cwd: spec.cwd.to_string_lossy().into_owned(),
            cols,
            rows,
            exit_code: None,
            created_at: now(),
        };
        let spec = TermSpec { cols, rows, ..spec };
        let terminal = tokio::task::spawn_blocking(move || Terminal::run(spec, program))
            .await
            .map_err(internal)?
            .map_err(explain)?;
        let info = self.add(app, info, title.to_owned(), terminal.clone());
        Ok((info, Some(terminal)))
    }

    /// Keeps a terminal that was just opened and follows it.
    fn add(
        &self,
        app: &Shared,
        info: TerminalInfo,
        base: String,
        terminal: Terminal,
    ) -> TerminalInfo {
        let events = terminal.attach().events;
        {
            let mut entries = self.entries();
            entries.insert(
                info.id.clone(),
                Entry {
                    info: info.clone(),
                    base,
                    terminal: terminal.clone(),
                    watchers: HashMap::new(),
                },
            );
            app.hub.shell(ShellChange::Terminal {
                terminal: info.clone(),
            });
        }
        // Not caught by the subscription when the shell ended before it.
        if let Some(code) = terminal.exit_code() {
            self.exited(app, &info.id, code);
        } else {
            tokio::spawn(watch_exit(app.clone(), info.id.clone(), events));
            tokio::spawn(watch_foreground(app.clone(), info.id.clone()));
        }
        self.entries()
            .get(&info.id)
            .map_or(info, |entry| entry.info.clone())
    }

    /// `Terminal 1`, `Terminal 2`, …: the lowest number the thread (or the project, for a
    /// terminal of no thread) is not using. A terminal that runs a command is named after it.
    fn base_title(
        &self,
        command: Option<&str>,
        project: &ProjectId,
        thread: Option<&ThreadId>,
    ) -> String {
        if let Some(command) = command {
            let line = command.trim().lines().next().unwrap_or_default();
            return first_chars(line, MAX_TITLE).to_owned();
        }
        let entries = self.entries();
        let used = entries
            .values()
            .filter(|entry| {
                entry.info.thread_id.as_ref() == thread && entry.info.project_id == *project
            })
            .map(|entry| entry.base.as_str());
        numbered(used)
    }

    /// Looks at what runs in front of the shell and tells everyone when it changed. `false`
    /// once the terminal is closed or ended: there is nothing more to follow.
    fn follow(&self, app: &Shared, id: &TerminalId) -> bool {
        let mut entries = self.entries();
        let Some(entry) = entries.get_mut(id) else {
            return false;
        };
        if entry.info.exit_code.is_some() {
            return false;
        }
        let (title, busy) = shown(&entry.base, entry.terminal.foreground().as_deref());
        if title != entry.info.title || busy != entry.info.busy {
            entry.info.title = title;
            entry.info.busy = busy;
            app.hub.shell(ShellChange::Terminal {
                terminal: entry.info.clone(),
            });
        }
        true
    }

    fn check_room(&self) -> Result<(), RpcError> {
        let entries = self.entries();
        let running = entries.values().filter(|e| e.info.exit_code.is_none());
        if running.count() < MAX_TERMINALS {
            return Ok(());
        }
        Err(RpcError::new(
            ErrorCode::Conflict,
            format!("{MAX_TERMINALS} terminals are already open. Close one first."),
        ))
    }

    fn exited(&self, app: &Shared, id: &TerminalId, code: i32) {
        if let Some(entry) = self.entries().get_mut(id) {
            entry.info.exit_code = Some(code);
            app.hub.shell(ShellChange::Terminal {
                terminal: entry.info.clone(),
            });
        }
    }

    /// Attaching again replaces the client's previous stream.
    pub fn attach(
        &self,
        app: &Shared,
        client: ClientId,
        id: &TerminalId,
    ) -> Result<TerminalReplay, RpcError> {
        let mut entries = self.entries();
        let entry = entries.get_mut(id).ok_or_else(not_found)?;
        // Checked under the lock `detach_all` takes, so no stream outlives its client.
        if app.hub.waiting(client).is_none() {
            return Err(RpcError::new(
                ErrorCode::Conflict,
                "The connection was closed.",
            ));
        }
        let attachment = entry.terminal.attach();
        let replay = TerminalReplay {
            info: entry.info.clone(),
            offset: attachment.offset,
            data: STANDARD.encode(&attachment.retained),
        };
        let stream = Stream {
            hub: app.hub.clone(),
            client,
            id: id.clone(),
            next: attachment.offset + attachment.retained.len() as u64,
        };
        let task = match attachment.exit_code {
            // An event sent before the subscription: tell this client ourselves.
            Some(code) => tokio::spawn(async move { stream.send_exit(code) }),
            None => tokio::spawn(stream.run(entry.terminal.clone(), attachment.events)),
        };
        if let Some(previous) = entry.watchers.insert(client, task.abort_handle()) {
            previous.abort();
        }
        Ok(replay)
    }

    pub fn detach(&self, client: ClientId, id: &TerminalId) {
        if let Some(entry) = self.entries().get_mut(id) {
            entry.stop_watching(client);
        }
    }

    /// The client disconnected.
    pub fn detach_all(&self, client: ClientId) {
        for entry in self.entries().values_mut() {
            entry.stop_watching(client);
        }
    }

    pub fn input(&self, id: &TerminalId, data: &str) -> Result<(), RpcError> {
        let bytes = STANDARD
            .decode(data)
            .map_err(|_| RpcError::new(ErrorCode::Invalid, "Terminal input must be base64."))?;
        let entries = self.entries();
        let entry = entries.get(id).ok_or_else(not_found)?;
        entry.terminal.write(bytes).map_err(explain)
    }

    pub fn resize(
        &self,
        app: &Shared,
        id: &TerminalId,
        cols: u16,
        rows: u16,
    ) -> Result<(), RpcError> {
        let (cols, rows) = clamp(cols, rows);
        let mut entries = self.entries();
        let entry = entries.get_mut(id).ok_or_else(not_found)?;
        if (entry.info.cols, entry.info.rows) == (cols, rows) {
            return Ok(());
        }
        match entry.terminal.resize(cols, rows) {
            Ok(()) => {}
            // Its last output stays on screen, and the window around it may still change.
            Err(TermError::Closed) => return Ok(()),
            Err(error) => return Err(explain(error)),
        }
        entry.info.cols = cols;
        entry.info.rows = rows;
        app.hub.shell(ShellChange::Terminal {
            terminal: entry.info.clone(),
        });
        Ok(())
    }

    pub fn close(&self, app: &Shared, id: &TerminalId) -> Result<(), RpcError> {
        let mut entries = self.entries();
        let entry = entries.remove(id).ok_or_else(not_found)?;
        end(app, &entry);
        Ok(())
    }

    /// Closes terminals of a deleted thread or project. Their programs end now, or within
    /// two seconds for a caller that keeps what is returned and waits for [`ended`].
    pub fn close_for(
        &self,
        app: &Shared,
        thread: Option<&ThreadId>,
        project: Option<&ProjectId>,
    ) -> Vec<Terminal> {
        let mut closed = Vec::new();
        self.entries().retain(|_, entry| {
            let of_thread = thread.is_some() && entry.info.thread_id.as_ref() == thread;
            let of_project = project == Some(&entry.info.project_id);
            if of_thread || of_project {
                end(app, entry);
                closed.push(entry.terminal.clone());
            }
            !(of_thread || of_project)
        });
        closed
    }

    /// Whether a terminal of this thread started the process. See [`Terminal::holds`].
    pub fn hold(&self, thread: &ThreadId, pid: u32) -> bool {
        let entries = self.entries();
        let mut own = entries
            .values()
            .filter(|entry| entry.info.thread_id.as_ref() == Some(thread));
        own.any(|entry| entry.terminal.holds(pid))
    }

    /// Closes everything and waits for the programs to end.
    pub async fn shutdown(&self) {
        let entries = std::mem::take(&mut *self.entries());
        for entry in entries.values() {
            entry.terminal.close();
        }
        ended(entries.values().map(|e| e.terminal.clone()).collect()).await;
    }
}

/// Waits until no program of these closed terminals runs any more.
pub async fn ended(closed: Vec<Terminal>) {
    let gone = async {
        while !closed.iter().all(Terminal::is_over) {
            tokio::time::sleep(WAITING_POLL).await;
        }
    };
    if tokio::time::timeout(SHUTDOWN_WAIT, gone).await.is_err() {
        tracing::warn!("some terminals did not end in time");
    }
}

impl Entry {
    fn stop_watching(&mut self, client: ClientId) {
        if let Some(watcher) = self.watchers.remove(&client) {
            watcher.abort();
        }
    }
}

fn end(app: &Shared, entry: &Entry) {
    entry.terminal.close();
    app.hub.shell(ShellChange::TerminalRemoved {
        id: entry.info.id.clone(),
    });
}

async fn watch_foreground(app: Shared, id: TerminalId) {
    while app.terminals.follow(&app, &id) {
        tokio::time::sleep(FOREGROUND_POLL).await;
    }
}

async fn watch_exit(app: Shared, id: TerminalId, mut events: broadcast::Receiver<TermEvent>) {
    loop {
        match events.recv().await {
            Ok(TermEvent::Exited { code }) => return app.terminals.exited(&app, &id, code),
            // The exit is always the newest event, so falling behind cannot skip it.
            Ok(TermEvent::Output { .. }) | Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
}

/// One terminal's output on its way to one client.
struct Stream {
    hub: Hub,
    client: ClientId,
    id: TerminalId,
    /// Offset of the first byte not sent yet.
    next: u64,
}

impl Stream {
    async fn run(mut self, terminal: Terminal, mut events: broadcast::Receiver<TermEvent>) {
        while self.caught_up().await {
            let (chunk, end) = collect(&mut events).await;
            self.send_output(&chunk);
            match end {
                None => {}
                Some(End::Exited(code)) => return self.send_exit(code),
                Some(End::Closed) => return,
                Some(End::Missed) => {
                    let again = terminal.attach();
                    let sent = self.next.saturating_sub(again.offset);
                    let sent = usize::try_from(sent).unwrap_or(usize::MAX);
                    self.next = self.next.max(again.offset);
                    for part in again
                        .retained
                        .get(sent..)
                        .unwrap_or_default()
                        .chunks(MAX_CHUNK)
                    {
                        self.send_output(part);
                    }
                    if let Some(code) = again.exit_code {
                        return self.send_exit(code);
                    }
                    events = again.events;
                }
            }
        }
    }

    /// False once the client is gone.
    async fn caught_up(&self) -> bool {
        loop {
            let waiting = self.hub.waiting(self.client);
            let congested = self.hub.is_congested(self.client);
            match waiting.zip(congested) {
                None => return false,
                Some((waiting, false)) if waiting <= MAX_WAITING => return true,
                Some(_) => tokio::time::sleep(WAITING_POLL).await,
            }
        }
    }

    fn send_output(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.send(TerminalEvent::Output {
            offset: self.next,
            data: STANDARD.encode(bytes),
        });
        self.next += bytes.len() as u64;
    }

    fn send_exit(&self, code: i32) {
        self.send(TerminalEvent::Exited { code });
    }

    fn send(&self, event: TerminalEvent) {
        let frame = ServerFrame::Terminal {
            terminal_id: self.id.clone(),
            event,
        };
        self.hub.send(self.client, frame);
    }
}

enum End {
    Exited(i32),
    Missed,
    Closed,
}

/// Waits for output, then takes what is already there, up to about [`MAX_CHUNK`].
async fn collect(events: &mut broadcast::Receiver<TermEvent>) -> (Vec<u8>, Option<End>) {
    let mut chunk = Vec::new();
    let mut event = events.recv().await;
    loop {
        match event {
            Ok(TermEvent::Output { data, .. }) => chunk.extend_from_slice(&data),
            Ok(TermEvent::Exited { code }) => return (chunk, Some(End::Exited(code))),
            Err(RecvError::Lagged(_)) => return (chunk, Some(End::Missed)),
            Err(RecvError::Closed) => return (chunk, Some(End::Closed)),
        }
        if chunk.len() >= MAX_CHUNK {
            return (chunk, None);
        }
        event = match events.try_recv() {
            Ok(event) => Ok(event),
            Err(TryRecvError::Empty) => return (chunk, None),
            Err(TryRecvError::Lagged(missed)) => Err(RecvError::Lagged(missed)),
            Err(TryRecvError::Closed) => Err(RecvError::Closed),
        };
    }
}

async fn folder(
    app: &Shared,
    project: &ProjectId,
    thread: Option<&ThreadId>,
) -> Result<PathBuf, RpcError> {
    let missing = |what| {
        RpcError::new(
            ErrorCode::NotFound,
            format!("This {what} no longer exists."),
        )
    };
    let project = app.store.project(project).await.map_err(internal)?;
    let project = project.ok_or_else(|| missing("project"))?;
    let path = match thread {
        Some(id) => {
            let thread = app.store.thread(id).await.map_err(internal)?;
            let thread = thread.ok_or_else(|| missing("thread"))?;
            if thread.project_id != project.id {
                return Err(RpcError::new(
                    ErrorCode::Invalid,
                    "This thread belongs to another project.",
                ));
            }
            if is_pending(&thread.workspace, &project) {
                return Err(RpcError::new(
                    ErrorCode::Conflict,
                    "The worktree of this thread is created with its first message.",
                ));
            }
            trust::check_borrowed(&thread.workspace, &project)?;
            thread.workspace.path
        }
        None => project.path,
    };
    Ok(path.into())
}

/// The lowest `Terminal n` that none of `taken` is.
fn numbered<'a>(taken: impl Iterator<Item = &'a str>) -> String {
    let taken: std::collections::HashSet<&str> = taken.collect();
    (1..)
        .map(|number| format!("Terminal {number}"))
        .find(|title| !taken.contains(title.as_str()))
        .unwrap_or_default()
}

/// The title and whether a program is in front. A program whose name is unknown still
/// makes the terminal busy.
fn shown(base: &str, program: Option<&str>) -> (String, bool) {
    match program {
        None => (base.to_owned(), false),
        Some(name) if name.trim().is_empty() => (base.to_owned(), true),
        Some(name) => (first_chars(name.trim(), MAX_TITLE).to_owned(), true),
    }
}

/// The sizes `rustycrew-term` accepts, so clients are told the real one.
fn clamp(cols: u16, rows: u16) -> (u16, u16) {
    (cols.clamp(2, 1000), rows.clamp(1, 1000))
}

fn not_found() -> RpcError {
    RpcError::new(ErrorCode::NotFound, "This terminal was closed.")
}

fn explain(error: TermError) -> RpcError {
    let code = match &error {
        TermError::Closed => ErrorCode::Conflict,
        TermError::Spawn(_) | TermError::Io(_) => ErrorCode::External,
    };
    let message = match error {
        TermError::Closed => "The program in this terminal has ended.".into(),
        other => other.to_string(),
    };
    RpcError::new(code, message)
}

#[cfg(test)]
mod tests;
