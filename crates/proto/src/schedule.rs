use crate::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Recurrence {
    Once {
        at: Millis,
    },
    Every {
        minutes: u32,
    },
    /// Local server time. `weekdays` holds 0 (Monday) to 6; empty means every day.
    Daily {
        hour: u8,
        minute: u8,
        weekdays: Vec<u8>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScheduleTarget {
    NewThread {
        project_id: ProjectId,
        config: RunConfig,
        workspace: WorkspaceKind,
    },
    Thread {
        thread_id: ThreadId,
    },
}

/// The user-editable part of a schedule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleSpec {
    pub name: String,
    pub prompt: String,
    pub recurrence: Recurrence,
    pub target: ScheduleTarget,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: ScheduleId,
    pub spec: ScheduleSpec,
    pub next_run_at: Option<Millis>,
    pub last_run_at: Option<Millis>,
    pub last_thread_id: Option<ThreadId>,
    pub last_error: Option<String>,
}
