//! The conversations of the demo.

use super::data::{HOUR, MINUTE, config};
use super::threads::{LONG, STREAMING};
use rustycrew_proto::*;
use serde_json::json;

pub const PROSE: &str = "The session check runs before the cookie is parsed, so a browser that was just paired is sent back to the pairing screen once. I moved it after the parser and added a test for the first request.\n\n## What changed\n\n- `auth::device` reads the cookie first, then the bearer token\n- an expired session answers 401 with a readable message\n- the socket closes as soon as a device is revoked\n\n```rust\npub async fn device(headers: &HeaderMap) -> Option<Device> {\n    let token = cookie(headers).or_else(|| bearer(headers))?;\n    store.session(&hash(token)).await\n}\n```\n\n| Case | Before | After |\n|---|---|---|\n| first request | 401 | 200 |\n| revoked device | open socket | closed |\n\nRun `cargo test -p rustycrew-server auth` to check it. Accents and emoji survive cuts: été, naïve, 🦀.";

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
        ended_at: (!body.is_open()).then_some(at + 800),
        body,
    }
}

pub fn user(text: &str) -> ItemBody {
    message(text, MessageState::Sent)
}

pub fn message(text: &str, state: MessageState) -> ItemBody {
    ItemBody::User {
        text: text.into(),
        attachments: Vec::new(),
        comments: Vec::new(),
        state,
        fresh: false,
    }
}

/// The message that starts a turn, in a new session or not.
pub fn opening(text: &str, fresh: bool) -> ItemBody {
    ItemBody::User {
        text: text.into(),
        attachments: Vec::new(),
        comments: Vec::new(),
        state: MessageState::Sent,
        fresh,
    }
}

pub fn assistant(text: &str, streaming: bool) -> ItemBody {
    ItemBody::Assistant {
        text: text.into(),
        streaming,
    }
}

fn thought(text: &str) -> ItemBody {
    ItemBody::Reasoning {
        text: text.into(),
        streaming: false,
    }
}

pub fn call(name: &str, kind: ToolKind, title: &str) -> ToolCall {
    ToolCall {
        status: ToolStatus::Completed,
        input: json!({ "command": title }),
        ..ToolCall::new(name, kind, title)
    }
}

pub fn command(title: &str, code: i32, output: &str) -> ItemBody {
    ItemBody::Tool(ToolCall {
        status: match code {
            0 => ToolStatus::Completed,
            _ => ToolStatus::Failed,
        },
        output: output.into(),
        exit_code: Some(code),
        ..call("Bash", ToolKind::Command, title)
    })
}

pub fn edit(path: &str, patch: &str) -> ItemBody {
    ItemBody::Tool(ToolCall {
        changes: vec![FileChange {
            path: path.into(),
            kind: ChangeKind::Modified,
            patch: Some(patch.into()),
        }],
        ..call("Edit", ToolKind::Edit, path)
    })
}

/// What an agent does and says in a turn that worked.
fn past_work() -> Vec<ItemBody> {
    let step = |text: &str, status| PlanStep {
        text: text.into(),
        status,
    };
    let search = ToolCall {
        output: "src/auth.rs:14\nsrc/http.rs:88\n".into(),
        ..call("Grep", ToolKind::Search, "cookie")
    };
    let patch = "@@ -12,3 +12,3 @@ async fn device\n let store = &app.store;\n-let token = bearer(headers)?;\n+let token = cookie(headers).or_else(|| bearer(headers))?;\n store.session(&hash(token)).await\n";
    vec![
        user("The first request after pairing answers 401. Find out why and fix it."),
        thought("The cookie is set by the pairing response, so the next request should carry it."),
        ItemBody::Todo {
            steps: vec![
                step("Reproduce with a test", StepStatus::Done),
                step("Read the cookie before the token", StepStatus::Active),
                step("Run the whole suite", StepStatus::Pending),
            ],
        },
        assistant(
            "I will look for the place that reads the cookie first.",
            false,
        ),
        ItemBody::Tool(search),
        ItemBody::Tool(call("Read", ToolKind::Read, "src/auth.rs")),
        edit("src/auth.rs", patch),
        command(
            "cargo test auth",
            101,
            "running 9 tests\ntest first_request ... FAILED\n",
        ),
        command(
            "cargo test auth",
            0,
            "running 9 tests\ntest result: ok. 9 passed\n",
        ),
        ItemBody::Notice {
            level: NoticeLevel::Warning,
            text: "The agent retried after a rate limit.".into(),
        },
        assistant(PROSE, false),
    ]
}

