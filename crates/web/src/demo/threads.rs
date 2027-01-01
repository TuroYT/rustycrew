//! The threads of the demo, one in every state the sidebar can show.

use super::data::{DAY, HOUR, MINUTE, config};
use super::repo::pull_request;
use rustycrew_proto::*;

/// Streams an answer once it is open.
pub const STREAMING: &str = "stream";
pub const LONG: &str = "long";
/// Settled threads that only fill the shelf.
const OLD: [&str; 14] = [
    "Rename Account to Book",
    "Drop support for SQLite 3.30",
    "Sort imports in every crate",
    "Explain the retry loop",
    "Write the 0.4 changelog",
    "Find the slow query",
    "Add a dark favicon",
    "Remove dead feature flags",
    "Draft the privacy page",
    "Compare two CSV parsers",
    "Fix the flaky clock test",
    "Use tabs in Makefiles",
    "Translate the empty states",
    "Try sccache in CI",
];

/// A thread that ended its last turn just now, already seen.
pub fn thread(now: Millis, id: &str, project: &str, title: &str) -> Thread {
    let workspace = Workspace {
        kind: WorkspaceKind::Local,
        path: format!("/home/ada/code/{project}"),
        branch: Some("main".into()),
        base_branch: None,
        borrowed: false,
    };
    let mut thread = Thread::new(id.into(), project.into(), title, config(), workspace, now);
    thread.last_visited_at = Some(now);
    thread.context = Some(ContextUsage {
        used: 84_000,
        window: Some(200_000),
        auto_compact_at: Some(160_000),
    });
    thread
}

/// The same thread after a turn of two minutes that ended this long ago.
fn worked(now: Millis, id: &str, project: &str, title: &str, age: Millis) -> Thread {
    let mut thread = thread(now, id, project, title);
    let started = now - age - 2 * MINUTE;
    thread.created_at = started - HOUR;
    thread.last_activity_at = now - age;
    thread.last_user_message_at = Some(started);
    thread.turn_started_at = Some(started);
    thread.last_turn_ended_at = Some(now - age);
    thread.last_turn_outcome = Some(TurnOutcome::Completed);
    thread
}

fn in_worktree(thread: &mut Thread) {
    let branch = format!("crew/{}", thread.id);
    thread.workspace = Workspace {
        kind: WorkspaceKind::Worktree,
        path: format!("/home/ada/.local/share/rustycrew/worktrees/{branch}"),
        branch: Some(branch),
        base_branch: Some("main".into()),
        borrowed: false,
    };
}

fn busy(thread: &mut Thread, status: ThreadStatus) {
    thread.status = status;
    thread.turn_started_at = Some(thread.last_activity_at);
    thread.last_user_message_at = thread.turn_started_at;
}

fn unseen(thread: &mut Thread) {
    thread.last_visited_at = thread.turn_started_at;
}

fn fail(thread: &mut Thread, reason: Option<StatusReason>) {
    thread.status = ThreadStatus::Failed;
    thread.last_turn_outcome = Some(TurnOutcome::Failed);
    thread.reason = reason;
    unseen(thread);
}

fn snooze(thread: &mut Thread, until: Millis) {
    thread.snoozed_until = Some(until);
    thread.snoozed_at = thread.last_turn_ended_at;
}

