//! Subagents and workflows, which Claude Code runs as tasks with an id of their own.

use super::*;

const WORKFLOW: &str = "local_workflow";

impl Machine {
    /// A subagent, a workflow or a command began, in the background or not.
    pub(super) fn task_started(&mut self, frame: &Value) {
        let Some(task) = frame["task_id"].as_str() else {
            return;
        };
        if let Some(call) = frame["tool_use_id"].as_str() {
            let first = self.first_calls.entry(task.to_owned());
            first.or_insert_with(|| call.to_owned());
            if frame["is_backgrounded"] == true {
                self.running.insert(task.to_owned(), call.to_owned());
            }
        }
        if frame["task_type"] == WORKFLOW {
            let row = self.workflow_row(frame, task);
            self.workflows.reopen(&row);
            self.workflows.note(&row, frame, usage::now());
        } else if let Some(row) = frame["tool_use_id"].as_str() {
            self.note_task(row, task);
        }
    }

    fn note_task(&mut self, row: &str, task: &str) {
        let known = self.rows.get(row);
        if known.is_some_and(|row| row.call.agent.is_some()) {
            self.task_ids.insert(row.to_owned(), task.to_owned());
        }
    }

    /// The row of a workflow. One that no call of this session started gets a row too: it was
    /// started by a command, or goes on from before.
    fn workflow_row(&mut self, frame: &Value, task: &str) -> String {
        if let Some(row) = self.workflows.row_of(task) {
            return row.to_owned();
        }
        let call = frame["tool_use_id"].as_str();
        let row = call.map_or_else(|| format!("task:{task}"), str::to_owned);
        if !self.rows.contains_key(&row) {
            self.open_row(
                &row,
                "Workflow",
                json!({ "name": frame["workflow_name"] }),
                None,
            );
            if let Some(open) = self.rows.get_mut(&row) {
                open.call.background = true;
                let body = ItemBody::Tool(open.call.clone());
                self.item(&row, None, body);
            }
        }
        row
    }

    /// Returns whether the frame was about a workflow.
    pub(super) fn workflow_progress(&mut self, frame: &Value) -> bool {
        let task = frame["task_id"].as_str().unwrap_or_default();
        if self.workflows.row_of(task).is_none() && !frame["workflow_progress"].is_array() {
            return false;
        }
        let row = self.workflow_row(frame, task);
        let now = usage::now();
        self.workflows.note(&row, &json!({ "task_id": task }), now);
        self.workflows.progress(&row, frame, now);
        true
    }

    /// What the answer to a call tells about the work it left behind.
    pub(super) fn launched(&mut self, id: &str, result: &Value) {
        if result["taskType"] == WORKFLOW {
            self.workflows.note(id, result, usage::now());
        } else if let Some(task) = result["agentId"].as_str() {
            self.note_task(id, task);
        }
        // It was over before its call returned.
        if self.workflows.is_over(id)
            && let Some(row) = self.rows.get_mut(id)
            && row.call.background
        {
            row.call.background = false;
            row.call.status = ToolStatus::Completed;
        }
    }

    pub(super) fn task_ended(&mut self, frame: &Value) {
        if let Some(task) = frame["task_id"].as_str() {
            self.running.remove(task);
        }
        self.background_done(frame);
    }

    /// Every task that runs in the background now. One that left the list without saying
    /// that it ended is over too.
    pub(super) fn background_listed(&mut self, frame: &Value) {
        let Some(tasks) = frame["tasks"].as_array() else {
            return;
        };
        let now: HashSet<String> = tasks
            .iter()
            .filter_map(|task| task["task_id"].as_str().map(str::to_owned))
            .collect();
        let before = std::mem::replace(&mut self.listed, now);
        for task in before.difference(&self.listed).cloned().collect::<Vec<_>>() {
            if let Some(call) = self.running.get(&task).cloned() {
                let ended = json!({ "task_id": task, "tool_use_id": call, "status": "completed" });
                self.task_ended(&ended);
            }
        }
    }

    /// The row of a task that ended, which its frame may not name.
    pub(super) fn task_row(&self, frame: &Value) -> Option<String> {
        let task = frame["task_id"].as_str().unwrap_or_default();
        let row = self
            .workflows
            .row_of(task)
            .or(frame["tool_use_id"].as_str());
        row.map(str::to_owned)
    }

    pub(super) fn stop_task(&mut self, row: &str) {
        let task = self.workflows.task_of(row).map(str::to_owned);
        let Some(task) = task.or_else(|| self.task_ids.get(row).cloned()) else {
            return;
        };
        let request = json!({ "subtype": "stop_task", "task_id": task });
        self.control(Control::StopTask(row.to_owned()), request);
    }

    pub(super) fn stop_answered(&mut self, row: &str, error: Option<String>) {
        match error {
            None => self.workflows.stopping(row),
            Some(error) => {
                let text = format!("Claude Code did not stop it: {error}");
                self.notice(NoticeLevel::Warning, text);
            }
        }
    }

    pub(super) fn publish_crew(&mut self) {
        if let Some(changes) = self.workflows.take() {
            self.emit(AgentEvent::Crew(changes));
        }
    }
}
