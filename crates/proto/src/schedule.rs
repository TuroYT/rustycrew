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
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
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
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// The user-editable part of a schedule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleSpec {
    pub name: String,
    pub prompt: String,
    pub recurrence: Recurrence,
    pub target: ScheduleTarget,
    pub enabled: bool,
    /// IANA name (`Europe/Paris`) that `Recurrence::Daily` is read in. `None` is the server's own.
    #[serde(default)]
    pub time_zone: Option<String>,
}

/// How the latest run ended up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    #[default]
    Never,
    /// Due, but its previous thread is still working.
    Queued,
    Running,
    Succeeded,
    /// See `Schedule::last_error`.
    Failed,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: ScheduleId,
    pub spec: ScheduleSpec,
    pub next_run_at: Option<Millis>,
    pub last_run_at: Option<Millis>,
    pub last_thread_id: Option<ThreadId>,
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_status: RunStatus,
}
