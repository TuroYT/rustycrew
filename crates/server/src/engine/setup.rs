//! What happens in a new worktree before the agent starts, shown as one row of steps.

use super::{limits, workspace};
use crate::{Shared, util::now};
use rustycrew_agents::AgentEvent;
use rustycrew_platform::shell::Shell;
use rustycrew_proto::*;
use std::path::PathBuf;
use tokio::sync::mpsc;

pub(super) const CHECK: &str = "Check project and base branch";
pub(super) const FETCH: &str = "Fetch base branch";
pub(super) const CHECK_OUT: &str = "Check out files";
const SCRIPT: &str = "Run setup script";
pub(super) const START_AGENT: &str = "Start agent";

/// The steps so far and to come. Jobs change it and tell the actor with [`Self::show`].
pub(super) struct Progress {
    key: String,
    steps: Vec<SetupStep>,
    output: String,
    rows: mpsc::Sender<AgentEvent>,
}

impl Progress {
    /// Starts with the first step.
    pub fn new(turn: &TurnId, rows: mpsc::Sender<AgentEvent>) -> Self {
        let step = |label: &str| SetupStep {
            label: label.into(),
            state: SetupState::Pending,
            started_at: None,
            ended_at: None,
        };
        let mut progress = Self {
            key: format!("setup:{turn}"),
            steps: [CHECK, CHECK_OUT, START_AGENT].map(step).into(),
            output: String::new(),
            rows,
        };
        progress.begin(CHECK);
        progress
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn body(&self) -> ItemBody {
        ItemBody::Setup {
            steps: self.steps.clone(),
            output: self.output.clone(),
        }
    }

    /// The running step worked. This one is next, also when nobody announced it.
    pub fn begin(&mut self, label: &str) {
        self.end(SetupState::Done);
        let pending = |step: &SetupStep| step.state == SetupState::Pending;
        let known = |step: &SetupStep| pending(step) && step.label == label;
        let place = self.steps.iter().position(known).unwrap_or_else(|| {
            let place = self.steps.iter().position(pending);
            let place = place.unwrap_or(self.steps.len());
            let step = SetupStep {
                label: label.into(),
                state: SetupState::Pending,
                started_at: None,
                ended_at: None,
            };
            self.steps.insert(place, step);
            place
        });
        let step = &mut self.steps[place];
        step.state = SetupState::Running;
        step.started_at = Some(now());
    }

    /// Ends the running step, if there is one.
    pub fn end(&mut self, state: SetupState) {
        let running = |step: &&mut SetupStep| step.state == SetupState::Running;
        if let Some(step) = self.steps.iter_mut().find(running) {
            step.state = state;
            step.ended_at = Some(now());
        }
    }

    pub async fn show(&self) {
        let event = AgentEvent::Item {
            key: self.key.clone(),
            parent: None,
            body: self.body(),
        };
        // Fails only when the thread is gone, and this job with it.
        let _ = self.rows.send(event).await;
    }

    /// Adds what a command printed.
    pub async fn print(&mut self, text: String) {
        self.output.push_str(&text);
        if let Some(short) = limits::cut_middle(&self.output, limits::OUTPUT) {
            self.output = short;
        }
        let key = self.key.clone();
        let _ = self.rows.send(AgentEvent::Append { key, text }).await;
    }

    pub async fn warn(&self, about: &str, text: String) {
        let event = AgentEvent::Item {
            key: format!("{}:{about}", self.key),
            parent: None,
            body: ItemBody::Notice {
                level: NoticeLevel::Warning,
                text,
            },
        };
        let _ = self.rows.send(event).await;
    }
}

/// Runs the project's commands one after the other. A failure is told and does not stop
/// the next one.
pub(super) async fn run_commands(
    app: &Shared,
    mut progress: Progress,
    commands: Vec<ProjectAction>,
    shell: Shell,
    folder: PathBuf,
) -> Progress {
    let single = commands.len() == 1;
    for (index, action) in commands.into_iter().enumerate() {
        if single {
            progress.begin(SCRIPT);
        } else {
            progress.begin(&format!("{SCRIPT}: {}", action.name));
        }
        progress.show().await;
        progress.print(format!("$ {}\n", action.command)).await;
        let ended = workspace::run(
            &action.command,
            &shell,
            &folder,
            workspace::SETUP_LIMIT,
            &mut progress,
            |group| app.engine.set_up_by(&folder, group),
        )
        .await;
        let problem = match ended {
            Ok(0) => continue,
            Ok(code) => format!("ended with code {code}"),
            Err(problem) => problem,
        };
        progress.end(SetupState::Failed);
        progress.show().await;
        let text = format!("The setup command “{}” {problem}.", action.name);
        progress.warn(&index.to_string(), text).await;
    }
    progress
}

#[cfg(test)]
mod tests {
    use super::*;

    fn states(progress: &Progress) -> Vec<(&str, SetupState)> {
        let steps = progress.steps.iter();
        steps
            .map(|step| (step.label.as_str(), step.state))
            .collect()
    }

    #[test]
    fn steps_nobody_announced_come_before_those_still_to_do() {
        use SetupState::*;
        let (rows, _seen) = mpsc::channel(1);
        let mut progress = Progress::new(&"t".into(), rows);
        progress.begin(FETCH);
        assert_eq!(
            states(&progress),
            [
                (CHECK, Done),
                (FETCH, Running),
                (CHECK_OUT, Pending),
                (START_AGENT, Pending)
            ]
        );
        progress.end(Failed);
        progress.begin(CHECK_OUT);
        progress.begin(START_AGENT);
        progress.end(Done);
        assert_eq!(
            states(&progress),
            [
                (CHECK, Done),
                (FETCH, Failed),
                (CHECK_OUT, Done),
                (START_AGENT, Done)
            ]
        );
        assert!(progress.steps.iter().all(|step| step.ended_at.is_some()));
        progress.begin("One more");
        assert_eq!(states(&progress).last(), Some(&("One more", Running)));
    }
}
