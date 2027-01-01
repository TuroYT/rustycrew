//! Messages that Codex does not take as messages: `/compact` and `/goal`.
//!
//! Each is a turn of its own. One that begins no work of Codex ends with a line in the thread.

use super::*;

const NO_GOAL: &str = "There is no goal. Send `/goal` and what you want to reach.";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Command {
    /// With what was written after it.
    Compact(String),
    Goal(Goal),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::codex) enum Goal {
    Show,
    Clear,
    Pause,
    Resume,
    Set(String),
}

/// What a request about the goal was for.
#[derive(Debug)]
pub(in crate::codex) enum Step {
    /// The goal as it is now.
    Read(Goal),
    /// The old one is gone, and this is the next.
    Cleared(Option<String>),
    Stored(String),
    /// Whether the user asked for it.
    Paused(bool),
    Active,
}

/// The commands, for the list that the message field offers.
pub(crate) fn list() -> Vec<SlashCommand> {
    let command = |name: &str, description: &str, hint: &str| SlashCommand {
        name: name.to_owned(),
        description: description.to_owned(),
        argument_hint: hint.to_owned(),
    };
    vec![
        command(
            "compact",
            "Summarize the conversation to free up context",
            "",
        ),
        command(
            "goal",
            "Give Codex a goal that it works on until it is reached",
            "[objective | pause | resume | clear]",
        ),
    ]
}

