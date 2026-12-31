//! Subagents and workflows: who works in a thread, on what, and how it went.
//!
//! An agent reports its workflows. Ordinary subagents are followed from their rows, the same
//! way for every agent. A run can have hundreds of members that move every second, so changes
//! are collected and go out together a few times per second; an end goes out at once.

use super::{actor::Actor, *};
use crate::api::existing_thread;
use rustycrew_agents::{AgentCommand, CrewChanges, history::Source};
use rustycrew_proto::crew::doing;
use std::collections::BTreeSet;

/// How long a change may wait for others.
const PACE: Duration = Duration::from_millis(400);

/// Those of the current session, by the id clients know.
#[derive(Default)]
pub(super) struct Book {
    runs: HashMap<ItemId, CrewRun>,
    members: HashMap<CrewId, Member>,
    changed_runs: BTreeSet<ItemId>,
    changed_members: BTreeSet<CrewId>,
    files: Vec<(CrewId, String)>,
    /// When the changes must go out. Set while there are some.
    pub flush_at: Option<Instant>,
}

struct Member {
    shown: CrewMember,
    /// The rows behind its actions.
    acts: Vec<ItemId>,
    /// Highest ordinal of a row of its own.
    last: i64,
    calls: u32,
    /// Ids of the agent's requests it waits for.
    asks: Vec<String>,
}

impl Member {
    fn new(shown: CrewMember) -> Self {
        Self {
            shown,
            acts: Vec::new(),
            last: i64::MIN,
            calls: 0,
            asks: Vec::new(),
        }
    }

    /// Takes in one of its own rows.
    fn did(&mut self, item: &Item) {
        let is_new = item.ordinal > self.last;
        self.last = self.last.max(item.ordinal);
        let shown = &mut self.shown;
        let ItemBody::Tool(call) = &item.body else {
            if is_new && !shown.state.is_over() {
                let is_running = shown.actions.iter().any(|act| act.ended_at.is_none());
                shown.now = match &item.body {
                    _ if is_running => return,
                    ItemBody::Reasoning { .. } => Some("Thinking".to_owned()),
                    ItemBody::Assistant { .. } => Some("Writing".to_owned()),
                    _ => return,
                };
            }
            return;
        };
        let action = CrewAction {
            ended_at: item.ended_at.filter(|_| !call.is_running()),
            failed: call.status == ToolStatus::Failed,
            ..CrewAction::new(call.kind, doing(call.kind, &call.title), item.created_at)
        };
        match self.acts.iter().position(|id| *id == item.id) {
            Some(at) => shown.actions[at] = action,
            None if is_new => {
                shown.actions.push(action);
                self.acts.push(item.id.clone());
                self.calls += 1;
                let extra = self.acts.len().saturating_sub(CREW_ACTIONS);
                shown.actions.drain(..extra);
                self.acts.drain(..extra);
            }
            // One that is no longer among the last few.
            None => return,
        }
        shown.tool_calls = shown.tool_calls.max(Some(self.calls));
        if !shown.state.is_over() {
            let running = shown.actions.iter().rfind(|act| act.ended_at.is_none());
            shown.now = running.map(|act| act.text.clone());
        }
    }

    /// Takes in what its row tells.
    fn row(&mut self, mut told: CrewMember) {
        let known = &mut self.shown;
        told.tool_calls = told.tool_calls.max(known.tool_calls);
        told.tokens = told.tokens.max(known.tokens);
        told.model = told.model.or(known.model.take());
        told.actions = std::mem::take(&mut known.actions);
        if told.state.is_over() {
            self.asks.clear();
            told.settle(told.ended_at.unwrap_or_else(now));
        } else {
            told.now = told.now.or(known.now.take());
        }
        *known = told;
    }

    /// Shows whether it waits for the user. `requests` has the open ones, by the agent's id.
    fn wait(&mut self, requests: &HashMap<String, Request>) {
        self.asks.retain(|native| requests.contains_key(native));
        let shown = &mut self.shown;
        let asked = self.asks.first().and_then(|native| requests.get(native));
        shown.request = asked.map(|request| request.id.clone());
        shown.state = match (asked, shown.state) {
            (_, state) if state.is_over() => return,
            (Some(_), _) => CrewState::Waiting,
            (None, CrewState::Waiting) => CrewState::Running,
            (None, state) => state,
        };
    }
}

