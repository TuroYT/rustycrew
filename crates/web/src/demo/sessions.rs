//! Conversations that the agents of Ada keep on her machine.

use super::{Answer, Demo, missing, now, ok, threads, views};
use leptos::prelude::*;
use rustycrew_proto::rpc::SessionImport;
use rustycrew_proto::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

const HOUR: Millis = 3_600_000;
const DAY: Millis = 24 * HOUR;

#[derive(Default)]
pub(super) struct Sessions {
    /// The first list comes without the numbers of messages.
    counted: Cell<bool>,
    imported: RefCell<HashMap<String, ThreadId>>,
}

/// Folder, title, hours ago, messages, branch.
type Told = (&'static str, &'static str, i64, u32, Option<&'static str>);

const TOLD: &[Told] = &[
    (
        "ledger",
        "Find why the totals are off by a cent",
        1,
        42,
        Some("fix/rounding"),
    ),
    (
        "ledger",
        "Write a migration for the new currency column",
        5,
        118,
        Some("feat/currencies"),
    ),
    (
        "ledger",
        "Explain how the importer deals with duplicates",
        26,
        9,
        Some("main"),
    ),
    (
        "ledger",
        "Speed up the monthly report",
        80,
        64,
        Some("perf/report"),
    ),
    ("ledger", "Add tests for negative balances", 170, 31, None),
    ("ledger", "Rename the account kinds", 300, 12, None),
    (
        "ledger",
        "Set up continuous integration",
        900,
        77,
        Some("ci"),
    ),
    (
        "compiler",
        "Make error messages point at the right column",
        3,
        203,
        Some("diagnostics"),
    ),
    ("compiler", "Parse nested comments", 52, 28, Some("main")),
    (
        "clients/northwind/2026/warehouse-inventory-synchronisation-service",
        "Retry the requests that time out",
        30,
        17,
        Some("feat/retry-the-requests-that-time-out-with-a-longer-delay-each-time"),
    ),
    (
        "old-site",
        "Move the blog to a static generator",
        2200,
        90,
        Some("main"),
    ),
    (
        "tmp/try-regex",
        "Test a regular expression for dates",
        2300,
        4,
        None,
    ),
];
/// Of the first one: a terminal has it open.
const OPEN: usize = 0;
/// Went on since it was imported.
const BEHIND: usize = 2;
/// Folders that are gone.
const LOST: [&str; 2] = ["old-site", "tmp/try-regex"];

fn agent_of(at: usize) -> AgentId {
    if at % 4 == 3 { "codex" } else { "claude" }.into()
}

impl Demo {
    pub(super) fn sessions(&self) -> Answer {
        let now = now();
        let counted = self.sessions.counted.replace(true);
        let imported = self.sessions.imported.borrow();
        let mut folders: Vec<SessionFolder> = Vec::new();
        for (at, &(folder, title, hours, messages, branch)) in TOLD.iter().enumerate() {
            let id = at.to_string();
            let last_active = now - hours * HOUR;
            let known = imported.get(&id).cloned();
            let session = PastSession {
                agent: agent_of(at),
                title: title.into(),
                started_at: last_active - HOUR,
                last_active,
                messages: counted.then_some(messages),
                branch: branch.map(str::to_owned),
                ran_in: match folder {
                    _ if at == 1 => Some("/home/ada/code/ledger-worktrees/currencies".into()),
                    lost if LOST.contains(&lost) => Some(format!("/home/ada/code/{lost}")),
                    _ => None,
                },
                open_in: (at == OPEN).then_some(SessionHolder::Terminal),
                behind: at == BEHIND && known.is_none(),
                thread_id: known.or_else(|| (at == BEHIND).then(|| threads::STREAMING.into())),
                id,
            };
            let missing = LOST.contains(&folder);
            let (path, name) = match missing {
                true => (String::new(), "Folders that no longer exist"),
                false => (
                    format!("/home/ada/code/{folder}"),
                    folder.rsplit('/').next().unwrap_or(folder),
                ),
            };
            match folders.iter_mut().find(|known| known.path == path) {
                Some(known) => known.sessions.push(session),
                None => folders.push(SessionFolder {
                    name: name.into(),
                    project_id: self.project_at(&path),
                    missing,
                    path,
                    sessions: vec![session],
                }),
            }
        }
        ok(SessionList {
            folders,
            counting: !counted,
            truncated: false,
        })
    }

    fn project_at(&self, path: &str) -> Option<ProjectId> {
        self.app.shell.projects.with_untracked(|projects| {
            let found = projects.iter().find(|project| project.path == path);
            found.map(|project| project.id.clone())
        })
    }

    pub(super) fn import_session(&self, call: SessionImport) -> Answer {
        let at = call.id.parse::<usize>().ok();
        let Some((at, &(folder, title, hours, ..))) = at.and_then(|at| Some((at, TOLD.get(at)?)))
        else {
            return Err(missing("session"));
        };
        let path = format!("/home/ada/code/{folder}");
        let project = match call.project_id.or_else(|| self.project_at(&path)) {
            Some(project) => project,
            None => {
                self.add_project(&path)?;
                folder.into()
            }
        };
        let then = now() - (hours * HOUR).min(400 * DAY);
        let mut thread = threads::thread(then, &format!("past-{at}"), project.as_str(), title);
        // As the server does: what is recent stays among the active threads.
        thread.settled_at = (hours > 72).then_some(then);
        thread.config.agent = call.agent;
        let mut turn = views::turn(&format!("past-turn-{at}"), &thread.id, 1, then);
        views::finish(&mut turn, then + HOUR / 20);
        let said = [
            views::user(title),
            views::assistant(
                "I looked at it in the terminal. Here is what I found, and what is left to do.",
                false,
            ),
        ];
        let items = (0..).zip(said);
        let items = items
            .map(|(at, body)| views::item(&turn.id, at, then, body))
            .collect();
        self.start_thread(thread.clone(), vec![turn], items);
        self.sessions
            .imported
            .borrow_mut()
            .insert(call.id, thread.id.clone());
        ok(thread)
    }
}
