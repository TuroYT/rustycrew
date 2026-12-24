//! What the demo shows.

use rustycrew_proto::rpc::FolderListing;
use rustycrew_proto::*;
use serde_json::json;

const MINUTE: Millis = 60_000;
const HOUR: Millis = 60 * MINUTE;
const DAY: Millis = 24 * HOUR;

pub const STREAMING: &str = "stream";
pub const ASKING: &str = "approve";
pub const LONG: &str = "long";

pub const PROSE: &str = "The session check runs before the cookie is parsed, so a browser that was just paired is sent back to the pairing screen once. I moved it after the parser and added a test for the first request.\n\n## What changed\n\n- `auth::device` reads the cookie first, then the bearer token\n- an expired session answers 401 with a readable message\n- the socket closes as soon as a device is revoked\n\n```rust\npub async fn device(headers: &HeaderMap) -> Option<Device> {\n    let token = cookie(headers).or_else(|| bearer(headers))?;\n    store.session(&hash(token)).await\n}\n```\n\n| Case | Before | After |\n|---|---|---|\n| first request | 401 | 200 |\n| revoked device | open socket | closed |\n\nRun `cargo test -p rustycrew-server auth` to check it. Accents and emoji survive cuts: été, naïve, 🦀.";

pub fn config() -> RunConfig {
    RunConfig {
        agent: "claude".into(),
        model: Some("opus".into()),
        effort: Some("high".into()),
        mode: PermissionMode::Supervised,
        plan: false,
    }
}

pub fn project(id: &str, name: &str, position: i64) -> Project {
    Project {
        id: id.into(),
        name: name.into(),
        path: format!("/home/ada/code/{id}"),
        is_git: true,
        default_branch: Some("main".into()),
        missing: false,
        position,
        pinned: false,
        created_at: 0,
        default_config: None,
        default_workspace: None,
        actions: Vec::new(),
    }
}

pub fn thread(now: Millis, id: &str, project: &str, title: &str) -> Thread {
    let workspace = Workspace {
        kind: WorkspaceKind::Local,
        path: format!("/home/ada/code/{project}"),
        branch: Some("main".into()),
        base_branch: None,
    };
    let created = now - 3 * DAY;
    let mut thread = Thread::new(
        id.into(),
        project.into(),
        title,
        config(),
        workspace,
        created,
    );
    thread.last_activity_at = now;
    thread.last_visited_at = Some(now);
    thread.context = Some(ContextUsage {
        used: 84_000,
        window: Some(200_000),
        auto_compact_at: Some(160_000),
    });
    thread
}

fn pull_request() -> PullRequest {
    PullRequest {
        number: 128,
        url: "https://github.com/ada/ledger/pull/128".into(),
        title: "Import CAMT.053 statements".into(),
        state: PrState::Open,
        checks: CheckState::Passing,
        base: "main".into(),
        head: "crew/review".into(),
    }
}

fn threads(now: Millis) -> Vec<Thread> {
    let make = |id: &str, project: &str, title: &str, age: Millis, edit: fn(&mut Thread)| {
        let mut thread = thread(now, id, project, title);
        thread.last_activity_at = now - age;
        edit(&mut thread);
        thread
    };
    let worktree = |thread: &mut Thread| {
        let branch = format!("crew/{}", thread.id);
        thread.workspace = Workspace {
            kind: WorkspaceKind::Worktree,
            path: format!("/home/ada/.local/share/rustycrew/worktrees/{branch}"),
            branch: Some(branch),
            base_branch: Some("main".into()),
        };
    };
    let mut list = vec![
        make(
            STREAMING,
            "ledger",
            "Fix the first request after pairing",
            0,
            |t| {
                t.status = ThreadStatus::Running;
            },
        ),
        make(
            ASKING,
            "ledger",
            "Remove the unused migrations",
            4 * MINUTE,
            |t| {
                t.status = ThreadStatus::NeedsApproval;
            },
        ),
        make(
            "ask",
            "atlas",
            "Choose a tile format for offline maps",
            12 * MINUTE,
            |t| {
                t.status = ThreadStatus::NeedsAnswer;
            },
        ),
        make(
            "review",
            "ledger",
            "Import bank statements in CAMT.053",
            40 * MINUTE,
            |t| {
                t.last_turn_ended_at = Some(t.last_activity_at);
                t.last_visited_at = Some(t.last_activity_at - 1);
                t.pull_request = Some(pull_request());
            },
        ),
        make(
            "failed",
            "atlas",
            "Upgrade the renderer to wgpu 29",
            2 * HOUR,
            |t| {
                t.status = ThreadStatus::Failed;
            },
        ),
        make("pinned", "atlas", "Release checklist", DAY, |t| {
            t.pinned = true
        }),
        make(
            LONG,
            "ledger",
            "A very long conversation about rounding, currencies and every edge case between them",
            3 * HOUR,
            |_| {},
        ),
        make(
            "plain",
            "atlas",
            "Why is the first frame slow?",
            5 * DAY,
            |_| {},
        ),
        make(
            "arabic",
            "atlas",
            "إصلاح اتجاه النص في القائمة",
            6 * DAY,
            |_| {},
        ),
        make("done", "ledger", "Rename Account to Book", 9 * DAY, |t| {
            t.settled_at = Some(1)
        }),
        make(
            "done2",
            "ledger",
            "Drop support for SQLite 3.30",
            20 * DAY,
            |t| t.settled_at = Some(1),
        ),
    ];
    for thread in &mut list[1..4] {
        worktree(thread);
    }
    list
}