impl Book {
    fn soon(&mut self, at_once: bool) {
        let due = Instant::now() + if at_once { Duration::ZERO } else { PACE };
        self.flush_at = Some(self.flush_at.map_or(due, |known| known.min(due)));
    }

    fn change(&mut self, id: &CrewId, change: impl FnOnce(&mut Member)) {
        let Some(member) = self.members.get_mut(id) else {
            return;
        };
        let before = member.shown.clone();
        change(member);
        if member.shown != before {
            let at_once = member.shown.state != before.state;
            self.changed_members.insert(id.clone());
            self.soon(at_once);
        }
    }

    /// A row was written. `stops` tells that the agent can stop its background work.
    pub fn see(&mut self, item: &Item, stops: bool) {
        if let Some(mut told) = CrewMember::of(item) {
            let is_background = matches!(&item.body, ItemBody::Tool(call) if call.background);
            told.can_stop = stops && is_background && !told.state.is_over();
            let id = told.id.clone();
            if self.members.contains_key(&id) {
                self.change(&id, |member| member.row(told));
            } else {
                self.members.insert(id.clone(), Member::new(told));
                self.changed_members.insert(id);
                self.soon(true);
            }
        }
        if let Some(told) = CrewRun::of(item) {
            self.run_row(told);
        }
        if let Some(parent) = &item.parent_id {
            let id = CrewId {
                row: parent.clone(),
                index: None,
            };
            self.change(&id, |member| member.did(item));
        }
    }

    /// The row of a run only counts where its agent did not tell more.
    fn run_row(&mut self, told: CrewRun) {
        match self.runs.get_mut(&told.row) {
            Some(known) if known.state.is_over() || !told.state.is_over() => {}
            Some(known) => {
                known.state = told.state;
                known.ended_at = told.ended_at;
                known.can_stop = false;
                self.changed_runs.insert(told.row);
                self.soon(true);
            }
            None => {
                self.changed_runs.insert(told.row.clone());
                self.runs.insert(told.row.clone(), told);
                self.soon(true);
            }
        }
    }

    /// Takes in what the agent tells of its runs. `item_id` finds the row of a key.
    fn report(
        &mut self,
        changes: CrewChanges,
        item_id: impl Fn(&str) -> Option<ItemId>,
        requests: &HashMap<String, Request>,
    ) {
        for mut run in changes.crew.runs {
            let Some(row) = item_id(run.row.as_str()) else {
                continue;
            };
            run.row = row.clone();
            let known = self.runs.insert(row.clone(), run.clone());
            let at_once = known.is_none_or(|known| known.state != run.state);
            self.changed_runs.insert(row);
            self.soon(at_once);
        }
        for mut told in changes.crew.members {
            let Some(row) = item_id(told.id.row.as_str()) else {
                continue;
            };
            told.id.row = row;
            let asks: Vec<String> = told
                .request
                .take()
                .iter()
                .map(ToString::to_string)
                .collect();
            let id = told.id.clone();
            let known = self.members.get(&id).map(|known| known.shown.state);
            let mut member = Member::new(told);
            member.asks = asks;
            member.wait(requests);
            let at_once = known != Some(member.shown.state);
            self.members.insert(id.clone(), member);
            self.changed_members.insert(id);
            self.soon(at_once);
        }
        for (mut id, file) in changes.files {
            if let Some(row) = item_id(id.row.as_str()) {
                id.row = row;
                self.files.push((id, file.to_string_lossy().into_owned()));
            }
        }
    }

    /// A request was made, by the member with the row `asker` if that is known, or closed.
    fn follow_requests(
        &mut self,
        asker: Option<(ItemId, String)>,
        requests: &HashMap<String, Request>,
    ) {
        if let Some((row, native)) = asker
            && let Some(member) = self.members.get_mut(&CrewId { row, index: None })
            && !member.shown.state.is_over()
            && !member.asks.contains(&native)
        {
            member.asks.push(native);
        }
        let asking = self.members.iter().filter(|(_, member)| {
            !member.asks.is_empty() || member.shown.state == CrewState::Waiting
        });
        let asking: Vec<CrewId> = asking.map(|(id, _)| id.clone()).collect();
        for id in asking {
            self.change(&id, |member| member.wait(requests));
        }
    }

