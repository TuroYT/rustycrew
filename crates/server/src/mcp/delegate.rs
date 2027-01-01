//! Tasks handed to other threads: who waits for them and how their answer comes back.
//!
//! An answer reaches the parent once per finished turn of the child: through the tool
//! result when the parent waits for it, else as a queued message when the child ends.
//! Whoever comes first claims the turn.

use crate::util::lock;
use crate::{App, Shared, engine::Reply, util::first_chars};
use rustycrew_proto::{rpc::Delivery, *};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

/// Longest answer put in a result or a message, in characters.
pub const ANSWER_CHARS: usize = 6_000;
/// Longest a tool waits, whatever it was asked.
pub const MAX_WAIT: Duration = Duration::from_secs(45);
pub const DEFAULT_WAIT: Duration = Duration::from_secs(30);
/// One look of the watcher at a child that works.
const WATCH_STEP: Duration = Duration::from_secs(30);
/// How often the watcher looks at a child that waits for a person.
const ASKING_STEP: Duration = Duration::from_secs(3);
const MAX_CLAIMED: usize = 10_000;
const MAX_FAILURES: u32 = 5;
/// How often the watcher asks whether the parent has read an answer it waited for.
const READING_STEP: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Registry {
    /// Threads started with `delegate_task`, and who is waiting for their answer.
    parents: HashMap<ThreadId, ThreadId>,
    /// Finished turns whose answer was already given.
    claimed: HashSet<(ThreadId, TurnId)>,
    order: VecDeque<(ThreadId, TurnId)>,
    watching: HashSet<ThreadId>,
    /// Children whose parent is inside a tool call that waits for them, and how many.
    readers: HashMap<ThreadId, usize>,
}

static REGISTRY: Mutex<Option<Registry>> = Mutex::new(None);

fn registry<T>(use_it: impl FnOnce(&mut Registry) -> T) -> T {
    let mut guard = lock(&REGISTRY);
    use_it(guard.get_or_insert_with(Registry::default))
}

/// `child` was handed to `parent`, who is owed its answer.
pub fn register(child: &ThreadId, parent: &ThreadId) {
    registry(|registry| registry.parents.insert(child.clone(), parent.clone()));
}

pub fn parent_of(child: &ThreadId) -> Option<ThreadId> {
    registry(|registry| registry.parents.get(child).cloned())
}

/// `true` for the first to ask. The answer of this turn is theirs to give.
pub fn claim(child: &ThreadId, turn: &TurnId) -> bool {
    registry(|registry| {
        let key = (child.clone(), turn.clone());
        if !registry.claimed.insert(key.clone()) {
            return false;
        }
        registry.order.push_back(key);
        while registry.order.len() > MAX_CLAIMED {
            if let Some(old) = registry.order.pop_front() {
                registry.claimed.remove(&old);
            }
        }
        true
    })
}

/// Starts watching `child` for its parent, once.
pub fn watch(app: &Shared, child: &ThreadId) {
    let started = registry(|registry| {
        registry.parents.contains_key(child) && registry.watching.insert(child.clone())
    });
    if started {
        tokio::spawn(watcher(Arc::downgrade(app), child.clone()));
    }
}

async fn watcher(app: Weak<App>, child: ThreadId) {
    let mut failures = 0;
    loop {
        let Some(shared) = app.upgrade() else { break };
        match shared
            .engine
            .wait_settled(&shared, &child, WATCH_STEP)
            .await
        {
            Ok(thread) if thread.status.needs_user() => {
                drop(shared);
                tokio::time::sleep(ASKING_STEP).await;
            }
            Ok(thread) if thread.is_at_work() => {}
            // The parent is about to be handed this answer by the tool it waits in.
            Ok(_) if being_read(&child) => {
                drop(shared);
                tokio::time::sleep(READING_STEP).await;
            }
            Ok(thread) => {
                deliver(&shared, &thread).await;
                break;
            }
            Err(error) if error.code == ErrorCode::NotFound => break,
            Err(error) => {
                failures += 1;
                tracing::warn!(thread = %child, "cannot wait for a delegated thread: {}", error.message);
                if failures >= MAX_FAILURES {
                    break;
                }
                drop(shared);
                tokio::time::sleep(ASKING_STEP).await;
            }
        }
    }
    registry(|registry| registry.watching.remove(&child));
}