pub fn archived(now: Millis) -> Vec<Thread> {
    let mut thread = thread(now, "archived", "atlas", "Try a hexagonal grid");
    thread.archived_at = Some(now - 30 * DAY);
    thread.last_activity_at = now - 31 * DAY;
    vec![thread]
}

fn agents() -> Vec<AgentInfo> {
    let model = |id: &str, name: &str, efforts: &[&str]| ModelInfo {
        id: id.into(),
        name: name.into(),
        description: None,
        efforts: efforts.iter().map(|e| EffortInfo::new(*e)).collect(),
        context_window: Some(200_000),
    };
    let all = ["low", "medium", "high"];
    let capabilities = Capabilities {
        steer: true,
        resume: true,
        fork: true,
        images: true,
        plan: true,
        mcp: true,
        modes: PermissionMode::ALL.to_vec(),
        disabled_modes: Vec::new(),
    };
    let command = |name: &str, description: &str| SlashCommand {
        name: name.into(),
        description: description.into(),
        argument_hint: String::new(),
    };
    vec![
        AgentInfo {
            id: "claude".into(),
            name: "Claude Code".into(),
            driver: Driver::Claude,
            status: AgentStatus::Ready,
            version: Some("2.1.0".into()),
            models: vec![
                model("opus", "Opus", &all),
                model("sonnet", "Sonnet", &all),
                model("haiku", "Haiku", &[]),
            ],
            default_model: Some("sonnet".into()),
            commands: vec![
                command("compact", "Summarise the conversation to free context"),
                command("review", "Review the current changes"),
            ],
            capabilities: capabilities.clone(),
        },
        AgentInfo {
            id: "codex".into(),
            name: "Codex".into(),
            driver: Driver::Codex,
            status: AgentStatus::SignedOut {
                hint: "Run codex login in a terminal.".into(),
            },
            version: Some("0.90.0".into()),
            models: Vec::new(),
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities {
                fork: false,
                ..capabilities
            },
        },
        AgentInfo {
            id: "opencode".into(),
            name: "OpenCode".into(),
            driver: Driver::Acp,
            status: AgentStatus::Missing {
                hint: "Install opencode, then refresh.".into(),
            },
            version: None,
            models: Vec::new(),
            default_model: None,
            commands: Vec::new(),
            capabilities: Capabilities::default(),
        },
    ]
}

pub fn terminal(now: Millis, id: &str, project: &str, title: &str) -> TerminalInfo {
    TerminalInfo {
        id: id.into(),
        project_id: project.into(),
        thread_id: None,
        title: title.into(),
        cwd: format!("/home/ada/code/{project}"),
        cols: 80,
        rows: 24,
        exit_code: None,
        busy: false,
        created_at: now,
    }
}