    /// The agent is gone, and everybody with it.
    pub fn stop_all(&mut self) {
        let now = now();
        for (row, run) in &mut self.runs {
            if !run.state.is_over() {
                run.stop(now);
                self.changed_runs.insert(row.clone());
            }
        }
        for (id, member) in &mut self.members {
            if !member.shown.state.is_over() {
                member.shown.stop(now);
                self.changed_members.insert(id.clone());
            }
        }
        if !self.changed_runs.is_empty() || !self.changed_members.is_empty() {
            self.soon(true);
        }
    }

    /// Members of runs at work. Subagents called alone have a row that is counted.
    pub fn at_work(&self) -> usize {
        let members = self.members.values().filter(|member| {
            let state = member.shown.state;
            member.shown.id.index.is_some()
                && matches!(state, CrewState::Running | CrewState::Waiting)
        });
        members.count()
    }

    fn take(&mut self) -> (Crew, Vec<(CrewId, String)>) {
        self.flush_at = None;
        let runs = std::mem::take(&mut self.changed_runs);
        let runs = runs.iter().filter_map(|row| self.runs.get(row).cloned());
        let members = std::mem::take(&mut self.changed_members);
        let members = members.iter().filter_map(|id| self.members.get(id));
        let crew = Crew::new(
            runs.collect(),
            members.map(|member| member.shown.clone()).collect(),
        );
        (crew, std::mem::take(&mut self.files))
    }

    /// Forgets the session, once everything was written.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// These rows are gone.
    pub fn forget(&mut self, rows: &[ItemId]) {
        self.runs.retain(|row, _| !rows.contains(row));
        self.members.retain(|id, _| !rows.contains(&id.row));
    }
}

impl Actor {
    pub(super) fn crew_reported(&mut self, changes: CrewChanges) {
        let timeline = &self.timeline;
        let find = |key: &str| timeline.item_id(key);
        self.crew.report(changes, find, &self.requests);
    }

    /// `asked` is the row a new request is about, with the agent's id of the request.
    pub(super) fn crew_waits(&mut self, asked: Option<(&ItemId, &str)>) {
        let asker = asked.and_then(|(item, native)| {
            let member = self.timeline.member_of(item)?;
            Some((member, native.to_owned()))
        });
        self.crew.follow_requests(asker, &self.requests);
    }

    pub(super) fn crew_saw(&mut self, item: &Item) {
        let stops = self
            .live
            .as_ref()
            .is_some_and(|live| capabilities(live.driver()).stop_tasks);
        self.crew.see(item, stops);
    }

    /// Writes down and tells who changed.
    pub(super) async fn flush_crew(&mut self) -> Reply<()> {
        if self.crew.flush_at.is_none() {
            return Ok(());
        }
        let (crew, files) = self.crew.take();
        if crew.is_empty() {
            return Ok(());
        }
        let mut gate = self.app.hub.gate(&self.id).await;
        let store = &self.app.store;
        let saved = store.crew_save(&self.id, &crew, &files).await;
        // It is what they do, whatever the store says.
        gate.publish(ThreadChange::Crew { crew });
        saved.map_err(internal)?;
        if self.follow_rows(self.live.is_some()) {
            self.save_thread(&gate).await?;
        }
        Ok(())
    }

    async fn crew_stop(&mut self, who: CrewId) -> Reply<()> {
        let can_stop = match who.index {
            // A run, or a subagent called alone.
            None => {
                let run = self.crew.runs.get(&who.row).map(|run| run.can_stop);
                let member = self.crew.members.get(&who).map(|m| m.shown.can_stop);
                run.or(member)
            }
            Some(_) => self.crew.members.get(&who).map(|m| m.shown.can_stop),
        };
        if can_stop != Some(true) {
            return conflict("This agent has already ended, or cannot be stopped by itself.");
        }
        let key = self.timeline.key_of(&who.row).map(str::to_owned);
        let sent = key.zip(self.live.as_ref()).is_some_and(|(key, live)| {
            let command = AgentCommand::StopTask { key };
            live.session.commands.try_send(command).is_ok()
        });
        if sent {
            Ok(())
        } else {
            conflict("The agent does not listen any more. Try again in a moment.")
        }
    }
}