/// In the order they are listed when nothing moved them.
pub fn list(now: Millis) -> Vec<Thread> {
    let make = |id: &str, project: &str, title: &str, age, edit: &dyn Fn(&mut Thread)| {
        let mut thread = worked(now, id, project, title, age);
        edit(&mut thread);
        thread
    };
    let mut list = vec![
        make(
            STREAMING,
            "ledger",
            "Fix the first request after pairing",
            42_000,
            &|t| {
                busy(t, ThreadStatus::Running);
                t.subagent_count = 2;
            },
        ),
        make("setup", "atlas", "Render contour lines", 9_000, &|t| {
            in_worktree(t);
            busy(t, ThreadStatus::Starting);
            t.reason = Some(StatusReason::SettingUp);
        }),
        make(
            super::members::THREAD,
            "ledger",
            "Bring the yearly report into one currency",
            28 * MINUTE,
            &|t| {
                busy(t, ThreadStatus::NeedsApproval);
                t.subagent_count = 5;
            },
        ),
        make(
            "approve",
            "ledger",
            "Remove the unused migrations",
            4 * MINUTE,
            &|t| {
                in_worktree(t);
                busy(t, ThreadStatus::NeedsApproval);
            },
        ),
        make(
            "ask",
            "atlas",
            "Choose a tile format for offline maps",
            12 * MINUTE,
            &|t| {
                in_worktree(t);
                busy(t, ThreadStatus::NeedsAnswer);
            },
        ),
        make(
            "secret",
            "ledger",
            "Compare the plans with Stripe",
            10 * MINUTE,
            &|t| busy(t, ThreadStatus::NeedsAnswer),
        ),
        make(
            "waiting",
            "ledger",
            "Run the import against last year's statements",
            7 * MINUTE,
            &|t| {
                t.reason = Some(StatusReason::Background {
                    count: 2,
                    quiet: false,
                })
            },
        ),
        make(
            "review",
            "ledger",
            "Import bank statements in CAMT.053",
            40 * MINUTE,
            &|t| {
                in_worktree(t);
                unseen(t);
                t.pull_request = Some(pull_request());
            },
        ),
        make(
            "failed",
            "atlas",
            "Upgrade the renderer to wgpu 29",
            2 * HOUR,
            &|t| fail(t, None),
        ),
        make(
            "limited",
            "ledger",
            "Port the reports to the new query builder",
            HOUR,
            &|t| {
                let resets_at = Some(now + 2 * HOUR);
                fail(t, Some(StatusReason::UsageLimited { resets_at }));
                t.auto_resume = Some(AutoResume {
                    turn_id: "limited".into(),
                    at: resets_at,
                    tries: 0,
                    unpause: true,
                    restart: false,
                });
            },
        ),
        make("woke", "atlas", "Check the nightly benchmark", DAY, &|t| {
            t.woke_at = Some(now - 3 * MINUTE);
            t.unsettled_at = t.woke_at;
            t.last_visited_at = t.last_turn_ended_at;
        }),
        make("pinned", "atlas", "Release checklist", DAY, &|t| {
            t.pinned = true;
        }),
        make(
            "notes",
            "ledger",
            "Weekly review of open work",
            3 * DAY,
            &|t| {
                t.pinned = true;
                t.pin_order_key = Some("n".into());
            },
        ),
        make(
            LONG,
            "ledger",
            "A very long conversation about rounding, currencies and every edge case between them",
            3 * HOUR,
            &|_| {},
        ),
        make(
            "plain",
            "atlas",
            "Why is the first frame slow?",
            5 * DAY,
            &|t| {
                t.last_turn_outcome = Some(TurnOutcome::Interrupted);
            },
        ),
        make(
            "arabic",
            "atlas",
            "إصلاح اتجاه النص في القائمة",
            6 * DAY,
            &|_| {},
        ),
        make("snoozed", "ledger", "Answer the auditor", 5 * HOUR, &|t| {
            snooze(t, now + 20 * HOUR);
        }),
        make(
            "someday",
            "atlas",
            "Support a globe projection",
            8 * DAY,
            &|t| {
                snooze(t, SNOOZE_FOREVER);
            },
        ),
        make(
            "helper",
            "ledger",
            "Search for other cookie readers",
            30_000,
            &|t| {
                busy(t, ThreadStatus::Running);
                t.origin = Some(ThreadOrigin {
                    kind: OriginKind::Delegate,
                    thread_id: Some(STREAMING.into()),
                });
            },
        ),
    ];
    for (title, n) in OLD.iter().zip(0..) {
        let id = if n == 0 {
            "done".to_owned()
        } else {
            format!("done{}", n + 1)
        };
        let project = if n % 3 == 0 { "ledger" } else { "atlas" };
        list.push(make(&id, project, title, (9 + n) * DAY, &|t| {
            t.settled_at = Some(now - (3 + n) * DAY);
            t.last_visited_at = t.settled_at;
        }));
    }
    list
}

pub fn archived(now: Millis) -> Vec<Thread> {
    let mut thread = worked(now, "archived", "atlas", "Try a hexagonal grid", 31 * DAY);
    thread.archived_at = Some(now - 30 * DAY);
    vec![thread]
}
