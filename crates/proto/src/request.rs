use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Something the agent is blocked on until the user answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: RequestId,
    pub thread_id: ThreadId,
    pub turn_id: TurnId,
    /// The tool call waiting for this approval, when known.
    pub item_id: Option<ItemId>,
    pub created_at: Millis,
    pub body: RequestBody,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RequestBody {
    Approval {
        /// e.g. `Bash`, `Write`.
        tool: String,
        kind: ToolKind,
        /// The command, path or action, shown prominently.
        title: String,
        /// Why the agent asks, when it says so.
        reason: Option<String>,
        input: serde_json::Value,
        changes: Vec<FileChange>,
        /// The agent can stop asking for similar actions in this session.
        can_allow_session: bool,
        /// The agent can stop asking for similar actions in this project, for good.
        #[serde(default)]
        can_allow_project: bool,
    },
    Questions {
        questions: Vec<Question>,
    },
    /// Leave plan mode and start working.
    Plan {
        markdown: String,
    },
    /// A password or a key that must not be in the conversation.
    Secret {
        /// What it is, e.g. `STRIPE_API_KEY`.
        name: String,
        /// What the agent needs it for.
        reason: String,
    },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub header: String,
    pub text: String,
    pub options: Vec<QuestionOption>,
    pub multiple: bool,
    /// Free text is accepted besides the options.
    pub allow_other: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// How far a permission reaches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllowScope {
    /// This action only.
    #[default]
    Once,
    /// Similar actions until the session ends.
    Session,
    /// Similar actions in this project from now on.
    Project,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RequestAnswer {
    Allow {
        scope: AllowScope,
    },
    Deny {
        feedback: Option<String>,
    },
    /// Question id to chosen labels or typed text.
    Answers {
        answers: BTreeMap<String, Vec<String>>,
    },
    ApprovePlan {
        /// Permission mode to continue with.
        mode: PermissionMode,
    },
    RejectPlan {
        feedback: String,
    },
    /// Goes to a private file. The agent is told where that is, and no row keeps the text.
    Secret {
        value: SecretText,
    },
}