/// The parent hears the child's last word, unless it already read it.
async fn deliver(app: &Shared, child: &Thread) {
    let Some(parent) = parent_of(&child.id) else {
        return;
    };
    let Some(turn) = last_turn(app, &child.id).await else {
        return;
    };
    if !claim(&child.id, &turn.id) {
        return;
    }
    let answer = final_answer(app, &child.id, &turn.id).await;
    let message = MessageInput {
        text: message_text(child, &turn, &answer),
        ..MessageInput::default()
    };
    // The same turn always has the same key, so a second try cannot send twice.
    let key = format!("delegate:{}:{}", child.id, turn.id);
    if let Err(error) = app
        .engine
        .relay(app, &parent, &key, message, Delivery::Queue)
        .await
    {
        tracing::info!(thread = %parent, "could not hand over the answer of {}: {}", child.id, error.message);
    }
}

fn being_read(child: &ThreadId) -> bool {
    registry(|registry| registry.readers.contains_key(child))
}

/// Held by a parent while a tool waits for its child, so that the watcher leaves the answer
/// to that tool instead of sending it again as a message.
struct Reading(ThreadId);

impl Reading {
    fn start(child: &ThreadId) -> Self {
        registry(|registry| *registry.readers.entry(child.clone()).or_default() += 1);
        Self(child.clone())
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        registry(|registry| {
            if let Some(count) = registry.readers.get_mut(&self.0) {
                *count -= 1;
                if *count == 0 {
                    registry.readers.remove(&self.0);
                }
            }
        });
    }
}

/// Waits for `thread`. The caller that is owed its answer has it once it is returned.
pub async fn wait(
    app: &Shared,
    caller: &ThreadId,
    thread: &ThreadId,
    timeout: Duration,
) -> Reply<Thread> {
    let owed = parent_of(thread).as_ref() == Some(caller);
    let _reading = owed.then(|| Reading::start(thread));
    let thread = app.engine.wait_settled(app, thread, timeout).await?;
    if owed
        && !thread.is_at_work()
        && let Some(turn) = last_turn(app, &thread.id).await
    {
        claim(&thread.id, &turn.id);
    }
    Ok(thread)
}

pub async fn last_turn(app: &Shared, thread: &ThreadId) -> Option<Turn> {
    app.store.turns(thread).await.ok()?.pop()
}

/// What the child said last in its last turn, cut to a size an agent can read.
pub struct Answer {
    pub text: Option<String>,
    pub truncated: bool,
}

pub async fn final_answer(app: &Shared, thread: &ThreadId, turn: &TurnId) -> Answer {
    let page = app.store.items_before(thread, None, 200).await;
    let text = page.ok().and_then(|(items, _)| {
        items.into_iter().rev().find_map(|item| match item.body {
            ItemBody::Assistant { text, .. } if item.turn_id.as_ref() == Some(turn) => Some(text),
            _ => None,
        })
    });
    match text.filter(|text| !text.trim().is_empty()) {
        Some(text) => {
            let (text, truncated) = bounded(&text, ANSWER_CHARS);
            Answer {
                text: Some(text),
                truncated,
            }
        }
        None => Answer {
            text: None,
            truncated: false,
        },
    }
}

/// `text` cut at `limit` characters, and whether it was.
pub fn bounded(text: &str, limit: usize) -> (String, bool) {
    let cut = first_chars(text, limit);
    (cut.to_owned(), cut.len() < text.len())
}

fn message_text(child: &Thread, turn: &Turn, answer: &Answer) -> String {
    let outcome = match turn.status {
        TurnStatus::Completed => "finished",
        TurnStatus::Failed => "failed",
        TurnStatus::Interrupted => "was stopped",
        TurnStatus::Running | TurnStatus::Unknown => "ended",
    };
    let mut text = format!(
        "The task you handed to “{}” (thread {}) {outcome}.",
        child.title, child.id
    );
    if let Some(error) = &turn.error {
        text.push_str(&format!("\nError: {}", first_chars(error, 1_000)));
    }
    match &answer.text {
        Some(answer_text) => {
            text.push_str("\n\nIts last answer:\n\n");
            text.push_str(answer_text);
            if answer.truncated {
                text.push_str("\n\n[The answer was cut. Read the rest with thread_read.]");
            }
        }
        None => text.push_str("\n\nIt gave no written answer. Read the thread with thread_read."),
    }
    text
}

