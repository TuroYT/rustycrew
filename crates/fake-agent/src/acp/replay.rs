//! Plays back a recorded session: `rustycrew-fake-agent acp --replay <file>`.
//!
//! The file has one frame per line. `> ` lines were sent by the client and `< ` lines
//! by the agent; anything else is a comment. The agent waits for the client's next
//! method, then prints the agent frames that follow it. After the last frame it stays
//! quiet until its input closes, like an agent that never answers.

use serde_json::Value;
use std::{
    io::{BufRead, Write},
    process::ExitCode,
};

pub fn run(path: &str) -> ExitCode {
    let recording = match std::fs::read_to_string(path) {
        Ok(recording) => recording,
        Err(error) => {
            eprintln!("cannot read the recording {path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut input = std::io::stdin().lock().lines().map_while(Result::ok);
    for line in recording.lines() {
        if let Some(expected) = line.strip_prefix("> ") {
            let wanted = method(expected);
            let Some(received) = input.by_ref().find(|line| !line.trim().is_empty()) else {
                return ExitCode::SUCCESS;
            };
            if method(&received) != wanted {
                eprintln!("the recording expects {wanted:?}, the client sent {received}");
                return ExitCode::from(2);
            }
        } else if let Some(frame) = line.strip_prefix("< ") {
            let mut stdout = std::io::stdout().lock();
            if writeln!(stdout, "{frame}")
                .and_then(|()| stdout.flush())
                .is_err()
            {
                return ExitCode::SUCCESS;
            }
        }
    }
    // Quiet, but listening: the client may still cancel.
    input.for_each(drop);
    ExitCode::SUCCESS
}

fn method(frame: &str) -> Option<String> {
    let frame: Value = serde_json::from_str(frame).ok()?;
    frame["method"].as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_are_read_from_either_side() {
        assert_eq!(method(r#"{"method":"a","id":1}"#).as_deref(), Some("a"));
        assert_eq!(method(r#"{"id":1,"result":{}}"#), None);
        assert_eq!(method("not json"), None);
    }
}
