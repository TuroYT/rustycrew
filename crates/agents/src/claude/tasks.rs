//! The agent's to-do list, kept by `TodoWrite` in older versions and by the
//! `TaskCreate`, `TaskUpdate` and `TaskList` tools in current ones.

use rustycrew_proto::{PlanStep, StepStatus};
use serde_json::Value;

#[derive(Debug, Default)]
pub(super) struct Tasks {
    steps: Vec<(String, PlanStep)>,
}

/// Whether calls to this tool update the list instead of making a row.
pub(super) fn is_task_tool(name: &str) -> bool {
    matches!(
        name,
        "TodoWrite" | "TaskCreate" | "TaskUpdate" | "TaskList" | "TaskGet"
    )
}

pub(super) fn todo_steps(input: &Value) -> Vec<PlanStep> {
    let todos = input["todos"].as_array().into_iter().flatten();
    todos
        .filter_map(|todo| {
            Some(PlanStep {
                text: todo["content"].as_str()?.to_owned(),
                status: status(&todo["status"]).unwrap_or(StepStatus::Pending),
            })
        })
        .collect()
}

impl Tasks {
    pub fn steps(&self) -> Vec<PlanStep> {
        self.steps.iter().map(|(_, step)| step.clone()).collect()
    }

    /// Forgets a list whose work is over, so that a new turn starts a new one.
    pub fn clear_finished(&mut self) {
        if self
            .steps
            .iter()
            .all(|(_, step)| step.status == StepStatus::Done)
        {
            self.steps.clear();
        }
    }

    /// Applies a successful call. Returns whether the list changed.
    pub fn apply(&mut self, name: &str, input: &Value, result: &Value) -> bool {
        let before = self.steps.clone();
        match name {
            "TaskCreate" => self.create(input, &result["task"]),
            "TaskUpdate" => self.update(input),
            "TaskList" => self.replace(&result["tasks"]),
            _ => {}
        }
        self.steps != before
    }

    fn create(&mut self, input: &Value, task: &Value) {
        let text = task["subject"].as_str().or(input["subject"].as_str());
        if let (Some(id), Some(text)) = (task["id"].as_str(), text) {
            self.steps.push(step(id, text, StepStatus::Pending));
        }
    }

    fn update(&mut self, input: &Value) {
        let Some(id) = input["taskId"].as_str() else {
            return;
        };
        if input["status"] == "deleted" {
            self.steps.retain(|(known, _)| known != id);
            return;
        }
        // A task from before this process started is unknown until the agent lists them.
        let Some((_, step)) = self.steps.iter_mut().find(|(known, _)| known == id) else {
            return;
        };
        if let Some(status) = status(&input["status"]) {
            step.status = status;
        }
        if let Some(text) = input["subject"].as_str() {
            step.text = text.to_owned();
        }
    }

    fn replace(&mut self, tasks: &Value) {
        let Some(tasks) = tasks.as_array() else {
            return;
        };
        self.steps = tasks
            .iter()
            .filter_map(|task| {
                let status = status(&task["status"]).unwrap_or(StepStatus::Pending);
                Some(step(
                    task["id"].as_str()?,
                    task["subject"].as_str()?,
                    status,
                ))
            })
            .collect();
    }
}

fn step(id: &str, text: &str, status: StepStatus) -> (String, PlanStep) {
    let text = text.to_owned();
    (id.to_owned(), PlanStep { text, status })
}

fn status(value: &Value) -> Option<StepStatus> {
    match value.as_str()? {
        "pending" => Some(StepStatus::Pending),
        "in_progress" => Some(StepStatus::Active),
        "completed" => Some(StepStatus::Done),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn follows_task_tools() {
        let mut tasks = Tasks::default();
        let created = |id: &str, subject: &str| json!({"task": {"id": id, "subject": subject}});
        assert!(tasks.apply("TaskCreate", &json!({}), &created("1", "one")));
        assert!(tasks.apply("TaskCreate", &json!({}), &created("2", "two")));
        assert!(!tasks.apply("TaskCreate", &json!({"subject": "x"}), &Value::Null));
        assert!(!tasks.apply("TaskGet", &json!({"taskId": "1"}), &Value::Null));

        let start = json!({"taskId": "1", "status": "in_progress"});
        assert!(tasks.apply("TaskUpdate", &start, &Value::Null));
        assert!(
            !tasks.apply("TaskUpdate", &start, &Value::Null),
            "no change"
        );
        assert!(!tasks.apply("TaskUpdate", &json!({"taskId": "9"}), &Value::Null));
        assert_eq!(tasks.steps()[0].status, StepStatus::Active);

        assert!(tasks.apply(
            "TaskUpdate",
            &json!({"taskId": "2", "status": "deleted"}),
            &Value::Null
        ));
        assert_eq!(tasks.steps().len(), 1);

        tasks.clear_finished();
        assert_eq!(tasks.steps().len(), 1, "work remains");
        tasks.apply(
            "TaskList",
            &json!({}),
            &json!({"tasks": [{"id": "1", "subject": "one", "status": "completed"}]}),
        );
        tasks.clear_finished();
        assert!(tasks.steps().is_empty());
    }

    #[test]
    fn reads_todo_write() {
        let input = json!({"todos": [
            {"content": "a", "status": "completed", "activeForm": "A"},
            {"content": "b", "status": "in_progress"},
            {"content": "c", "status": "surprise"},
            {"status": "pending"},
        ]});
        let steps = todo_steps(&input);
        let statuses: Vec<_> = steps.iter().map(|step| step.status).collect();
        assert_eq!(
            statuses,
            [StepStatus::Done, StepStatus::Active, StepStatus::Pending]
        );
        assert!(todo_steps(&json!({})).is_empty());
    }
}