pub fn hello(now: Millis) -> Hello {
    let mut ledger = project("ledger", "ledger", 1);
    ledger.actions = vec![
        ProjectAction {
            name: "tests".into(),
            command: "cargo test".into(),
            on_worktree: false,
        },
        ProjectAction {
            name: "dev server".into(),
            command: "trunk serve".into(),
            on_worktree: false,
        },
    ];
    let mut missing = project("notes", "notes", 3);
    missing.missing = true;
    let settings = Settings {
        default_config: config(),
        ..Settings::default()
    };
    Hello {
        protocol: PROTOCOL_VERSION,
        server_name: "workshop".into(),
        server_version: "0.1.0".into(),
        boot_id: "demo".into(),
        home: "/home/ada".into(),
        access: Access::Full,
        projects: vec![ledger, project("atlas", "atlas", 2), missing],
        threads: threads(now),
        agents: agents(),
        settings,
        schedules: vec![Schedule {
            id: "nightly".into(),
            spec: ScheduleSpec {
                name: "Update dependencies".into(),
                prompt: "Update the dependencies, run the tests and open a pull request.".into(),
                recurrence: Recurrence::Daily {
                    hour: 6,
                    minute: 30,
                    weekdays: vec![0, 1, 2, 3, 4],
                },
                target: ScheduleTarget::NewThread {
                    project_id: "ledger".into(),
                    config: config(),
                    workspace: WorkspaceKind::Worktree,
                },
                enabled: true,
                time_zone: None,
            },
            next_run_at: Some(now + 9 * HOUR),
            last_run_at: Some(now - 15 * HOUR),
            last_thread_id: Some("review".into()),
            last_error: None,
            last_status: RunStatus::Succeeded,
        }],
        terminals: vec![terminal(now, "term-1", "ledger", "zsh")],
    }
}

pub fn turn(id: &str, thread: &ThreadId, ordinal: u32, started_at: Millis) -> Turn {
    Turn {
        id: id.into(),
        thread_id: thread.clone(),
        ordinal,
        status: TurnStatus::Running,
        error: None,
        failure: None,
        config: config(),
        started_at,
        ended_at: None,
        usage: None,
        checkpoint: Checkpoint::Pending,
    }
}

pub fn finish(turn: &mut Turn, at: Millis) {
    turn.status = TurnStatus::Completed;
    turn.ended_at = Some(at);
    turn.usage = Some(TokenUsage {
        input: 2_400,
        output: 1_900,
        cache_read: 61_000,
        cache_write: 4_000,
        cost_usd: Some(0.18),
    });
    turn.checkpoint = Checkpoint::Ready {
        files: 2,
        additions: 14,
        deletions: 5,
    };
}

pub fn item(turn: &TurnId, ordinal: i64, at: Millis, body: ItemBody) -> Item {
    Item {
        id: format!("{turn}-{ordinal}").into(),
        turn_id: Some(turn.clone()),
        parent_id: None,
        ordinal,
        created_at: at,
        ended_at: None,
        body,
    }
}

pub fn user(text: &str) -> ItemBody {
    ItemBody::User {
        text: text.into(),
        attachments: Vec::new(),
        comments: Vec::new(),
        state: MessageState::Sent,
    }
}

pub fn assistant(text: &str, streaming: bool) -> ItemBody {
    ItemBody::Assistant {
        text: text.into(),
        streaming,
    }
}

fn tool(name: &str, kind: ToolKind, title: &str, status: ToolStatus, output: &str) -> ItemBody {
    ItemBody::Tool(ToolCall {
        name: name.into(),
        kind,
        title: title.into(),
        status,
        input: json!({ "command": title }),
        output: output.into(),
        output_truncated: false,
        exit_code: match (kind, status) {
            (ToolKind::Command, ToolStatus::Completed) => Some(0),
            (ToolKind::Command, ToolStatus::Failed) => Some(101),
            _ => None,
        },
        changes: Vec::new(),
        ended_at: None,
        background: false,
        agent: None,
    })
}

fn edit() -> ItemBody {
    let ItemBody::Tool(mut call) = tool(
        "Edit",
        ToolKind::Edit,
        "src/auth.rs",
        ToolStatus::Completed,
        "",
    ) else {
        unreachable!("tool() builds a tool");
    };
    call.changes = vec![FileChange {
        path: "src/auth.rs".into(),
        kind: ChangeKind::Modified,
        patch: Some("@@ -12,3 +12,3 @@ async fn device\n let store = &app.store;\n-let token = bearer(headers)?;\n+let token = cookie(headers).or_else(|| bearer(headers))?;\n store.session(&hash(token)).await\n".into()),
    }];
    ItemBody::Tool(call)
}

