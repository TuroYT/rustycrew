//! Yes or no to a command, from a notification. See "Approve and decline" in `docs/ANDROID.md`.

use crate::{
    error::CoreError,
    machines::Record,
    remote::{Net, Opened},
    routes::Ways,
};
use rustycrew_proto::{AllowScope, ErrorCode, RequestAnswer, RpcError, rpc::RequestRespond};
use std::time::{Duration, SystemTime};
use tokio::time::{Instant, sleep, timeout};

/// From the touch to the answer of the machine. It is never used after that.
const PATIENCE: Duration = Duration::from_secs(20);
/// Between two attempts to reach the machine: the network may only be coming back.
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Answered {
    /// The machine took it.
    Given,
    /// Somebody else answered, or the agent does not wait any more.
    NoLonger,
    /// The machine did not get it and never will.
    NotSent { problem: String },
    /// It left, and no word came back. Only the thread shows what became of it.
    Unsure { problem: String },
}

/// A part of a text that somebody has to approve.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TextPart {
    pub text: String,
    /// It stands for a character that a screen does not show.
    pub is_code: bool,
}

/// The text with nothing hidden in it.
#[uniffi::export]
pub fn visible_text(text: String) -> Vec<TextPart> {
    let parts = rustycrew_proto::visible(&text).into_iter();
    parts
        .map(|(text, is_code)| TextPart { text, is_code })
        .collect()
}

/// The clock of the runtime stops while the phone sleeps, and the other one can be set: the
/// first to say so ends the time.
#[derive(Clone, Copy)]
struct Deadline {
    steady: Instant,
    wall: SystemTime,
    patience: Duration,
}

impl Deadline {
    fn after(patience: Duration) -> Self {
        Self {
            steady: Instant::now(),
            wall: SystemTime::now(),
            patience,
        }
    }

    fn left(&self) -> Duration {
        let wall = self.wall.elapsed().unwrap_or_default();
        self.patience
            .saturating_sub(wall.max(self.steady.elapsed()))
    }
}

impl Net {
    /// Answers one request, once. `allow` is for this command only.
    pub async fn answer(
        &self,
        machine: &Record,
        thread: String,
        request: String,
        allow: bool,
    ) -> Answered {
        self.answer_within(PATIENCE, machine, thread, request, allow)
            .await
    }

    pub(crate) async fn answer_within(
        &self,
        patience: Duration,
        machine: &Record,
        thread: String,
        request: String,
        allow: bool,
    ) -> Answered {
        let deadline = Deadline::after(patience);
        let mut opened = match self.enter_until(deadline, machine).await {
            Ok(opened) => opened,
            Err(error) => {
                return Answered::NotSent {
                    problem: error.to_string(),
                };
            }
        };
        let answer = if allow {
            let scope = AllowScope::Once;
            RequestAnswer::Allow { scope }
        } else {
            RequestAnswer::Deny { feedback: None }
        };
        let left = deadline.left();
        let call = RequestRespond {
            thread_id: thread.into(),
            request_id: request.into(),
            answer,
            // The machine opened the connection before this phone knew of it, so its time ends first.
            within_ms: Some(u64::try_from(left.as_millis()).unwrap_or_default()),
        };
        let silent = CoreError::Dropped(machine.name.clone());
        let answered = match timeout(left, opened.call(call)).await {
            Ok(Ok(outcome)) => read(outcome),
            Ok(Err(error)) => Answered::Unsure {
                problem: error.to_string(),
            },
            Err(_) => Answered::Unsure {
                problem: silent.to_string(),
            },
        };
        // Nobody has to wait for the goodbye.
        tokio::spawn(opened.finish());
        answered
    }

    /// Nothing is said to the machine before this has worked, so it can be tried again.
    async fn enter_until(&self, deadline: Deadline, machine: &Record) -> Result<Opened, CoreError> {
        let mut problem = CoreError::Dropped(machine.name.clone());
        loop {
            let attempt = timeout(deadline.left(), self.connect(machine, Ways::All)).await;
            match attempt {
                Ok(Ok(opened)) if !deadline.left().is_zero() => return Ok(opened),
                Ok(Err(error)) if may_pass(&error) => problem = error,
                Ok(Err(error)) => return Err(error),
                Ok(Ok(_)) | Err(_) => return Err(problem),
            }
            sleep(PAUSE.min(deadline.left())).await;
        }
    }
}

fn may_pass(error: &CoreError) -> bool {
    matches!(
        error,
        CoreError::Unreachable { .. }
            | CoreError::NotAMachine { .. }
            | CoreError::Dropped(_)
            | CoreError::Offline(_)
            | CoreError::Busy(_)
            | CoreError::ConnectUnreachable { .. }
            | CoreError::NotConnect { .. }
    )
}

fn read(outcome: Result<(), RpcError>) -> Answered {
    match outcome {
        Ok(()) => Answered::Given,
        Err(error) if matches!(error.code, ErrorCode::Conflict | ErrorCode::NotFound) => {
            Answered::NoLonger
        }
        Err(error) => Answered::NotSent {
            problem: error.message,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_clock_that_says_so_ends_the_time() {
        let deadline = Deadline::after(PATIENCE);
        assert!(deadline.left() > PATIENCE - PAUSE);
        // The phone slept: only the clock on the wall went on.
        let slept = Deadline {
            wall: deadline.wall - PATIENCE,
            ..deadline
        };
        assert_eq!(slept.left(), Duration::ZERO);
        let set_back = Deadline {
            wall: deadline.wall + PATIENCE,
            ..deadline
        };
        assert!(set_back.left() <= PATIENCE);
    }

    #[test]
    fn a_text_shows_what_is_hidden_in_it() {
        let parts = visible_text("ls\u{202e}é".into());
        let shown: Vec<_> = parts
            .iter()
            .map(|part| (&*part.text, part.is_code))
            .collect();
        assert_eq!(shown, [("ls", false), ("U+202E", true), ("é", false)]);
        assert_eq!(visible_text(String::new()), []);
    }
}
