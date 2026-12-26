//! Follows the workflows of a conversation: runs of many agents that Claude Code reports as
//! one background task.
//!
//! Reports are pieces, not whole states. They can be missing, come twice or late, and tell of
//! an earlier attempt, so an entry only ever moves a member forward.

use crate::{CrewChanges, claude::tools};
use rustycrew_proto::{
    crew::{doing, line, preview},
    *,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Runs of one session that are kept. The oldest ones that are over go first.
const MAX_RUNS: usize = 50;
/// Members of one run. Claude Code stops at a thousand.
const MAX_MEMBERS: usize = 1_000;
const TITLE_CHARS: usize = 120;

#[derive(Debug, Default)]
pub(super) struct Workflows {
    runs: Vec<Workflow>,
}

#[derive(Debug)]
struct Workflow {
    task: Option<String>,
    folder: Option<PathBuf>,
    run: CrewRun,
    members: BTreeMap<u32, Member>,
    /// Claude Code was asked to stop it.
    stopping: bool,
    /// Claude Code counted for the whole run. Without that, the members are added up.
    counted: bool,
    changed: bool,
    touched: BTreeSet<u32>,
}

#[derive(Debug)]
struct Member {
    shown: CrewMember,
    agent: Option<String>,
    /// It never said how it ended: that is concluded from the end of the run.
    assumed: bool,
}

impl Workflows {
    pub fn knows(&self, row: &str) -> bool {
        self.runs.iter().any(|flow| flow.run.row.as_str() == row)
    }

    /// The row of a task.
    pub fn row_of(&self, task: &str) -> Option<&str> {
        let flow = self
            .runs
            .iter()
            .rev()
            .find(|flow| flow.task.as_deref() == Some(task))?;
        Some(flow.run.row.as_str())
    }

    pub fn task_of(&self, row: &str) -> Option<&str> {
        let flow = self.runs.iter().find(|flow| flow.run.row.as_str() == row)?;
        flow.task.as_deref().filter(|_| !flow.run.state.is_over())
    }

    pub fn is_over(&self, row: &str) -> bool {
        self.state(row).is_some_and(CrewState::is_over)
    }

    pub fn is_stopped(&self, row: &str) -> bool {
        self.state(row) == Some(CrewState::Stopped)
    }

    fn state(&self, row: &str) -> Option<CrewState> {
        let flow = self.runs.iter().find(|flow| flow.run.row.as_str() == row)?;
        Some(flow.run.state)
    }

    /// The row of the run in which this agent works now.
    pub fn row_with(&self, agent: &str) -> Option<&str> {
        let flow = self.runs.iter().find(|flow| {
            flow.members.values().any(|member| {
                member.agent.as_deref() == Some(agent) && !member.shown.state.is_over()
            })
        })?;
        Some(flow.run.row.as_str())
    }

    pub fn has_member(&self, agent: &str) -> bool {
        self.row_with(agent).is_some()
    }

    fn get(&mut self, row: &str) -> Option<&mut Workflow> {
        self.runs
            .iter_mut()
            .find(|flow| flow.run.row.as_str() == row)
    }

    /// A run began, or goes on: `about` is what the start of its task or the answer to the
    /// call tells.
    pub fn note(&mut self, row: &str, about: &Value, now: Millis) {
        if !self.knows(row) {
            self.make_room();
            let run = CrewRun::new(row.into(), "Workflow", now);
            self.runs.push(Workflow {
                task: None,
                folder: None,
                run,
                members: BTreeMap::new(),
                stopping: false,
                counted: false,
                changed: true,
                touched: BTreeSet::new(),
            });
        }
        if let Some(flow) = self.get(row) {
            flow.describe(about);
        }
    }

    /// The same task was started once more.
    pub fn reopen(&mut self, row: &str) {
        if let Some(flow) = self.get(row).filter(|flow| flow.run.state.is_over()) {
            flow.run.state = CrewState::Running;
            flow.run.ended_at = None;
            flow.stopping = false;
            flow.changed = true;
        }
    }

    fn make_room(&mut self) {
        if self.runs.len() >= MAX_RUNS
            && let Some(old) = self
                .runs
                .iter()
                .position(|flow| flow.run.state.is_over() && !flow.is_changed())
        {
            self.runs.remove(old);
        }
    }

    pub fn progress(&mut self, row: &str, frame: &Value, now: Millis) {
        if let Some(flow) = self.get(row) {
            flow.count(&frame["usage"]);
            flow.entries(&frame["workflow_progress"], now);
        }
    }

    /// Whatever fails from here on was stopped.
    pub fn stopping(&mut self, row: &str) {
        if let Some(flow) = self.get(row) {
            flow.stopping = true;
        }
    }

    pub fn ended(&mut self, row: &str, frame: &Value, now: Millis) {
        if let Some(flow) = self.get(row) {
            flow.count(&frame["usage"]);
            let state = match frame["status"].as_str() {
                Some("failed") if !flow.stopping => CrewState::Failed,
                Some("failed" | "stopped" | "killed") => CrewState::Stopped,
                _ => CrewState::Done,
            };
            let said = frame["summary"].as_str().and_then(preview);
            flow.end(state, said, now);
        }
    }

    pub fn stop(&mut self, row: &str, now: Millis) {
        if let Some(flow) = self.get(row) {
            flow.stop(now);
        }
    }

    /// The process is gone, and every run with it.
    pub fn stop_all(&mut self, now: Millis) {
        self.runs.iter_mut().for_each(|flow| flow.stop(now));
    }

    /// A member asks the user something.
    pub fn asked(&mut self, agent: &str, request: &str) {
        let found = self.runs.iter_mut().find_map(|flow| {
            let mut members = flow.members.iter_mut();
            let (index, member) =
                members.find(|(_, member)| member.agent.as_deref() == Some(agent))?;
            (!member.shown.state.is_over()).then_some((*index, member, &mut flow.touched))
        });
        if let Some((index, member, touched)) = found {
            member.shown.state = CrewState::Waiting;
            member.shown.request = Some(request.into());
            touched.insert(index);
        }
    }

    /// The user answered, or nobody waits for it any more.
    pub fn answered(&mut self, request: &str) {
        for flow in &mut self.runs {
            for (index, member) in &mut flow.members {
                let shown = &mut member.shown;
                if shown
                    .request
                    .as_ref()
                    .is_some_and(|id| id.as_str() == request)
                {
                    shown.request = None;
                    shown.state = CrewState::Running;
                    flow.touched.insert(*index);
                }
            }
        }
    }

    pub fn take(&mut self) -> Option<CrewChanges> {
        let mut changes = CrewChanges::default();
        for flow in &mut self.runs {
            flow.take(&mut changes);
        }
        (!changes.crew.is_empty()).then_some(changes)
    }
}

impl Workflow {
    fn is_changed(&self) -> bool {
        self.changed || !self.touched.is_empty()
    }

    fn describe(&mut self, about: &Value) {
        let before = self.run.clone();
        let text = |keys: [&str; 2]| {
            let found = keys.iter().find_map(|key| about[*key].as_str());
            found.filter(|text| !text.trim().is_empty())
        };
        if let Some(name) = text(["workflow_name", "workflowName"]) {
            self.run.name = line(name, TITLE_CHARS);
        }
        if let Some(what) =
            text(["description", "summary"]).map(|what| line(what, CREW_PREVIEW_CHARS))
            && what != self.run.name
        {
            self.run.about = Some(what);
        }
        if let Some(task) = text(["task_id", "taskId"]) {
            self.task = Some(task.to_owned());
        }
        if let Some(folder) = text(["transcriptDir", "transcript_dir"]).map(Path::new)
            && self.folder.as_deref() != Some(folder)
        {
            self.folder = Some(folder.to_owned());
            // Those that were known before can be opened now.
            self.touched.extend(self.members.keys());
        }
        self.run.can_stop = self.task.is_some() && !self.run.state.is_over();
        self.changed |= self.run != before;
    }

    fn count(&mut self, usage: &Value) {
        let before = (self.run.tokens, self.run.tool_calls);
        if let Some(tokens) = usage["total_tokens"].as_u64() {
            self.counted = true;
            self.run.tokens = self.run.tokens.max(Some(tokens));
        }
        self.run.tool_calls = self.run.tool_calls.max(number(&usage["tool_uses"]));
        self.changed |= (self.run.tokens, self.run.tool_calls) != before;
    }

    fn entries(&mut self, entries: &Value, now: Millis) {
        for entry in entries.as_array().into_iter().flatten() {
            match entry["type"].as_str() {
                Some("workflow_phase") => {
                    self.phase(&entry["index"], &entry["title"]);
                }
                Some("workflow_agent") => {
                    self.phase(&entry["phaseIndex"], &entry["phaseTitle"]);
                    self.member(entry, now);
                }
                _ => {}
            }
        }
        if !self.counted {
            self.add_up();
        }
    }

    fn add_up(&mut self) {
        let shown = || self.members.values().map(|member| &member.shown);
        let tokens = shown()
            .filter_map(|member| member.tokens)
            .reduce(|a, b| a + b);
        let calls = shown()
            .filter_map(|member| member.tool_calls)
            .reduce(u32::saturating_add);
        self.changed |= (self.run.tokens, self.run.tool_calls) != (tokens, calls);
        (self.run.tokens, self.run.tool_calls) = (tokens, calls);
    }

    fn phase(&mut self, index: &Value, title: &Value) {
        let (Some(index), Some(title)) = (number(index), title.as_str()) else {
            return;
        };
        let title = line(title, TITLE_CHARS);
        let phases = &mut self.run.phases;
        let at = phases.partition_point(|phase| phase.index < index);
        match phases.get_mut(at).filter(|phase| phase.index == index) {
            Some(known) if known.title == title => return,
            Some(known) => known.title = title,
            None => phases.insert(at, CrewPhase { index, title }),
        }
        self.changed = true;
    }

    fn member(&mut self, entry: &Value, now: Millis) {
        let Some(index) = number(&entry["index"]) else {
            return;
        };
        if self.members.len() >= MAX_MEMBERS && !self.members.contains_key(&index) {
            return;
        }
        let id = CrewId {
            row: self.run.row.clone(),
            index: Some(index),
        };
        let is_over = self.run.state.is_over();
        let member = self.members.entry(index).or_insert_with(|| {
            let begun = date(&entry["queuedAt"]).or(date(&entry["startedAt"]));
            self.touched.insert(index);
            Member {
                shown: CrewMember::new(id, "", begun.unwrap_or(now)),
                agent: None,
                assumed: false,
            }
        });
        let before = (member.shown.clone(), member.agent.clone());
        let is_stopped = self.stopping || self.run.state == CrewState::Stopped;
        member.merge(entry, is_stopped, now);
        if is_over && !member.shown.state.is_over() {
            member.assume_stopped(now);
        }
        if (&member.shown, &member.agent) != (&before.0, &before.1) {
            self.touched.insert(index);
        }
    }

    fn end(&mut self, state: CrewState, said: Option<String>, now: Millis) {
        self.run.result = said.or(self.run.result.take());
        if !self.run.state.is_over() {
            self.run.state = state;
            self.run.ended_at = Some(now);
        }
        self.run.can_stop = false;
        self.changed = true;
        for (index, member) in &mut self.members {
            if !member.shown.state.is_over() {
                member.assume_stopped(now);
                self.touched.insert(*index);
            }
        }
    }

    fn stop(&mut self, now: Millis) {
        if !self.run.state.is_over() {
            self.end(CrewState::Stopped, None, now);
        }
    }

    fn take(&mut self, changes: &mut CrewChanges) {
        if std::mem::take(&mut self.changed) {
            changes.crew.runs.push(self.run.clone());
        }
        for index in std::mem::take(&mut self.touched) {
            let Some(member) = self.members.get_mut(&index) else {
                continue;
            };
            let file = self.folder.as_deref().zip(member.agent.as_deref());
            let file = file.and_then(|(folder, agent)| file_of(folder, agent));
            member.shown.can_open = file.is_some();
            changes.crew.members.push(member.shown.clone());
            if let Some(file) = file {
                changes.files.push((member.shown.id.clone(), file));
            }
        }
    }
}

impl Member {
    fn assume_stopped(&mut self, now: Millis) {
        self.shown.stop(now);
        self.assumed = true;
    }

    fn merge(&mut self, entry: &Value, is_stopped: bool, now: Millis) {
        let shown = &mut self.shown;
        let attempt = number(&entry["attempt"]).unwrap_or(shown.attempt);
        if attempt < shown.attempt {
            return;
        }
        if attempt > shown.attempt {
            self.agent = None;
            self.assumed = false;
            *shown = CrewMember {
                phase: shown.phase,
                title: std::mem::take(&mut shown.title),
                role: shown.role.take(),
                model: shown.model.take(),
                prompt: shown.prompt.take(),
                attempt,
                ..CrewMember::new(shown.id.clone(), "", shown.created_at)
            };
        }
        let said = state(entry, is_stopped);
        // What is over stays over, and who began does not go back into the queue.
        let is_late = match (shown.state, said) {
            (known, said) if known.is_over() => !(self.assumed && said.is_over()),
            (CrewState::Running | CrewState::Waiting, CrewState::Queued) => true,
            _ => false,
        };
        self.describe(entry);
        self.count(entry);
        if is_late {
            return;
        }
        let shown = &mut self.shown;
        let last = date(&entry["lastProgressAt"]);
        shown.started_at = date(&entry["startedAt"]).or(shown.started_at);
        if said != CrewState::Queued && shown.started_at.is_none() && !said.is_over() {
            shown.started_at = Some(last.unwrap_or(now));
        }
        // It waits until it is told that the user answered.
        if !(shown.state == CrewState::Waiting && said == CrewState::Running) {
            shown.state = said;
        }
        self.act(entry, last.unwrap_or(now));
        if said.is_over() {
            self.assumed = false;
            let shown = &mut self.shown;
            let lasted = date(&entry["durationMs"]);
            let end = shown.started_at.zip(lasted).map(|(from, ms)| from + ms);
            let end = end.or(last).unwrap_or(now);
            shown.ended_at = Some(end);
            shown.settle(end);
        }
    }

    fn describe(&mut self, entry: &Value) {
        let shown = &mut self.shown;
        let text = |key: &str| {
            let text = entry[key].as_str();
            text.filter(|text| !text.trim().is_empty())
        };
        if let Some(label) = text("label") {
            shown.title = line(label, TITLE_CHARS);
        }
        let short = |key: &str| text(key).map(|text| line(text, TITLE_CHARS));
        shown.phase = number(&entry["phaseIndex"]).or(shown.phase);
        shown.role = short("agentType").or(shown.role.take());
        shown.model = short("model").or(shown.model.take());
        shown.cached |= entry["cached"].as_bool().unwrap_or(false);
        shown.prompt = text("promptPreview")
            .and_then(preview)
            .or(shown.prompt.take());
        let result = text("resultPreview").or(text("error").filter(|_| entry["skipped"] != true));
        shown.result = result.and_then(preview).or(shown.result.take());
        self.agent = text("agentId").map(str::to_owned).or(self.agent.take());
    }

    fn count(&mut self, entry: &Value) {
        let shown = &mut self.shown;
        shown.tokens = shown.tokens.max(entry["tokens"].as_u64());
        shown.tool_calls = shown.tool_calls.max(number(&entry["toolCalls"]));
    }

    /// Only the last call is told, and only while the member works or as it ends.
    fn act(&mut self, entry: &Value, at: Millis) {
        let Some(name) = entry["lastToolName"].as_str() else {
            return;
        };
        let kind = tools::kind(name);
        let about = entry["lastToolSummary"].as_str().unwrap_or_default();
        let text = doing(kind, &tools::titled(name, about));
        let actions = &mut self.shown.actions;
        if actions.last().is_none_or(|last| last.text != text) {
            if let Some(last) = actions.last_mut() {
                last.ended_at.get_or_insert(at);
            }
            actions.push(CrewAction::new(kind, text.clone(), at));
            let extra = actions.len().saturating_sub(CREW_ACTIONS);
            actions.drain(..extra);
        }
        self.shown.now = Some(text);
    }
}

fn state(entry: &Value, is_stopped: bool) -> CrewState {
    let was_stopped = is_stopped
        || entry["skipped"] == true
        || matches!(entry["endedWithRun"].as_str(), Some("stopped" | "killed"));
    match entry["state"].as_str() {
        Some("done") => CrewState::Done,
        Some("error" | "failed") if was_stopped => CrewState::Stopped,
        Some("error" | "failed") => CrewState::Failed,
        // Claude Code says `start` both for who waits for a place and for who just got one.
        Some("start") if date(&entry["startedAt"]).is_none() => CrewState::Queued,
        _ => CrewState::Running,
    }
}

/// The transcript of one member. Its id comes from outside, and may not lead elsewhere.
fn file_of(folder: &Path, agent: &str) -> Option<PathBuf> {
    let is_plain = (1..=128).contains(&agent.len())
        && agent
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    is_plain.then(|| folder.join(format!("agent-{agent}.jsonl")))
}

fn number(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok()
}

fn date(value: &Value) -> Option<Millis> {
    // JavaScript may write a fraction.
    value.as_f64().map(|ms| ms as Millis)
}

#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