fn parse(prompt: &Prompt) -> Option<Command> {
    let text = prompt.text.trim();
    let (name, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let rest = rest.trim();
    if !prompt.images.is_empty() {
        return None;
    }
    match name {
        "/compact" => Some(Command::Compact(rest.to_owned())),
        "/goal" => Some(Command::Goal(match rest.to_lowercase().as_str() {
            "" => Goal::Show,
            "clear" => Goal::Clear,
            "pause" => Goal::Pause,
            "resume" => Goal::Resume,
            _ => Goal::Set(rest.to_owned()),
        })),
        _ => None,
    }
}

pub(super) fn is_command(prompt: &Prompt) -> bool {
    parse(prompt).is_some()
}

impl Machine {
    pub(super) fn run_command(&mut self, thread: &str, prompt: &Prompt) {
        if let Some(turn) = &mut self.turn {
            turn.command = true;
        }
        match parse(prompt) {
            Some(Command::Compact(words)) => {
                if !words.is_empty() {
                    self.notice(
                        NoticeLevel::Info,
                        "Codex takes no instructions for `/compact`: it summarizes without them.",
                    );
                }
                let params = json!({ "threadId": thread });
                self.call(Tag::Compact, "thread/compact/start", params);
            }
            Some(Command::Goal(Goal::Set(_) | Goal::Resume)) if self.config.plan => {
                self.settle(
                    NoticeLevel::Warning,
                    "Codex does not work on a goal in plan mode. Turn plan mode off first.",
                );
            }
            Some(Command::Goal(goal)) => {
                let params = json!({ "threadId": thread });
                self.call(Tag::Goal(Step::Read(goal)), "thread/goal/get", params);
            }
            None => self.finish_turn(TurnStatus::Completed, None),
        }
    }

    /// Codex begins a turn for it, which says the rest.
    pub(super) fn compact_asked(&mut self, answer: Result<Value, RpcError>) {
        if let Err(error) = answer {
            self.command_failed("compact on request", &error);
        }
    }

    fn command_failed(&mut self, what: &str, error: &RpcError) {
        if self.turn.as_ref().is_none_or(|turn| !turn.command) {
            return;
        }
        if self.turn.as_ref().is_some_and(|turn| turn.interrupting) {
            return self.finish_turn(TurnStatus::Interrupted, None);
        }
        let told = if error.code == crate::rpc::METHOD_NOT_FOUND {
            format!("This version of Codex cannot {what}. Update Codex, then try again.")
        } else {
            format!(
                "Codex could not do this: {}",
                one_line(&error.message, NOTICE_CHARS)
            )
        };
        self.finish_turn(TurnStatus::Failed, Some(told.into()));
    }

    /// The command is done.
    fn settle(&mut self, level: NoticeLevel, told: impl Into<String>) {
        self.notice(level, told);
        match &mut self.turn {
            // Codex began to work meanwhile: that is the turn now.
            Some(turn) if turn.id.is_some() && !turn.interrupting => {
                turn.command = false;
                self.release_prompts();
            }
            Some(turn) if turn.id.is_some() => {}
            Some(turn) if turn.interrupting => self.finish_turn(TurnStatus::Interrupted, None),
            _ => self.finish_turn(TurnStatus::Completed, None),
        }
    }

    fn goal_call(&mut self, step: Step, method: &'static str, more: Value) {
        let mut params = json!({ "threadId": self.thread });
        for (key, value) in more.as_object().into_iter().flatten() {
            params[key] = value.clone();
        }
        self.call(Tag::Goal(step), method, params);
    }

    pub(super) fn goal_answered(&mut self, step: Step, answer: Result<Value, RpcError>) {
        if matches!(step, Step::Paused(false)) {
            self.pausing = false;
        }
        let answer = match (answer, &step) {
            (Ok(answer), _) => answer,
            (Err(error), Step::Paused(false)) => {
                let why = one_line(&error.message, NOTICE_CHARS);
                let told = format!("Codex did not pause its goal: {why}. Send `/goal clear`.");
                return self.notice(NoticeLevel::Warning, told);
            }
            (Err(error), Step::Active) => {
                self.goal = Some("paused".to_owned());
                let why = one_line(&error.message, NOTICE_CHARS);
                let told = format!("Codex will not go on with the goal by itself: {why}");
                return self.notice(NoticeLevel::Warning, told);
            }
            (Err(error), _) => return self.command_failed("work on a goal", &error),
        };
        if matches!(step, Step::Paused(false) | Step::Active) {
            return;
        }
        // Stopped, and maybe replaced by another turn.
        let Some(turn) = self.turn.as_ref().filter(|turn| turn.command) else {
            return;
        };
        if turn.interrupting {
            if turn.id.is_none() {
                self.finish_turn(TurnStatus::Interrupted, None);
            }
            return;
        }
        match step {
            Step::Read(goal) => self.goal_read(goal, &answer["goal"]),
            Step::Cleared(None) => self.settle(NoticeLevel::Info, "The goal is cleared."),
            Step::Cleared(Some(next)) => self.store_goal(next),
            Step::Stored(goal) => self.work_on_goal(format!(
                "This is the goal of this conversation, and it is set already: do not create it again. Start working on it now.\n\n{goal}"
            )),
            Step::Paused(_) => self.settle(
                NoticeLevel::Info,
                "The goal is paused. Send `/goal resume` to go on with it.",
            ),
            Step::Active => {}
        }
    }

    fn goal_read(&mut self, wanted: Goal, goal: &Value) {
        let is_set = goal.is_object();
        self.goal = goal["status"].as_str().map(str::to_owned);
        match wanted {
            Goal::Set(next) if is_set => {
                self.goal_call(Step::Cleared(Some(next)), "thread/goal/clear", Value::Null);
            }
            Goal::Set(next) => self.store_goal(next),
            _ if !is_set => self.settle(NoticeLevel::Info, NO_GOAL),
            Goal::Show => self.settle(NoticeLevel::Info, describe(goal)),
            Goal::Clear => {
                self.goal = None;
                self.goal_call(Step::Cleared(None), "thread/goal/clear", Value::Null);
            }
            Goal::Pause => {
                self.goal = Some("paused".to_owned());
                let paused = json!({ "status": "paused" });
                self.goal_call(Step::Paused(true), "thread/goal/set", paused);
            }
            Goal::Resume => {
                self.work_on_goal("Go on working on the goal of this conversation.".to_owned());
            }
        }
    }

    /// Paused at first: an active goal makes Codex begin by itself, with the settings of the turn
    /// before and not with those of now.
    fn store_goal(&mut self, objective: String) {
        let goal = json!({ "objective": objective, "status": "paused" });
        self.goal_call(Step::Stored(objective), "thread/goal/set", goal);
    }

    fn work_on_goal(&mut self, text: String) {
        let Some(turn) = &mut self.turn else { return };
        turn.command = false;
        turn.activates = true;
        if turn.id.is_some() {
            // Codex works already.
            return self.goal_begun();
        }
        self.go_on(&[Prompt {
            text,
            images: Vec::new(),
        }]);
    }

    /// The turn of a goal runs, with the settings of now: Codex may go on after it.
    pub(super) fn goal_begun(&mut self) {
        let Some(turn) = &mut self.turn else { return };
        if std::mem::take(&mut turn.activates) && !turn.interrupting && !self.config.plan {
            self.goal = Some("active".to_owned());
            let active = json!({ "status": "active" });
            self.goal_call(Step::Active, "thread/goal/set", active);
        }
    }

    /// Codex begins one turn after another while a goal is active, each with the settings of the
    /// last turn that was asked for.
    pub(super) fn pause_goal(&mut self, why: &str) {
        if let Some(turn) = &mut self.turn {
            turn.activates = false;
        }
        if self.goal.as_deref() != Some("active") || self.closed {
            return;
        }
        self.goal = Some("paused".to_owned());
        self.pausing = true;
        let paused = json!({ "status": "paused" });
        self.goal_call(Step::Paused(false), "thread/goal/set", paused);
        self.notice(NoticeLevel::Info, why);
    }

    pub(super) fn goal_updated(&mut self, goal: &Value) {
        let Some(status) = goal["status"].as_str() else {
            return;
        };
        let before = self.goal.replace(status.to_owned());
        let made = goal["createdAt"].as_i64().unwrap_or(i64::MAX);
        if status == "active" && before.is_none() && made < self.opened_at / 1000 {
            // Left active when the last process ended. Nobody asked for it now.
            return self.pause_goal(
                "This conversation has a goal from before. It is paused: send `/goal resume` to go on with it.",
            );
        }
        if before.is_none_or(|before| before == status) {
            return;
        }
        let (level, told) = match status {
            "complete" => (NoticeLevel::Info, "Codex says that the goal is reached."),
            "blocked" => (
                NoticeLevel::Warning,
                "Codex says that it cannot go on with the goal. Help it, then send `/goal resume`.",
            ),
            "usageLimited" | "budgetLimited" => (
                NoticeLevel::Warning,
                "Codex stopped working on the goal, because a limit is reached. Send `/goal resume` later.",
            ),
            _ => return,
        };
        self.notice(level, told);
    }
}

fn describe(goal: &Value) -> String {
    let status = match goal["status"].as_str().unwrap_or_default() {
        "active" => "active",
        "paused" => "paused",
        "blocked" => "blocked",
        "complete" => "reached",
        "usageLimited" | "budgetLimited" => "stopped at a limit",
        other => other,
    };
    let objective = goal["objective"].as_str().unwrap_or_default();
    let objective = one_line(objective, NOTICE_CHARS);
    let tokens = goal["tokensUsed"].as_u64().unwrap_or_default();
    format!("Goal ({status}, {tokens} tokens used): {objective}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Option<Command> {
        parse(&Prompt {
            text: text.to_owned(),
            images: Vec::new(),
        })
    }

    #[test]
    fn only_a_message_that_begins_with_a_command_is_one() {
        assert_eq!(read(" /compact \n"), Some(Command::Compact(String::new())));
        assert_eq!(
            read("/compact keep x"),
            Some(Command::Compact("keep x".into()))
        );
        for text in [
            "compact",
            "/compacts",
            "/COMPACT",
            "see /goal",
            "/",
            "",
            "/goals x",
            "//goal",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn the_words_of_a_goal() {
        let goal = |text: &str| match read(text) {
            Some(Command::Goal(goal)) => goal,
            other => panic!("{other:?}"),
        };
        assert_eq!(goal("/goal"), Goal::Show);
        assert_eq!(goal("/goal  Pause "), Goal::Pause);
        assert_eq!(goal("/goal resume"), Goal::Resume);
        assert_eq!(goal("/goal clear"), Goal::Clear);
        assert_eq!(goal("/goal\nShip É"), Goal::Set("Ship É".into()));
        assert_eq!(
            goal("/goal clear the table"),
            Goal::Set("clear the table".into())
        );
    }
}
