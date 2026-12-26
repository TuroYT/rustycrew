//! A thread with a crew: a workflow, subagents by themselves, and one that asks to run something.
//! `&crew=many` in the address gives the workflow 170 members, `&crew=one` leaves one subagent.

use super::data::MINUTE;
use super::views;
use rustycrew_proto::*;
use serde_json::json;

pub const THREAD: &str = "crew";
const FLOW: &str = "crew-flow";
const ASKS: &str = "crew-asks";
const REQUEST: &str = "crew-request";

fn member(
    row: &str,
    index: Option<u32>,
    title: &str,
    state: CrewState,
    began: Millis,
) -> CrewMember {
    let id = CrewId {
        row: row.into(),
        index,
    };
    let works = matches!(state, CrewState::Running | CrewState::Waiting);
    CrewMember {
        state,
        model: Some("claude-opus-5-6".into()),
        started_at: (state != CrewState::Queued).then_some(began),
        tokens: (state != CrewState::Queued).then_some(84_000),
        tool_calls: (state != CrewState::Queued).then_some(31),
        prompt: Some(format!(
            "You work on “{title}”. Read the code first, then report what you found in a few lines."
        )),
        can_stop: works,
        can_open: state != CrewState::Queued,
        ..CrewMember::new(id, title, began)
    }
}

fn did(kind: ToolKind, text: &str, at: Millis, ended_at: Option<Millis>) -> CrewAction {
    CrewAction {
        ended_at,
        ..CrewAction::new(kind, text.into(), at)
    }
}

fn working(member: CrewMember, now: Millis, line: &str) -> CrewMember {
    let past = |ago: Millis| (now - ago * MINUTE, Some(now - ago * MINUTE + 20_000));
    let (first, second) = (past(3), past(1));
    CrewMember {
        now: Some(line.into()),
        actions: vec![
            did(ToolKind::Read, "Read docs/IMPORT.md", first.0, first.1),
            did(
                ToolKind::Search,
                "Searched the code for old rates, none found",
                second.0,
                second.1,
            ),
        ],
        ..member
    }
}

fn ended(member: CrewMember, at: Millis, result: &str) -> CrewMember {
    CrewMember {
        ended_at: Some(at),
        result: Some(result.into()),
        ..member
    }
}

/// The crew, as far as the address asks for it.
pub fn crew(now: Millis) -> Crew {
    use CrewState::*;
    let ago = |minutes: Millis| now - minutes * MINUTE;
    let alone =
        |row: &str, title: &str, state, minutes| member(row, None, title, state, ago(minutes));
    if super::asks_for_value("crew", "one") {
        let one = alone("crew-a", "Check the import of old statements", Running, 6);
        return Crew {
            runs: Vec::new(),
            members: vec![working(one, now, "Comparing the totals with the bank")],
        };
    }
    let of = |index, phase, title: &str, state, minutes| CrewMember {
        phase: Some(phase),
        ..member(FLOW, Some(index), title, state, ago(minutes))
    };
    let mut members = vec![
        ended(
            of(0, 0, "rates", Done, 28),
            ago(10),
            "Daily rates of 31 currencies",
        ),
        ended(
            of(1, 0, "rounding", Done, 28),
            ago(17),
            "Totals round once, at the end",
        ),
        ended(
            of(2, 0, "history", Failed, 28),
            ago(12),
            "The archive of 2019 could not be read: the file ends in the middle.",
        ),
        CrewMember {
            attempt: 2,
            ..working(
                of(3, 1, "accounts", Running, 9),
                now,
                "Comparing each account with its statement",
            )
        },
        working(
            of(4, 1, "screens", Running, 10),
            now,
            "Looking at the report at 390 px",
        ),
        of(5, 2, "summary", Queued, 28),
        CrewMember {
            request: Some(REQUEST.into()),
            ..working(
                alone(ASKS, "Rebuild the sample data", Waiting, 8),
                now,
                "Waits",
            )
        },
        working(
            alone("crew-a", "Check the import of old statements", Running, 27),
            now,
            "Editing crates/ledger/src/import.rs",
        ),
        working(
            alone("crew-b", "Describe the new settings", Running, 19),
            now,
            "Writing docs/settings.md",
        ),
        ended(
            alone("crew-c", "Find who calls the old parser", Done, 50),
            ago(44),
            "Two places call it, both in the importer.",
        ),
        ended(
            alone("crew-d", "List the slow queries", Failed, 48),
            ago(47),
            "The database was locked by another program.",
        ),
    ];
    if super::asks_for_value("crew", "many") {
        members.extend((6..170).map(|index| {
            let title = format!("file {index}");
            let (phase, state) = match index {
                ..90 => (0, Done),
                90..100 => (1, Running),
                _ => (1, Queued),
            };
            match of(index, phase, &title, state, 20) {
                one if state == Done => ended(one, ago(12), "Nothing to change"),
                one if state == Running => working(one, now, "Reading the file"),
                one => one,
            }
        }));
        members.sort_by_key(|member| (member.id.row.clone(), member.id.index));
    }
    let phase = |index, title: &str| CrewPhase {
        index,
        title: title.into(),
    };
    Crew {
        runs: vec![CrewRun {
            about: Some("Every amount of the yearly report, in one currency".into()),
            phases: vec![phase(0, "Prepare"), phase(1, "Check"), phase(2, "Finish")],
            can_stop: true,
            ..CrewRun::new(FLOW.into(), "yearly-report", ago(28))
        }],
        members,
    }
}