/// The rows of one finished turn.
fn past_turn(turn: &TurnId, at: Millis) -> Vec<Item> {
    use {ToolKind as K, ToolStatus as S};
    let bodies = vec![
        user("The first request after pairing answers 401. Find out why and fix it."),
        ItemBody::Reasoning {
            text: "The cookie is set by the pairing response, so the next request should carry it."
                .into(),
            streaming: false,
        },
        ItemBody::Todo {
            steps: vec![
                PlanStep {
                    text: "Reproduce with a test".into(),
                    status: StepStatus::Done,
                },
                PlanStep {
                    text: "Read the cookie before the token".into(),
                    status: StepStatus::Active,
                },
                PlanStep {
                    text: "Run the whole suite".into(),
                    status: StepStatus::Pending,
                },
            ],
        },
        tool(
            "Grep",
            K::Search,
            "cookie",
            S::Completed,
            "src/auth.rs:14\nsrc/http.rs:88\n",
        ),
        tool("Read", K::Read, "src/auth.rs", S::Completed, ""),
        edit(),
        tool(
            "Bash",
            K::Command,
            "cargo test auth",
            S::Failed,
            "running 9 tests\ntest first_request ... FAILED\n",
        ),
        tool(
            "Bash",
            K::Command,
            "cargo test auth",
            S::Completed,
            "running 9 tests\ntest result: ok. 9 passed\n",
        ),
        ItemBody::Notice {
            level: NoticeLevel::Warning,
            text: "The agent retried after a rate limit.".into(),
        },
        assistant(PROSE, false),
    ];
    (1..)
        .zip(bodies)
        .map(|(ordinal, body)| item(turn, ordinal, at + ordinal * 1000, body))
        .collect()
}

pub fn view(now: Millis, thread: Thread) -> ThreadView {
    let id = thread.id.clone();
    let first: TurnId = format!("{id}-turn-1").into();
    let mut done = turn(first.as_str(), &id, 1, now - HOUR);
    finish(&mut done, now - HOUR + 134_000);
    let mut view = ThreadView {
        thread,
        seq: 1,
        turns: vec![done],
        items: past_turn(&first, now - HOUR),
        has_older: false,
        requests: Vec::new(),
        queue: Vec::new(),
    };
    match id.as_str() {
        STREAMING => view.queue.push(QueuedMessage {
            id: "queued-1".into(),
            text: "Then update the changelog.".into(),
            attachments: Vec::new(),
            comments: Vec::new(),
            created_at: now,
        }),
        ASKING => view.requests.push(approval(&id, &first, now)),
        "ask" => view.requests.push(questions(&id, &first, now)),
        "failed" => {
            view.turns[0].status = TurnStatus::Failed;
            view.turns[0].error = Some("The agent process ended with code 1.".into());
        }
        LONG => {
            let text = "Rounding half to even keeps the sum of the parts equal to the total more often than rounding half up.";
            view.items = (1..=2000)
                .map(|n| {
                    let body = if n % 5 == 1 {
                        user("And with three decimals?")
                    } else {
                        assistant(text, false)
                    };
                    item(&first, n, now - HOUR, body)
                })
                .collect();
            view.has_older = true;
        }
        _ => {}
    }
    view
}

fn approval(thread: &ThreadId, turn: &TurnId, now: Millis) -> Request {
    Request {
        id: "request-1".into(),
        thread_id: thread.clone(),
        turn_id: turn.clone(),
        item_id: None,
        created_at: now - 4 * MINUTE,
        body: RequestBody::Approval {
            tool: "Bash".into(),
            kind: ToolKind::Command,
            title: "rm -r migrations/2024".into(),
            reason: Some("The files are no longer referenced.".into()),
            input: json!({ "command": "rm -r migrations/2024" }),
            changes: Vec::new(),
            can_allow_session: true,
            can_allow_project: true,
        },
    }
}

fn questions(thread: &ThreadId, turn: &TurnId, now: Millis) -> Request {
    let option = |label: &str, description: &str| QuestionOption {
        label: label.into(),
        description: description.into(),
    };
    Request {
        id: "request-2".into(),
        thread_id: thread.clone(),
        turn_id: turn.clone(),
        item_id: None,
        created_at: now - 12 * MINUTE,
        body: RequestBody::Questions {
            questions: vec![
                Question {
                    id: "format".into(),
                    header: "Tile format".into(),
                    text: "Which format should offline tiles use?".into(),
                    options: vec![
                        option("PMTiles", "One file, read by ranges"),
                        option("MBTiles", "SQLite, easy to update"),
                    ],
                    multiple: false,
                    allow_other: true,
                },
                Question {
                    id: "zoom".into(),
                    header: "Zoom levels".into(),
                    text: "Which levels should be downloaded?".into(),
                    options: vec![
                        option("0 to 8", ""),
                        option("9 to 12", ""),
                        option("13 to 15", ""),
                    ],
                    multiple: true,
                    allow_other: false,
                },
            ],
        },
    }
}