/// What a tool says about a thread that was handed work.
pub async fn report(app: &Shared, thread: &Thread, caller: &ThreadId) -> Value {
    let status = serde_json::to_value(thread.status).unwrap_or(Value::Null);
    let mut fields = serde_json::Map::new();
    fields.insert("thread_id".into(), json!(thread.id));
    fields.insert("title".into(), json!(thread.title));
    fields.insert("status".into(), status);
    fields.insert("finished".into(), json!(!thread.is_at_work()));
    if thread.status.needs_user() {
        fields.insert(
            "waiting_for_a_person".into(),
            waiting_for(app, &thread.id).await,
        );
        fields.insert(
            "next".into(),
            json!("This thread is waiting for a person to answer. You cannot answer for them; tell the user."),
        );
    } else if thread.is_at_work() {
        fields.insert(
            "next".into(),
            json!("Still working. Call thread_wait with this thread_id to wait again, or carry on with something else."),
        );
        if parent_of(&thread.id).as_ref() == Some(caller) {
            fields.insert(
                "notification".into(),
                json!("You will receive its answer as a message when it finishes."),
            );
        }
    } else if let Some(turn) = last_turn(app, &thread.id).await {
        let answer = final_answer(app, &thread.id, &turn.id).await;
        fields.insert("answer".into(), json!(answer.text));
        fields.insert("answer_truncated".into(), json!(answer.truncated));
        if let Some(error) = turn.error {
            fields.insert("error".into(), json!(first_chars(&error, 1_000)));
        }
        fields.insert(
            "turn_status".into(),
            serde_json::to_value(turn.status).unwrap_or(Value::Null),
        );
    }
    Value::Object(fields)
}

async fn waiting_for(app: &Shared, thread: &ThreadId) -> Value {
    let requests = app.store.requests(thread).await.unwrap_or_default();
    let asks: Vec<Value> = requests
        .iter()
        .map(|request| match &request.body {
            RequestBody::Approval { tool, title, .. } => {
                json!({"kind": "approval", "tool": tool, "what": first_chars(title, 300)})
            }
            RequestBody::Questions { questions } => {
                let texts: Vec<_> = questions
                    .iter()
                    .map(|q| first_chars(&q.text, 300))
                    .collect();
                json!({"kind": "question", "questions": texts})
            }
            RequestBody::Plan { .. } => json!({"kind": "plan approval"}),
            RequestBody::Secret { name, .. } => json!({"kind": "secret", "name": name}),
            RequestBody::Unknown => json!({"kind": "unknown"}),
        })
        .collect();
    json!(asks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_is_claimed_once() {
        let (child, turn) = (ThreadId::new("c-claim"), TurnId::new("t1"));
        assert!(claim(&child, &turn));
        assert!(!claim(&child, &turn));
        assert!(claim(&child, &TurnId::new("t2")));
        assert!(claim(&ThreadId::new("other"), &turn));
    }

    #[test]
    fn answers_are_cut_between_characters() {
        assert_eq!(bounded("", 5), (String::new(), false));
        assert_eq!(bounded("abcde", 5), ("abcde".into(), false));
        assert_eq!(bounded("abcdef", 5), ("abcde".into(), true));
        assert_eq!(bounded("ééééé", 5), ("ééééé".into(), false));
        assert_eq!(bounded("éééééé", 5), ("ééééé".into(), true));
        // A cut exactly on a 4-byte character.
        assert_eq!(bounded("ab😀cd", 3), ("ab😀".into(), true));
        assert_eq!(bounded("abc", 0), (String::new(), true));
    }

    #[test]
    fn the_message_says_who_finished_and_what_it_said() {
        let thread = super::super::fixtures::thread(
            "c1",
            Some("p"),
            ThreadStatus::Idle,
            PermissionMode::Supervised,
        );
        let turn = Turn {
            id: "t1".into(),
            thread_id: "c1".into(),
            ordinal: 1,
            status: TurnStatus::Failed,
            error: Some("boom".into()),
            failure: None,
            config: thread.config.clone(),
            started_at: 0,
            ended_at: Some(1),
            usage: None,
            checkpoint: Checkpoint::Unavailable,
        };
        let said = Answer {
            text: Some("done".into()),
            truncated: true,
        };
        let text = message_text(&thread, &turn, &said);
        assert!(
            text.contains("failed") && text.contains("Error: boom") && text.contains("done"),
            "{text}"
        );
        assert!(text.contains("The answer was cut"));
        let silent = Answer {
            text: None,
            truncated: false,
        };
        assert!(message_text(&thread, &turn, &silent).contains("no written answer"));
    }
}