/// Stops everybody in a thread whose agent is not there: a copy, or one that was lost.
pub(super) async fn stop_left(app: &Shared, thread: &ThreadId) -> Reply<()> {
    let mut crew = app.store.crew(thread).await.map_err(internal)?;
    crew.runs.retain(|run| !run.state.is_over());
    crew.members.retain(|member| !member.state.is_over());
    if crew.is_empty() {
        return Ok(());
    }
    let now = now();
    crew.runs.iter_mut().for_each(|run| run.stop(now));
    crew.members.iter_mut().for_each(|member| member.stop(now));
    let saved = app.store.crew_save(thread, &crew, &[]).await;
    saved.map_err(internal)
}

impl Engine {
    pub async fn crew_stop(&self, app: &Shared, id: &ThreadId, who: CrewId) -> Reply<()> {
        self.ask(app, id, |actor| Box::pin(actor.crew_stop(who)))
            .await
    }

    /// What one member wrote and did: from its rows, or from the file its agent keeps.
    pub async fn crew_work(&self, app: &Shared, call: CrewWorkGet) -> Reply<CrewWork> {
        let store = &app.store;
        let CrewWorkGet {
            thread_id,
            id,
            from,
        } = call;
        let thread = existing_thread(app, &thread_id).await?;
        let gate = app.hub.gate(&thread_id).await;
        let crew = store.crew(&thread_id).await.map_err(internal)?;
        let Some(member) = crew.member(&id).cloned() else {
            return not_found("This agent is no longer part of the conversation.");
        };
        let open = !member.state.is_over();
        if id.index.is_some() {
            let file = store.crew_file(&thread_id, &id).await.map_err(internal)?;
            drop(gate);
            let Some(file) = file else {
                return conflict("This agent has not written anything down yet.");
            };
            return self.work_in_file(app, &thread, id, file, from, open).await;
        }
        let mut items = store
            .crew_work(&thread_id, &id.row)
            .await
            .map_err(internal)?;
        for live in gate.live() {
            if let Some(item) = items.iter_mut().find(|item| item.id == live.id) {
                *item = live;
            }
        }
        let row = store.item(&thread_id, &id.row).await.map_err(internal)?;
        drop(gate);
        let prompt = row.and_then(|row| match row.body {
            ItemBody::Tool(call) => call.input["prompt"].as_str().map(str::to_owned),
            _ => None,
        });
        items.retain(|item| item.ordinal >= from);
        let cut = limits::page(&mut items);
        Ok(CrewWork {
            prompt,
            items,
            cut,
            open,
        })
    }

    async fn work_in_file(
        &self,
        app: &Shared,
        thread: &Thread,
        id: CrewId,
        file: String,
        from: i64,
        open: bool,
    ) -> Reply<CrewWork> {
        let settings = app.store.settings().await.map_err(internal)?;
        let launch = app.catalog.launch(&thread.config.agent, &settings);
        let Some(source) = launch.as_ref().and_then(Source::of) else {
            return conflict("The agent of this thread does not keep the work of its agents.");
        };
        let folder = std::path::PathBuf::from(&thread.workspace.path);
        let read = tokio::task::spawn_blocking(move || {
            source.work(Path::new(&file), &folder, &id, from, open, &limits::body)
        });
        let read = read.await.map_err(internal)?;
        let mut work = read.map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => RpcError::new(
                ErrorCode::NotFound,
                "The agent has deleted what it wrote down about this work, or has yet to write it.",
            ),
            _ => RpcError::new(
                ErrorCode::External,
                format!("The work of this agent could not be read: {error}."),
            ),
        })?;
        work.cut |= limits::page(&mut work.items);
        Ok(work)
    }
}