/// A script of Code Mode and the calls it made.
fn scripted() -> [ItemBody; 6] {
    let code = "const names = (await $`ls src/import`.text()).trim().split(\"\\n\");
const missing = [];
for (const name of names) {
  const text = await $`cat src/import/${name}`.text();
  if (!text.includes(\"currency\")) missing.push(name);
}
self.log(`${names.length} banks read`);
return missing;";
    let script = ToolCall {
        status: ToolStatus::Completed,
        input: json!({ "code": code, "description": "Find the banks that ignore the currency" }),
        output: "4 banks read\n[ 'ofx.rs', 'qif.rs' ]".into(),
        ..ToolCall::new(
            "REPL",
            ToolKind::Other,
            "Find the banks that ignore the currency",
        )
    };
    [
        ItemBody::Tool(script),
        command("ls src/import", 0, "camt.rs\nmt940.rs\nofx.rs\nqif.rs"),
        command(
            "cat src/import/camt.rs",
            0,
            "use super::Entry;\n\npub currency: Currency,",
        ),
        command(
            "cat src/import/mt940.rs",
            0,
            "use super::Entry;\n\npub currency: Currency,",
        ),
        command("cat src/import/ofx.rs", 0, "use super::Entry;"),
        command("cat src/import/qif.rs", 0, "use super::Entry;"),
    ]
}

/// What happened in the longest turn of the demo besides the usual work.
fn rare_rows() -> Vec<ItemBody> {
    let compacted = |state, after, reason: Option<&str>| ItemBody::Compacted {
        state,
        before: Some(158_000),
        after,
        reason: reason.map(str::to_owned),
    };
    let RequestBody::Questions { questions } = questions() else {
        return Vec::new();
    };
    let mut rows = vec![
        user("Now read the statements of every bank we support."),
        ItemBody::Answered {
            questions,
            answers: [
                ("format".to_owned(), vec!["PMTiles".to_owned()]),
                ("zoom".to_owned(), vec!["0 to 8".to_owned(), "9 to 12".to_owned()]),
            ]
            .into(),
        },
        message("Keep the old names in the exports.", MessageState::Read),
        compacted(CompactState::Failed, None, Some("The provider was overloaded.")),
        compacted(CompactState::Done, Some(31_000), None),
        ItemBody::Tool(subagent("Read the schemas of four banks", ToolStatus::Completed)),
        ItemBody::Plan {
            markdown: "# Import plan\n\n1. Parse the envelope\n2. Map entries to bookings\n3. Refuse unknown currencies".into(),
        },
        message("Also skip empty files.", MessageState::Cancelled),
    ];
    rows.extend(scripted());
    rows.push(
        assistant("All four banks import now. Two of them send amounts without a currency, which is refused with the line number.", false),
    );
    rows
}

fn subagent(title: &str, status: ToolStatus) -> ToolCall {
    let running = status == ToolStatus::Running;
    ToolCall {
        status,
        input: json!({ "description": title, "prompt": format!("{title}. Report the paths and one line about each.") }),
        output: if running {
            String::new()
        } else {
            "Found four schemas. The oldest one is from 2019.".into()
        },
        agent: Some(SubagentInfo {
            title: title.into(),
            model: Some("haiku".into()),
            tokens: Some(18_400),
            progress: running.then(|| "Reading src/import/camt.rs".into()),
            ..SubagentInfo::default()
        }),
        ..ToolCall::new("Task", ToolKind::Subagent, title)
    }
}

fn in_background(call: ToolCall) -> ItemBody {
    ItemBody::Tool(ToolCall {
        status: ToolStatus::Running,
        background: true,
        exit_code: None,
        ..call
    })
}

fn setup() -> ItemBody {
    let step = |label: &str, state| SetupStep {
        label: label.into(),
        state,
        started_at: None,
        ended_at: None,
    };
    ItemBody::Setup {
        steps: vec![
            step("Check project and base branch", SetupState::Done),
            step("Fetch base branch", SetupState::Done),
            step("Check out files", SetupState::Done),
            step("Run setup script", SetupState::Running),
            step("Start agent", SetupState::Pending),
        ],
        output: "$ cargo fetch\n    Updating crates.io index\n Downloading 214 crates\n".into(),
    }
}

/// A conversation being put together, turn by turn.
struct Script {
    view: ThreadView,
}

impl Script {
    /// Adds a turn with these rows, a second apart.
    fn turn(&mut self, started_at: Millis, bodies: Vec<ItemBody>) -> &mut Turn {
        let view = &mut self.view;
        let number = view.turns.len() as u32 + 1;
        let id: TurnId = format!("{}-turn-{number}", view.thread.id).into();
        let last = view.items.last().map_or(0, |item| item.ordinal);
        for (n, body) in (1..).zip(bodies) {
            view.items
                .push(item(&id, last + n, started_at + n * 1000, body));
        }
        let turn = turn(id.as_str(), &view.thread.id, number, started_at);
        view.turns.push(turn);
        &mut view.turns[number as usize - 1]
    }

    /// Asks something in the running turn, about its last row.
    fn ask(&mut self, now: Millis, body: RequestBody) {
        let view = &mut self.view;
        let Some(turn) = view.turns.last() else {
            return;
        };
        view.requests.push(Request {
            id: format!("{}-request", view.thread.id).into(),
            thread_id: view.thread.id.clone(),
            turn_id: turn.id.clone(),
            item_id: view.items.last().map(|item| item.id.clone()),
            created_at: now - MINUTE,
            body,
        });
    }
}

pub fn queued(id: &str, text: &str, at: Millis) -> QueuedMessage {
    QueuedMessage {
        id: id.into(),
        text: text.into(),
        attachments: Vec::new(),
        comments: Vec::new(),
        fresh: false,
        created_at: at,
    }
}

/// A conversation where nothing was said yet.
pub fn empty(thread: Thread) -> ThreadView {
    ThreadView {
        thread,
        seq: 1,
        turns: Vec::new(),
        items: Vec::new(),
        has_older: false,
        requests: Vec::new(),
        queue: Vec::new(),
        crew: Crew::default(),
    }
}

/// The conversation of a thread, as the server would send it.
pub fn view(now: Millis, thread: Thread) -> ThreadView {
    let id = thread.id.clone();
    let started = thread.turn_started_at.unwrap_or(now - HOUR);
    let ended = thread.last_turn_ended_at;
    let mut script = Script {
        view: empty(thread),
    };
    let before = started - HOUR;
    let at_rest = !matches!(
        id.as_str(),
        LONG | "failed" | "limited" | "waiting" | "review"
    );
    let first = if at_rest && ended.is_some_and(|ended| ended > started) {
        started
    } else {
        before
    };
    finish(script.turn(first, past_work()), first + 134_000);
    match id.as_str() {
        STREAMING => {
            script.view.queue = vec![
                queued("queued-1", "Then update the changelog.", now - MINUTE),
                queued("queued-2", "And tell me which release it goes into.", now),
            ];
        }
        "setup" => {
            script.turn(
                started,
                vec![user("Draw contour lines every ten metres."), setup()],
            );
        }
        super::members::THREAD => {
            let ask = user("Bring every amount of the yearly report into euros, and check it.");
            script.turn(started, vec![ask]);
            super::members::fill(&mut script.view, now);
        }
        "approve" => {
            let ItemBody::Tool(mut wanted) = command("rm -r migrations/2024", 0, "") else {
                return script.view;
            };
            wanted.status = ToolStatus::Running;
            wanted.exit_code = None;
            let ask = user("Delete the migrations nobody needs any more.");
            script.turn(started, vec![ask, ItemBody::Tool(wanted)]);
            script.ask(
                now,
                approval(
                    "rm -r migrations/2024",
                    "The files are no longer referenced.",
                ),
            );
        }
        "ask" => {
            script.turn(
                started,
                vec![user("Which tile format should we use offline?")],
            );
            script.ask(now, questions());
        }
        "secret" => {
            script.turn(
                started,
                vec![user("Compare our plans with those on Stripe.")],
            );
            let body = RequestBody::Secret {
                name: "STRIPE_API_KEY".into(),
                reason: "To list the plans. A restricted key that can read products is enough."
                    .into(),
            };
            script.ask(now, body);
        }
        "waiting" => {
            let server = call("Bash", ToolKind::Command, "cargo run -- import --year 2025");
            let agent = subagent(
                "Compare the totals with the old report",
                ToolStatus::Running,
            );
            let turn = script.turn(
                started,
                vec![
                    user("Import last year and compare the totals."),
                    in_background(server),
                    in_background(agent),
                    assistant(
                        "Both run in the background. I will tell you when they are done.",
                        false,
                    ),
                ],
            );
            finish(turn, ended.unwrap_or(now));
            add_subagent_rows(&mut script.view);
        }
        "review" => finish(script.turn(started, rare_rows()), ended.unwrap_or(now)),
        "failed" => fail(
            script.turn(started, vec![user("Go on with the pipeline cache.")]),
            ended.unwrap_or(now),
            "The provider could not be reached. Check your connection, then try again.",
            FailureClass::Network,
            None,
        ),
        "limited" => fail(
            script.turn(started, vec![user("Port the last three reports.")]),
            ended.unwrap_or(now),
            "You have reached your usage limit.",
            FailureClass::UsageLimit,
            Some(now + 2 * HOUR),
        ),
        LONG => {
            let view = &mut script.view;
            let turn = view.turns[0].id.clone();
            view.items = long_talk(&turn, before);
            view.has_older = true;
        }
        _ => {}
    }
    script.view
}

fn fail(turn: &mut Turn, at: Millis, error: &str, class: FailureClass, retry_at: Option<Millis>) {
    finish(turn, at);
    turn.status = TurnStatus::Failed;
    turn.error = Some(error.into());
    turn.failure = Some(TurnFailure { class, retry_at });
}

/// Rows of the subagent that runs in the view.
fn add_subagent_rows(view: &mut ThreadView) {
    let is_agent =
        |item: &&Item| matches!(&item.body, ItemBody::Tool(call) if call.agent.is_some());
    let Some(parent) = view.items.iter().find(is_agent).cloned() else {
        return;
    };
    let Some(turn) = &parent.turn_id else { return };
    let last = view.items.last().map_or(0, |item| item.ordinal);
    let read = ItemBody::Tool(call("Read", ToolKind::Read, "reports/2025.csv"));
    let rows = [
        read,
        assistant("The totals of March differ by 12.40.", false),
    ];
    for (n, body) in (1..).zip(rows) {
        let mut row = item(turn, last + n, parent.created_at + n * 1000, body);
        row.parent_id = Some(parent.id.clone());
        view.items.push(row);
    }
}

fn long_talk(turn: &TurnId, at: Millis) -> Vec<Item> {
    let text = "Rounding half to even keeps the sum of the parts equal to the total more often than rounding half up.";
    let talk = (1..=2000).map(|n| {
        let body = if n % 5 == 1 {
            user("And with three decimals?")
        } else {
            assistant(text, false)
        };
        item(turn, n, at + n * 60, body)
    });
    talk.collect()
}

/// For an edit: the file, with what would change in it.
pub fn change_approval(edit: &ToolCall, reason: &str) -> RequestBody {
    RequestBody::Approval {
        tool: edit.name.clone(),
        kind: edit.kind,
        title: edit.title.clone(),
        reason: Some(reason.into()),
        input: edit.input.clone(),
        changes: edit.changes.clone(),
        can_allow_session: true,
        can_allow_project: false,
    }
}

pub fn approval(title: &str, reason: &str) -> RequestBody {
    RequestBody::Approval {
        tool: "Bash".into(),
        kind: ToolKind::Command,
        title: title.into(),
        reason: Some(reason.into()),
        input: json!({ "command": title }),
        changes: Vec::new(),
        can_allow_session: true,
        can_allow_project: true,
    }
}

fn questions() -> RequestBody {
    let option = |label: &str, description: &str| QuestionOption {
        label: label.into(),
        description: description.into(),
    };
    RequestBody::Questions {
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
    }
}