/// The rows of the conversation that called them.
pub fn fill(view: &mut ThreadView, now: Millis) {
    let crew = crew(now);
    let Some(turn) = view.turns.last().map(|turn| turn.id.clone()) else {
        return;
    };
    let called = |id: &ItemId, title: &str, state: CrewState, run: bool| {
        let status = match state {
            CrewState::Done => ToolStatus::Completed,
            CrewState::Failed => ToolStatus::Failed,
            CrewState::Stopped => ToolStatus::Cancelled,
            _ => ToolStatus::Running,
        };
        let call = ToolCall {
            status,
            agent: Some(SubagentInfo {
                title: title.into(),
                run,
                ..SubagentInfo::default()
            }),
            ..ToolCall::new("Agent", ToolKind::Subagent, title)
        };
        (id.clone(), ItemBody::Tool(call))
    };
    let runs = crew
        .runs
        .iter()
        .map(|run| called(&run.row, &run.name, run.state, true));
    let alone = crew
        .members
        .iter()
        .filter(|member| member.id.index.is_none());
    let alone = alone.map(|member| called(&member.id.row, &member.title, member.state, false));
    let first = view.items.last().map_or(0, |item| item.ordinal) + 1;
    let rows: Vec<Item> = (first..)
        .zip(runs.chain(alone))
        .map(|(ordinal, (id, body))| Item {
            id,
            ..views::item(&turn, ordinal, now - 28 * MINUTE, body)
        })
        .collect();
    view.items.extend(rows);
    if crew.members.iter().any(|member| member.request.is_some()) {
        let command = "cargo run --bin seed -- --years 3";
        view.requests.push(Request {
            id: REQUEST.into(),
            thread_id: view.thread.id.clone(),
            turn_id: turn,
            item_id: None,
            created_at: now,
            body: RequestBody::Approval {
                tool: "Bash".into(),
                kind: ToolKind::Command,
                title: command.into(),
                reason: None,
                input: json!({ "command": command }),
                changes: Vec::new(),
                can_allow_session: true,
                can_allow_project: true,
            },
        });
    }
    view.crew = crew;
}

/// The member that asked goes on, or gives up what it wanted to do.
pub fn answered(view: &ThreadView, request: &RequestId) -> Option<Crew> {
    let asked = view.crew.members.iter();
    let mut member = asked
        .into_iter()
        .find(|member| member.request.as_ref() == Some(request))?
        .clone();
    member.request = None;
    member.state = CrewState::Running;
    member.now = Some("Reading what came out".into());
    Some(Crew {
        runs: Vec::new(),
        members: vec![member],
    })
}

/// What changes when a member, or a workflow with its members, is stopped.
pub fn stopped(view: &ThreadView, id: &CrewId, now: Millis) -> Option<Crew> {
    let run = view.crew.run(&id.row).filter(|_| id.index.is_none());
    let mut change = Crew {
        runs: run.cloned().into_iter().collect(),
        members: match run {
            Some(run) => view.crew.members_of(&run.row).cloned().collect(),
            None => view.crew.member(id).cloned().into_iter().collect(),
        },
    };
    change.runs.iter_mut().for_each(|run| run.stop(now));
    change
        .members
        .iter_mut()
        .for_each(|member| member.stop(now));
    (!change.is_empty()).then_some(change)
}

/// All that a member wrote and did.
pub fn work(view: &ThreadView, id: &CrewId, from: i64) -> Option<CrewWork> {
    let member = view.crew.member(id)?;
    let turn: TurnId = "crew-work".into();
    let told = |text: &str| views::assistant(text, false);
    let mut bodies = vec![told(
        "I read the importer first, then compare it with the statements.",
    )];
    bodies.extend(member.actions.iter().map(|action| {
        ItemBody::Tool(ToolCall {
            status: ToolStatus::Completed,
            ..ToolCall::new("Read", action.kind, action.text.clone())
        })
    }));
    bodies.extend(member.result.as_deref().map(told));
    let items = (1..).zip(bodies).map(|(ordinal, body)| Item {
        turn_id: None,
        parent_id: Some(id.row.clone()),
        ..views::item(&turn, ordinal, member.created_at + ordinal * MINUTE, body)
    });
    Some(CrewWork {
        prompt: member.prompt.clone(),
        items: items.filter(|item| item.ordinal >= from).collect(),
        cut: false,
        open: !member.state.is_over(),
    })
}