pub fn folders(path: Option<&str>) -> FolderListing {
    let path = path.unwrap_or("/home/ada");
    let path = if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    };
    let names: &[(&str, bool)] = match path {
        "/" => &[("etc", false), ("home", false), ("srv", false)],
        "/home" => &[("ada", false)],
        "/home/ada" => &[
            ("code", false),
            ("Documents", false),
            ("Images de l'été", false),
        ],
        "/home/ada/code" => &[
            ("atlas", true),
            ("compiler", true),
            ("ledger", true),
            ("scratch", false),
        ],
        _ => &[],
    };
    let parent = path.rsplit_once('/').filter(|_| path != "/");
    FolderListing {
        path: path.to_owned(),
        parent: parent.map(|(parent, _)| if parent.is_empty() { "/" } else { parent }.to_owned()),
        folders: names
            .iter()
            .map(|(name, is_git)| DirEntry {
                name: (*name).into(),
                path: format!("{}/{name}", path.trim_end_matches('/')),
                is_dir: true,
                is_git: *is_git,
            })
            .collect(),
    }
}

pub fn git_status() -> GitStatus {
    let file = |path: &str, kind, untracked| FileStatus {
        path: path.into(),
        old_path: None,
        kind,
        untracked,
        conflicted: false,
    };
    GitStatus {
        branch: Some("crew/review".into()),
        upstream: Some("origin/crew/review".into()),
        ahead: 2,
        behind: 0,
        files: vec![
            file("src/auth.rs", ChangeKind::Modified, false),
            file("src/import/camt.rs", ChangeKind::Added, true),
            file("migrations/2024/01.sql", ChangeKind::Deleted, false),
        ],
        has_remote: true,
        can_open_pr: true,
        default_branch: Some("main".into()),
        ahead_of_default: 2,
        host: GitHost::GitHub,
        pr: Some(pull_request()),
    }
}

pub fn diff() -> Diff {
    let line = |kind, old, new, text: &str| DiffLine {
        kind,
        old,
        new,
        text: text.into(),
    };
    use LineKind::{Added, Context, Removed};
    let auth = FileDiff {
        path: "src/auth.rs".into(),
        old_path: None,
        kind: ChangeKind::Modified,
        binary: false,
        additions: 2,
        deletions: 1,
        hunks: vec![Hunk {
            header: "async fn device(headers: &HeaderMap)".into(),
            old_start: 12,
            new_start: 12,
            lines: vec![
                line(Context, Some(12), Some(12), "    let store = &app.store;"),
                line(Removed, Some(13), None, "    let token = bearer(headers)?;"),
                line(
                    Added,
                    None,
                    Some(13),
                    "    // A browser sends a cookie, the CLI a token.",
                ),
                line(
                    Added,
                    None,
                    Some(14),
                    "    let token = cookie(headers).or_else(|| bearer(headers))?;",
                ),
                line(
                    Context,
                    Some(14),
                    Some(15),
                    "    store.session(&hash(token)).await",
                ),
            ],
        }],
        truncated: false,
    };
    let added = FileDiff {
        path: "src/import/camt.rs".into(),
        old_path: None,
        kind: ChangeKind::Added,
        binary: false,
        additions: 12,
        deletions: 0,
        hunks: vec![Hunk {
            header: String::new(),
            old_start: 0,
            new_start: 1,
            lines: (1..=12)
                .map(|n| {
                    line(
                        Added,
                        None,
                        Some(n),
                        &format!("const FIELD_{n}: &str = \"Ntry/{n}\";"),
                    )
                })
                .collect(),
        }],
        truncated: false,
    };
    let image = FileDiff {
        path: "docs/écran.png".into(),
        old_path: None,
        kind: ChangeKind::Modified,
        binary: true,
        additions: 0,
        deletions: 0,
        hunks: Vec::new(),
        truncated: false,
    };
    Diff {
        files: vec![auth, added, image],
    }
}

pub fn commits(now: Millis) -> Vec<Commit> {
    [
        "fix: read the cookie before the token",
        "test: cover the first request",
        "chore: update dependencies",
    ]
    .iter()
    .zip(1..)
    .map(|(subject, n)| Commit {
        sha: format!("{n}f3a9c0d1e2b4a5f60718293a4b5c6d7e8f90a1b"),
        subject: (*subject).into(),
        author: "Ada".into(),
        committed_at: now - n * 5 * HOUR,
    })
    .collect()
}

pub fn branches(now: Millis) -> BranchPage {
    let branches: Vec<Branch> = [
        ("main", false),
        ("crew/review", true),
        ("crew/approve", false),
    ]
    .iter()
    .map(|(name, current)| Branch {
        name: (*name).into(),
        remote: false,
        current: *current,
        checked_out_at: None,
        committed_at: now - DAY,
        default: *name == "main",
        pr: None,
    })
    .collect();
    BranchPage {
        total: branches.len() as u32,
        branches,
        next_cursor: None,
    }
}

pub const FILES: &[&str] = &[
    "Cargo.toml",
    "README.md",
    "src/auth.rs",
    "src/http.rs",
    "src/import/camt.rs",
    "src/main.rs",
];

/// The entries directly under a folder of [`FILES`].
pub fn list(folder: &str) -> Vec<DirEntry> {
    let prefix = match folder.trim_matches('/') {
        "" | "." => String::new(),
        folder => format!("{folder}/"),
    };
    let mut entries: Vec<DirEntry> = Vec::new();
    for rest in FILES
        .iter()
        .filter_map(|file| file.strip_prefix(prefix.as_str()))
    {
        let (name, is_dir) = match rest.split_once('/') {
            Some((name, _)) => (name, true),
            None => (rest, false),
        };
        if !entries.iter().any(|entry| entry.name == name) {
            entries.push(DirEntry {
                name: name.into(),
                path: format!("{prefix}{name}"),
                is_dir,
                is_git: false,
            });
        }
    }
    entries.sort_by_key(|entry| (!entry.is_dir, entry.name.clone()));
    entries
}

pub fn usage(now: Millis) -> UsageReport {
    let rows = (0..14_i64)
        .flat_map(|n| {
            let date = js_sys::Date::new(&((now - n * DAY) as f64).into());
            let day = String::from(date.to_iso_string());
            let day = day.get(..10).unwrap_or_default().to_owned();
            [("opus", 9 + n as u64 % 5), ("sonnet", 4 + n as u64 % 3)].map(|(model, size)| {
                UsageRow {
                    day: day.clone(),
                    agent: "claude".into(),
                    model: model.into(),
                    turns: size as u32,
                    usage: TokenUsage {
                        input: size * 12_000,
                        output: size * 5_000,
                        cache_read: size * 310_000,
                        cache_write: size * 22_000,
                        cost_usd: Some(size as f64 * 0.41),
                    },
                    unpriced: false,
                }
            })
        })
        .collect();
    let limit = |label: &str, used, hours, window| LimitWindow {
        agent: "claude".into(),
        label: label.into(),
        used,
        resets_at: Some(now + hours * HOUR),
        updated_at: now,
        window_ms: Some(window),
    };
    UsageReport {
        rows,
        limits: vec![
            limit("5 hours", 0.42, 3, 5 * HOUR),
            limit("Week", 0.81, 60, 7 * DAY),
        ],
    }
}

pub fn devices(now: Millis) -> Vec<Device> {
    let device = |id: &str, name: &str, access, current| Device {
        id: id.into(),
        name: name.into(),
        access,
        created_at: now - 20 * DAY,
        last_seen_at: if current { now } else { now - 2 * DAY },
        current,
    };
    vec![
        device("d1", "Firefox on Linux", Access::Full, true),
        device("d2", "Safari on iPhone", Access::ReadOnly, false),
    ]
}

pub fn pairing(now: Millis, origin: &str) -> Pairing {
    let code = "7KQF-M2XD".to_owned();
    // Looks like a QR code without being one: there is nothing to pair with.
    let qr = (0..25_u32)
        .map(|y| {
            (0..25_u32)
                .map(|x| (x * 7 + y * 13 + x * y) % 3 == 0)
                .collect()
        })
        .collect();
    Pairing {
        url: format!("{origin}/#pair={code}"),
        code,
        expires_at: now + 15 * MINUTE,
        qr,
    }
}
