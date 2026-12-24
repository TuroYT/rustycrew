//! The Agent Client Protocol driver against the fake agent. The real agents are in
//! `tests/real.rs`, behind `#[ignore]`.

mod support;

use rustycrew_agents::*;
use rustycrew_proto::*;
use std::time::{Duration, Instant};
use support::*;

const ALLOW: RequestAnswer = RequestAnswer::Allow {
    scope: AllowScope::Once,
};
const DENY: RequestAnswer = RequestAnswer::Deny { feedback: None };

fn spec(world: &World, flags: &str) -> SessionSpec {
    let mut spec = world.spec(Driver::Acp, &["acp"]);
    spec.launch
        .env
        .insert("RUSTYCREW_FAKE_ACP".to_owned(), flags.to_owned());
    spec
}

async fn started(world: &World, flags: &str) -> Client {
    Client::start(spec(world, flags)).await
}

async fn with_mode(world: &World, mode: PermissionMode) -> Client {
    let mut spec = spec(world, "");
    spec.mode = mode;
    Client::start(spec).await
}

fn configure(
    model: Option<&str>,
    effort: Option<&str>,
    mode: PermissionMode,
    plan: bool,
) -> AgentCommand {
    AgentCommand::Configure {
        model: model.map(str::to_owned),
        effort: effort.map(str::to_owned),
        mode,
        plan,
    }
}

fn native_id(client: &Client) -> String {
    let id = client.events.iter().rev().find_map(|event| match event {
        AgentEvent::SessionReady { native_id } => Some(native_id.clone()),
        _ => None,
    });
    id.expect("a conversation id")
}

fn notices(client: &Client) -> Vec<(NoticeLevel, String)> {
    let notices = client.rows.iter().filter_map(|row| match &row.body {
        ItemBody::Notice { level, text } => Some((*level, text.clone())),
        _ => None,
    });
    notices.collect()
}

fn count(client: &Client, matches: impl Fn(&AgentEvent) -> bool) -> usize {
    client.events.iter().filter(|event| matches(event)).count()
}

/// What the fake says about its settings, once the turn it was asked in has ended.
async fn status(client: &mut Client) -> String {
    client.say("status").await
}

async fn models(client: &mut Client) -> (Vec<ModelInfo>, Option<String>) {
    client
        .until(|event| match event {
            AgentEvent::Models { models, current } => Some((models.clone(), current.clone())),
            _ => None,
        })
        .await
}

#[tokio::test]
async fn greets_and_answers() {
    let world = World::new();
    let mut client = started(&world, "").await;
    let (models, current) = models(&mut client).await;
    let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["large", "small"]);
    assert_eq!(
        efforts(&models[0]),
        ["low", "medium", "high"],
        "`default` is no level"
    );
    assert_eq!(models[0].name, "Fake Large");
    assert_eq!(models[1].description.as_deref(), Some("The small model"));
    assert_eq!(current.as_deref(), Some("large"));

    assert_eq!(client.say("héllo 🦀").await, "You said: héllo 🦀");
    assert!(!native_id(&client).is_empty());
    let commands = client.events.iter().find_map(|event| match event {
        AgentEvent::Commands { commands } => Some(commands.clone()),
        _ => None,
    });
    let names: Vec<_> = commands.iter().flatten().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["compact", "review"]);
    assert_eq!(commands.unwrap()[0].argument_hint, "instructions");
    assert_eq!(
        count(&client, |event| matches!(
            event,
            AgentEvent::Commands { .. }
        )),
        1,
        "the agent sends its list twice"
    );
    let context = client.events.iter().find_map(|event| match event {
        AgentEvent::Context(usage) => Some(*usage),
        _ => None,
    });
    let context = context.expect("a context gauge");
    assert!(context.used > 20_000 && context.window == Some(200_000));
    // Nothing started by itself, and the order is the contract.
    assert_eq!(
        count(&client, |event| matches!(event, AgentEvent::TurnStarted)),
        0
    );
    let first = client.events.first().expect("events");
    assert!(
        matches!(first, AgentEvent::SessionReady { .. }),
        "{first:?}"
    );
}

#[tokio::test]
async fn the_turn_reports_its_model_and_usage_when_the_agent_does() {
    let world = World::new();
    let mut client = started(&world, "usage").await;
    client.prompt("hi").await;
    let ended = client.ended().await;
    assert_eq!(ended.model.as_deref(), Some("large"));
    let usage = ended.usage.expect("usage");
    assert_eq!(
        (usage.input, usage.cache_read),
        (60, 40),
        "cache is part of the input here"
    );
    assert!(usage.output > 0);

    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("hi").await;
    assert!(
        client.ended().await.usage.is_none(),
        "no counters, no guess"
    );
}

#[tokio::test]
async fn text_streams_into_one_row_that_ends_closed() {
    let world = World::new();
    let mut client = started(&world, "").await;
    let text = "a sentence that is cut in several pieces by the fake agent";
    client.prompt(text).await;
    client.ended().await;
    let assistant: Vec<_> = client
        .rows
        .iter()
        .filter(|row| matches!(row.body, ItemBody::Assistant { .. }))
        .collect();
    assert_eq!(assistant.len(), 1);
    assert!(
        matches!(&assistant[0].body, ItemBody::Assistant { text: shown, streaming: false } if shown == &format!("You said: {text}"))
    );
    assert!(count(&client, |event| matches!(event, AgentEvent::Append { .. })) >= 2);
}

#[tokio::test]
async fn thoughts_are_rows_of_their_own() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("edit notes.md").await;
    let (id, _) = client.request().await;
    client.respond(&id, ALLOW).await;
    client.ended().await;
    let thought = client.rows.iter().find_map(|row| match &row.body {
        ItemBody::Reasoning { text, streaming } => Some((text.clone(), *streaming)),
        _ => None,
    });
    assert_eq!(
        thought,
        Some(("I need to change notes.md.".to_owned(), false))
    );
}

#[tokio::test]
async fn settings_from_the_start_are_applied_in_order() {
    let world = World::new();
    let mut spec = spec(&world, "");
    spec.model = Some("large".to_owned());
    spec.effort = Some("high".to_owned());
    spec.plan = true;
    let mut client = Client::start(spec).await;
    assert_eq!(
        status(&mut client).await,
        "model=large effort=high mode=plan turn=1 mcp=none"
    );
    // The mode is back to build when the plan wish goes away. No wish for a value
    // means what the agent started with, so the effort is asked for again.
    client
        .send(configure(
            None,
            Some("high"),
            PermissionMode::Supervised,
            false,
        ))
        .await;
    assert_eq!(
        status(&mut client).await,
        "model=large effort=high mode=build turn=2 mcp=none"
    );
}

#[tokio::test]
async fn changing_the_model_changes_the_options_it_has() {
    let world = World::new();
    let mut spec = spec(&world, "");
    spec.model = Some("small".to_owned());
    spec.effort = Some("high".to_owned());
    let mut client = Client::start(spec).await;
    let text = status(&mut client).await;
    assert!(text.starts_with("model=small effort=default"), "{text}");
    let said = notices(&client);
    assert_eq!(
        said,
        [(
            NoticeLevel::Warning,
            "This agent does not let RustyCrew choose its reasoning effort.".to_owned()
        )]
    );
    let (listed, current) = client
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            AgentEvent::Models { models, current } => Some((models.clone(), current.clone())),
            _ => None,
        })
        .expect("models");
    assert_eq!(current.as_deref(), Some("small"));
    assert!(
        listed[1].efforts.is_empty(),
        "the model in use has no effort"
    );
    assert_eq!(
        efforts(&listed[0]),
        ["low", "medium", "high"],
        "the other keeps its own"
    );
}

#[tokio::test]
async fn settings_change_between_turns() {
    let world = World::new();
    let mut client = started(&world, "").await;
    status(&mut client).await;
    client
        .send(configure(
            Some("large"),
            Some("low"),
            PermissionMode::Supervised,
            false,
        ))
        .await;
    assert_eq!(
        status(&mut client).await,
        "model=large effort=low mode=build turn=2 mcp=none"
    );
    // `default` is the agent's word for no choice, which restores what it started with.
    client
        .send(configure(
            Some("default"),
            Some("default"),
            PermissionMode::Supervised,
            false,
        ))
        .await;
    assert_eq!(
        status(&mut client).await,
        "model=large effort=default mode=build turn=3 mcp=none"
    );
}

#[tokio::test]
async fn a_change_during_a_turn_waits_for_its_end() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("long").await;
    client
        .until(|event| matches!(event, AgentEvent::Append { .. }).then_some(()))
        .await;
    client
        .send(configure(
            Some("small"),
            None,
            PermissionMode::Supervised,
            false,
        ))
        .await;
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    let text = status(&mut client).await;
    assert!(text.starts_with("model=small"), "{text}");
}

#[tokio::test]
async fn unknown_models_are_explained_and_the_session_goes_on() {
    let world = World::new();
    let mut spec = spec(&world, "");
    spec.model = Some("huge".to_owned());
    let mut client = Client::start(spec).await;
    assert!(status(&mut client).await.starts_with("model=large"));
    let said = notices(&client);
    assert_eq!(said.len(), 1);
    assert_eq!(
        said[0].1,
        "huge is not a model this agent offers: it keeps using large."
    );
}

#[tokio::test]
async fn older_agents_set_models_and_modes_with_their_own_calls() {
    let world = World::new();
    let mut spec = spec(&world, "legacy");
    spec.model = Some("small".to_owned());
    spec.plan = true;
    let mut client = Client::start(spec).await;
    let (listed, current) = models(&mut client).await;
    assert_eq!(listed.len(), 2);
    assert_eq!(current.as_deref(), Some("large"));
    let text = status(&mut client).await;
    assert!(
        text.starts_with("model=small") && text.contains("mode=plan"),
        "{text}"
    );
    assert!(notices(&client).is_empty(), "{:?}", notices(&client));
    // Legacy agents have no effort at all.
    client
        .send(configure(
            None,
            Some("high"),
            PermissionMode::Supervised,
            false,
        ))
        .await;
    status(&mut client).await;
    assert_eq!(notices(&client).len(), 1);
}

#[tokio::test]
async fn edits_ask_first_and_show_what_they_change() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("edit hello.txt").await;
    let (id, body) = client.request().await;
    let RequestBody::Approval {
        tool,
        kind,
        title,
        can_allow_session,
        changes,
        ..
    } = body
    else {
        panic!("{body:?}");
    };
    assert_eq!(
        (tool.as_str(), kind, title.as_str()),
        ("edit", ToolKind::Edit, "Edit hello.txt")
    );
    assert!(can_allow_session);
    assert_eq!(changes.len(), 1);
    assert_eq!(
        (changes[0].path.as_str(), changes[0].kind),
        ("hello.txt", ChangeKind::Added)
    );
    assert!(
        changes[0]
            .patch
            .as_deref()
            .is_some_and(|patch| patch.contains("+# Notes"))
    );
    assert_eq!(
        world.file("hello.txt"),
        None,
        "nothing is written before the answer"
    );
    client.respond(&id, ALLOW).await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(world.file("hello.txt").is_some());
    let tools = client.tools();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].status, ToolStatus::Completed);
    assert_eq!(tools[0].changes[0].path, "hello.txt");
    assert!(tools[0].ended_at.is_some());
}

#[tokio::test]
async fn a_refused_edit_is_cancelled_not_failed() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("edit hello.txt").await;
    let (id, _) = client.request().await;
    client
        .respond(
            &id,
            RequestAnswer::Deny {
                feedback: Some("no".into()),
            },
        )
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert_eq!(world.file("hello.txt"), None);
    assert_eq!(client.tools()[0].status, ToolStatus::Cancelled);
    assert!(client.answers(0).contains("I left hello.txt alone"));
}

#[tokio::test]
async fn commands_report_output_and_exit_code() {
    let world = World::new();
    let mut client = with_mode(&world, PermissionMode::FullAccess).await;
    client.prompt("run `echo hi; exit 3`").await;
    let ended = client.ended().await;
    assert_eq!(
        ended.status,
        TurnStatus::Completed,
        "a failed command is not a failed turn"
    );
    let tools = client.tools();
    assert_eq!(tools[0].kind, ToolKind::Command);
    assert_eq!(tools[0].title, "echo hi; exit 3");
    assert_eq!(
        (tools[0].status, tools[0].exit_code),
        (ToolStatus::Failed, Some(3))
    );
    assert!(tools[0].output.contains("hi"), "{:?}", tools[0].output);
}

#[tokio::test]
async fn output_that_grows_is_appended() {
    let world = World::new();
    let mut client = with_mode(&world, PermissionMode::FullAccess).await;
    client.prompt("run").await;
    client.ended().await;
    let tool = client.tools()[0].clone();
    assert!(tool.output.contains("step 1 of 3") && tool.output.contains("step 3 of 3"));
    assert_eq!(tool.exit_code, Some(0));
    let appended = client
        .events
        .iter()
        .filter(|event| matches!(event, AgentEvent::Append { key, .. } if key.starts_with("tool:")))
        .count();
    assert!(appended >= 1, "the output arrived in pieces");
}

#[tokio::test]
async fn modes_decide_what_asks() {
    let world = World::new();
    let mut client = with_mode(&world, PermissionMode::AcceptEdits).await;
    client.prompt("edit a.txt").await;
    assert_eq!(
        client.ended().await.status,
        TurnStatus::Completed,
        "edits inside the folder go through"
    );
    assert!(world.file("a.txt").is_some());
    client.prompt("run `echo x`").await;
    let (id, body) = client.request().await;
    assert!(matches!(
        body,
        RequestBody::Approval {
            kind: ToolKind::Command,
            ..
        }
    ));
    client.respond(&id, ALLOW).await;
    client.ended().await;

    // A new mode applies at once, without a new process.
    client
        .send(configure(None, None, PermissionMode::FullAccess, false))
        .await;
    client.prompt("run `echo y`").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert_eq!(
        count(&client, |event| matches!(event, AgentEvent::Request { .. })),
        1
    );

    client
        .send(configure(None, None, PermissionMode::Supervised, false))
        .await;
    client.prompt("edit a.txt").await;
    let (id, _) = client.request().await;
    client.respond(&id, ALLOW).await;
    client.ended().await;
}

#[tokio::test]
async fn auto_asks_like_supervised() {
    let world = World::new();
    let mut client = with_mode(&world, PermissionMode::Auto).await;
    client.prompt("edit a.txt").await;
    let (id, _) = client.request().await;
    client.respond(&id, DENY).await;
    client.ended().await;
    assert!(
        !capabilities(Driver::Acp)
            .modes
            .contains(&PermissionMode::Auto)
    );
}

#[tokio::test]
async fn options_are_chosen_by_kind_whatever_their_names_say() {
    let world = World::new();
    // The fake names its allow option "Reject" and its reject option "Allow".
    let mut client = started(&world, "swap-labels").await;
    client.prompt("edit a.txt").await;
    let (id, _) = client.request().await;
    client.respond(&id, ALLOW).await;
    client.ended().await;
    assert!(world.file("a.txt").is_some(), "allowed by kind");

    client.prompt("edit b.txt").await;
    let (id, _) = client.request().await;
    client.respond(&id, DENY).await;
    client.ended().await;
    assert!(world.file("b.txt").is_none(), "refused by kind");

    let mut accepting = with_env_mode(&world, "swap-labels", PermissionMode::AcceptEdits).await;
    accepting.prompt("edit c.txt").await;
    assert_eq!(accepting.ended().await.status, TurnStatus::Completed);
    assert!(world.file("c.txt").is_some(), "auto-approved by kind");
    let mut full = with_env_mode(&world, "swap-labels", PermissionMode::FullAccess).await;
    full.prompt("edit d.txt").await;
    assert_eq!(full.ended().await.status, TurnStatus::Completed);
    assert!(world.file("d.txt").is_some());
}

async fn with_env_mode(world: &World, flags: &str, mode: PermissionMode) -> Client {
    let mut spec = spec(world, flags);
    spec.mode = mode;
    Client::start(spec).await
}

#[tokio::test]
async fn a_missing_option_never_approves_by_accident() {
    let world = World::new();
    // Nothing to remember: asking for "for the session" falls back to one time.
    let mut client = started(&world, "once-only").await;
    client.prompt("edit a.txt").await;
    let (id, body) = client.request().await;
    assert!(matches!(
        body,
        RequestBody::Approval {
            can_allow_session: false,
            ..
        }
    ));
    client
        .respond(
            &id,
            RequestAnswer::Allow {
                scope: AllowScope::Session,
            },
        )
        .await;
    client.ended().await;
    assert!(world.file("a.txt").is_some());

    // Nothing to refuse with: the request is cancelled, which is a refusal.
    let mut client = started(&world, "no-reject").await;
    client.prompt("edit b.txt").await;
    let (id, _) = client.request().await;
    client.respond(&id, DENY).await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(world.file("b.txt").is_none());
    // And AcceptEdits cannot approve what has no one-time option to pick.
    let mut client =
        with_env_mode(&world, "no-reject,once-only", PermissionMode::AcceptEdits).await;
    client.prompt("edit c.txt").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(world.file("c.txt").is_some());
}

#[tokio::test]
async fn a_plan_is_approved_by_a_person_in_every_mode() {
    let world = World::new();
    let mut spec = spec(&world, "");
    spec.plan = true;
    spec.mode = PermissionMode::FullAccess;
    let mut client = Client::start(spec).await;
    client.prompt("edit planned.txt").await;
    let (id, body) = client.request().await;
    let RequestBody::Plan { markdown } = body else {
        panic!("{body:?}");
    };
    assert!(markdown.starts_with("1. "), "{markdown}");
    let todo = client.rows.iter().find_map(|row| match &row.body {
        ItemBody::Todo { steps } => Some(steps.len()),
        _ => None,
    });
    assert!(
        todo.is_some_and(|steps| steps > 0),
        "the plan is also a task list"
    );
    client
        .respond(
            &id,
            RequestAnswer::ApprovePlan {
                mode: PermissionMode::FullAccess,
            },
        )
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(
        world.file("planned.txt").is_some(),
        "work began once the agent left planning"
    );
    // Leaving the planning mode was the agent's doing: the mode is build now.
    client
        .send(configure(None, None, PermissionMode::FullAccess, false))
        .await;
    assert!(status(&mut client).await.contains("mode=build"));
}

#[tokio::test]
async fn a_rejected_plan_changes_nothing() {
    let world = World::new();
    let mut spec = spec(&world, "");
    spec.plan = true;
    let mut client = Client::start(spec).await;
    client.prompt("edit planned.txt").await;
    let (id, _) = client.request().await;
    client
        .respond(
            &id,
            RequestAnswer::RejectPlan {
                feedback: "smaller".into(),
            },
        )
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert_eq!(world.file("planned.txt"), None);
    assert!(status(&mut client).await.contains("mode=plan"));
}

#[tokio::test]
async fn task_lists_are_one_row_updated_in_place() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("todo").await;
    client.ended().await;
    let rows: Vec<_> = client
        .rows
        .iter()
        .filter(|row| matches!(row.body, ItemBody::Todo { .. }))
        .collect();
    assert_eq!(rows.len(), 1);
    let ItemBody::Todo { steps } = &rows[0].body else {
        unreachable!()
    };
    assert!(steps.iter().all(|step| step.status == StepStatus::Done));
    let updates = count(&client, |event| {
        matches!(
            event,
            AgentEvent::Item {
                body: ItemBody::Todo { .. },
                ..
            }
        )
    });
    assert_eq!(updates, 4);
}

#[tokio::test]
async fn subagent_work_is_a_tool_row() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("subagent").await;
    client.ended().await;
    let titles: Vec<_> = client
        .tools()
        .iter()
        .map(|call| call.title.clone())
        .collect();
    assert_eq!(
        titles.first().map(String::as_str),
        Some("Explore the project")
    );
    assert!(
        client
            .tools()
            .iter()
            .all(|call| call.status == ToolStatus::Completed)
    );
}

#[tokio::test]
async fn stopping_text_ends_the_turn_as_interrupted() {
    for flags in ["", "error-on-cancel"] {
        let world = World::new();
        let mut client = started(&world, flags).await;
        client.prompt("long").await;
        client
            .until(|event| matches!(event, AgentEvent::Append { .. }).then_some(()))
            .await;
        client.send(AgentCommand::Interrupt).await;
        let ended = client.ended().await;
        assert_eq!(
            (ended.status, ended.error),
            (TurnStatus::Interrupted, None),
            "{flags}"
        );
        // The row is closed, and the session serves the next prompt.
        assert!(client.rows.iter().all(|row| !matches!(
            row.body,
            ItemBody::Assistant {
                streaming: true,
                ..
            }
        )));
        assert_eq!(client.say("again").await, "You said: again");
    }
}

#[tokio::test]
async fn stopping_a_command_and_a_pending_approval() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("run `sleep 30`").await;
    let (id, _) = client.request().await;
    client.send(AgentCommand::Interrupt).await;
    // The agent is told the request is off, and so is everyone else.
    let cancelled = client
        .until(|event| match event {
            AgentEvent::RequestCancelled { id } => Some(id.clone()),
            _ => None,
        })
        .await;
    assert_eq!(cancelled, id);
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    assert_eq!(client.tools()[0].status, ToolStatus::Cancelled);
    // A late answer to a request that is gone is ignored.
    client.respond(&id, ALLOW).await;
    assert_eq!(client.say("again").await, "You said: again");

    let mut client = with_mode(&world, PermissionMode::FullAccess).await;
    client.prompt("run `sleep 30`").await;
    client
        .until(|event| {
            matches!(
                event,
                AgentEvent::Item {
                    body: ItemBody::Tool(_),
                    ..
                }
            )
            .then_some(())
        })
        .await;
    let started = Instant::now();
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(
        client.tools()[0].status,
        ToolStatus::Cancelled,
        "failed because it was stopped"
    );
}

#[tokio::test]
async fn an_interrupt_before_the_prompt_started_still_ends_it() {
    let world = World::new();
    let client = started(&world, "").await;
    // Both arrive before the agent has opened its session.
    client.prompt("first").await;
    client.send(AgentCommand::Interrupt).await;
    let mut client = client;
    let ended = client.ended().await;
    assert_eq!((ended.status, ended.error), (TurnStatus::Interrupted, None));
    assert_eq!(client.say("second").await, "You said: second");
}

#[tokio::test]
async fn prompts_sent_during_a_turn_run_one_after_the_other() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("one").await;
    client.prompt("two").await;
    client.prompt("history").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert_eq!(
        client.answers(0),
        "You said: one\nYou said: two\nPrompts so far:\n\n1. one\n2. two\n3. history\n"
    );
}

#[tokio::test]
async fn a_prompt_that_never_returns_can_be_stopped_and_its_retries_show() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("stall").await;
    let first = retry_notice(&mut client, 1).await;
    assert!(
        first.contains("ECONNREFUSED") && first.contains("attempt 1"),
        "{first}"
    );
    let later = retry_notice(&mut client, 3).await;
    assert!(later.contains("attempt 3"), "{later}");
    let rows = client
        .rows
        .iter()
        .filter(|row| row.key.starts_with("retry:"))
        .count();
    assert_eq!(rows, 1, "one row, changed in place");
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    let last = notices(&client).pop().expect("a notice");
    assert_eq!(last.0, NoticeLevel::Warning);
    assert!(
        last.1.contains("The turn stopped during attempt"),
        "{}",
        last.1
    );
    assert_eq!(
        client.say("hello").await,
        "You said: hello",
        "the session survives"
    );
}

/// Waits for the retry row to say that attempt.
async fn retry_notice(client: &mut Client, attempt: u32) -> String {
    let wanted = format!("attempt {attempt}");
    client
        .until(|event| match event {
            AgentEvent::Item {
                key,
                body: ItemBody::Notice { text, .. },
                ..
            } if key.starts_with("retry:") && text.contains(&wanted) => Some(text.clone()),
            _ => None,
        })
        .await
}

#[tokio::test]
async fn a_retry_that_works_says_so() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("retry").await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Completed);
    let retries: Vec<_> = notices(&client);
    assert_eq!(retries.len(), 1);
    assert_eq!(retries[0].0, NoticeLevel::Info);
    assert!(
        retries[0].1.contains("went through on attempt 3"),
        "{}",
        retries[0].1
    );
}

#[tokio::test]
async fn an_agent_that_ignores_the_stop_is_ended_after_a_grace_period() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("hang").await;
    // The agent says nothing at all: there is no event to wait for.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let started = Instant::now();
    client.send(AgentCommand::Interrupt).await;
    let ended = client.ended().await;
    // The stop was asked for, so it is not a failure.
    assert_eq!((ended.status, ended.error), (TurnStatus::Interrupted, None));
    let error = client.exited().await.expect("the process was ended");
    assert!(error.contains("did not stop when asked"), "{error}");
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );
    let kinds: Vec<_> = client.events.iter().rev().take(2).collect();
    assert!(
        matches!(kinds[0], AgentEvent::Exited { .. })
            && matches!(kinds[1], AgentEvent::TurnEnded { .. })
    );
}

#[tokio::test]
async fn a_recorded_opencode_that_never_answers_can_still_be_stopped() {
    let world = World::new();
    let recording =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode-retry.log");
    let mut spec = world.spec(
        Driver::Acp,
        &["acp", "--replay", &recording.to_string_lossy()],
    );
    spec.launch.command = fake_agent().to_string_lossy().into_owned();
    let mut client = Client::start(spec).await;
    let (listed, current) = models(&mut client).await;
    assert_eq!(listed.len(), 3);
    assert_eq!(current.as_deref(), Some("local/first"));
    assert_eq!(efforts(&listed[0]), ["low", "medium", "high"]);
    client.prompt("hello").await;
    let said = retry_notice(&mut client, 2).await;
    assert!(said.contains("ECONNREFUSED"), "{said}");
    retry_notice(&mut client, 3).await;
    let commands = count(&client, |event| {
        matches!(event, AgentEvent::Commands { .. })
    });
    assert_eq!(commands, 1, "the same list again and again is told once");
    assert_eq!(
        client
            .rows
            .iter()
            .filter(|row| row.key.starts_with("retry:"))
            .count(),
        1
    );
    // Nothing the agent says counts as the start of an answer.
    assert!(
        client
            .rows
            .iter()
            .all(|row| matches!(row.body, ItemBody::Notice { .. }))
    );
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    let error = client.exited().await.expect("ended for not stopping");
    assert!(
        error.contains("OpenCode did not stop when asked"),
        "{error}"
    );
}

async fn reopened(world: &World, flags: &str, resume: &str, fork: bool) -> Client {
    let mut spec = spec(world, flags);
    spec.resume = Some(resume.to_owned());
    spec.fork = fork;
    Client::start(spec).await
}

/// Opens a conversation, says something in it, closes it, and returns its id.
async fn earlier_conversation(world: &World, flags: &str) -> String {
    let mut client = started(world, flags).await;
    client.say("remember this").await;
    client.send(AgentCommand::Shutdown).await;
    assert_eq!(client.exited().await, None);
    native_id(&client)
}

#[tokio::test]
async fn conversations_resume_without_replaying_their_history() {
    for flags in ["", "no-resume"] {
        let world = World::new();
        let id = earlier_conversation(&world, flags).await;
        let mut client = reopened(&world, flags, &id, false).await;
        assert_eq!(
            client.say("history").await,
            "Prompts so far:\n\n1. remember this\n2. history\n",
            "{flags}"
        );
        assert_eq!(native_id(&client), id, "{flags}");
        let replayed = client.rows.iter().filter(|row| match &row.body {
            ItemBody::Assistant { text, .. } | ItemBody::Reasoning { text, .. } => {
                text.starts_with("Earlier")
            }
            ItemBody::Tool(call) => call.title == "Earlier tool",
            ItemBody::Todo { .. } | ItemBody::User { .. } => true,
            _ => false,
        });
        assert_eq!(replayed.count(), 0, "{flags}: the replay is not news");
        assert!(notices(&client).is_empty(), "{flags}");
        // The replay did not take the place of the first prompt either.
        assert_eq!(client.tools().len(), 0, "{flags}");
    }
}

#[tokio::test]
async fn conversations_that_cannot_be_reopened_start_again_and_say_so() {
    let world = World::new();
    let id = earlier_conversation(&world, "").await;
    let mut client = reopened(&world, "no-load", &id, false).await;
    assert_eq!(
        client.say("history").await,
        "Prompts so far:\n\n1. history\n"
    );
    assert_ne!(native_id(&client), id);
    let said = notices(&client);
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].0, NoticeLevel::Warning);
    assert!(
        said[0].1.contains("cannot reopen earlier conversations"),
        "{}",
        said[0].1
    );

    // One that is gone: the agent says so, and the thread goes on.
    let mut client = reopened(&world, "", "no-such-session", false).await;
    assert_eq!(
        client.say("history").await,
        "Prompts so far:\n\n1. history\n"
    );
    let said = notices(&client);
    assert!(
        said[0]
            .1
            .contains("could not reopen the earlier conversation"),
        "{}",
        said[0].1
    );
    assert!(said[0].1.contains("Session not found"), "{}", said[0].1);
}

#[tokio::test]
async fn a_fork_never_continues_the_original() {
    let world = World::new();
    let id = earlier_conversation(&world, "").await;
    let mut client = reopened(&world, "", &id, true).await;
    assert_eq!(
        client.say("history").await,
        "Prompts so far:\n\n1. history\n"
    );
    assert_ne!(native_id(&client), id);
    assert!(
        notices(&client)[0].1.contains("cannot branch"),
        "{:?}",
        notices(&client)
    );
    assert!(!capabilities(Driver::Acp).fork);
    // The original is as it was.
    let mut again = reopened(&world, "", &id, false).await;
    assert!(again.say("history").await.contains("1. remember this"));
}

fn image(bytes: &[u8]) -> PromptImage {
    PromptImage {
        mime: "image/png".to_owned(),
        data: bytes.to_vec(),
    }
}

#[tokio::test]
async fn images_travel_in_the_prompt_when_the_agent_takes_them() {
    let world = World::new();
    let mut client = started(&world, "").await;
    let before = client.rows.len();
    let prompt = Prompt {
        text: "look".to_owned(),
        images: vec![image(&[1, 2, 3, 4, 5, 6])],
    };
    client.send(AgentCommand::Prompt(prompt)).await;
    client.ended().await;
    assert_eq!(
        client.answers(before),
        "You said: look\n[image image/png 8 chars]"
    );
    // Only an image: no empty text block in front of it.
    let before = client.rows.len();
    client
        .send(AgentCommand::Prompt(Prompt {
            text: String::new(),
            images: vec![image(&[1, 2, 3])],
        }))
        .await;
    client.ended().await;
    assert_eq!(
        client.answers(before),
        "You said: [image image/png 4 chars]"
    );
    // Nothing at all still reaches the agent as an empty message.
    assert_eq!(client.say("").await, "You said: ");
}

#[tokio::test]
async fn images_are_left_out_for_agents_that_cannot_see_and_the_user_is_told() {
    let world = World::new();
    let mut client = started(&world, "no-image").await;
    let prompt = Prompt {
        text: "look".to_owned(),
        images: vec![image(&[1]), image(&[2])],
    };
    client.send(AgentCommand::Prompt(prompt)).await;
    client.ended().await;
    assert_eq!(client.answers(0), "You said: look");
    assert_eq!(
        notices(&client)[0].1,
        "Fake agent does not take images, so 2 images were left out."
    );
    client
        .send(AgentCommand::Prompt(Prompt {
            text: "again".to_owned(),
            images: vec![image(&[1])],
        }))
        .await;
    client.ended().await;
    assert_eq!(
        notices(&client)[1].1,
        "Fake agent does not take images, so 1 image was left out."
    );
}

fn endpoint() -> McpEndpoint {
    McpEndpoint {
        url: "http://127.0.0.1:9/mcp".to_owned(),
        bearer: "tok-123".to_owned(),
    }
}

#[tokio::test]
async fn the_mcp_server_is_offered_over_http_with_its_token() {
    let world = World::new();
    let mut spec = spec(&world, "");
    spec.mcp = Some(endpoint());
    let mut client = Client::start(spec).await;
    let text = status(&mut client).await;
    assert!(
        text.ends_with("mcp=rustycrew http http://127.0.0.1:9/mcp [Authorization: Bearer tok-123]"),
        "{text}"
    );
    assert!(notices(&client).is_empty());
    assert!(capabilities(Driver::Acp).mcp);
}

#[tokio::test]
async fn the_mcp_server_is_not_offered_to_agents_without_http() {
    let world = World::new();
    let mut spec = spec(&world, "no-http");
    spec.mcp = Some(endpoint());
    let mut client = Client::start(spec).await;
    assert!(status(&mut client).await.ends_with("mcp=none"));
    let said = notices(&client);
    assert_eq!(said.len(), 1);
    assert!(
        said[0].1.contains("does not take MCP servers over HTTP"),
        "{}",
        said[0].1
    );
    assert!(!said[0].1.contains("tok-123"));
}

#[tokio::test]
async fn signed_out_agents_say_how_to_sign_in() {
    let world = World::new();
    let mut client = started(&world, "auth").await;
    client.prompt("hello").await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Failed);
    let error = ended.error.expect("a hint");
    assert!(error.contains("Sign in to use the fake agent"), "{error}");
    assert!(
        error.contains(
            "Log in with the fake agent (Run `rustycrew-fake-agent login` in the terminal)"
        ),
        "{error}"
    );
    assert_eq!(client.exited().await, Some(error));
}

#[tokio::test]
async fn signing_out_during_a_session_fails_the_turn_not_the_session() {
    let world = World::new();
    let mut client = started(&world, "auth-prompt").await;
    for _ in 0..2 {
        client.prompt("hello").await;
        let ended = client.ended().await;
        assert_eq!(ended.status, TurnStatus::Failed);
        assert!(
            ended
                .error
                .is_some_and(|error| error.contains("Log in with the fake agent"))
        );
    }
    client.send(AgentCommand::Shutdown).await;
    assert_eq!(client.exited().await, None);
}

#[tokio::test]
async fn other_versions_of_the_protocol_are_refused_in_words() {
    let world = World::new();
    let mut client = started(&world, "bad-version").await;
    let error = client.exited().await.expect("an error");
    assert!(
        error.contains("version 2") && error.contains("speaks version 1"),
        "{error}"
    );
}

#[tokio::test]
async fn an_agent_that_is_not_there_is_not_found() {
    let world = World::new();
    let mut spec = spec(&world, "");
    spec.launch.command = "/nonexistent/rustycrew-agent".to_owned();
    let Err(error) = start(spec).await else {
        panic!("started");
    };
    assert!(matches!(error, AgentError::NotFound(_)), "{error}");
    let mut spec = world.spec(Driver::Acp, &[]);
    spec.cwd = world.project.path().join("missing");
    assert!(
        matches!(start(spec).await, Err(AgentError::Protocol(text)) if text.contains("does not exist"))
    );
}

#[tokio::test]
async fn an_agent_that_is_no_acp_agent_fails_with_what_it_printed() {
    let world = World::new();
    let mut spec = spec(&world, "");
    // The fake's help text goes to stderr and it exits: not the protocol.
    spec.launch.args = vec!["--no-such-thing".to_owned()];
    let mut client = Client::start(spec).await;
    let error = client.exited().await.expect("an error");
    assert!(error.contains("usage"), "stderr is shown: {error}");
}

#[tokio::test]
async fn failures_are_errors_and_the_session_goes_on() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("fail").await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Failed);
    let error = ended.error.expect("an error");
    assert!(
        error.contains("The fake agent was asked to fail"),
        "{error}"
    );
    assert!(client.rows.iter().all(|row| !matches!(
        row.body,
        ItemBody::Assistant {
            streaming: true,
            ..
        }
    )));
    assert_eq!(client.answers(0), "This will not go well.");
    assert_eq!(client.say("hello").await, "You said: hello");
}

#[tokio::test]
async fn a_crash_ends_the_turn_before_the_session() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("crash").await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Failed);
    let error = ended.error.expect("an error");
    assert!(error.contains("ended unexpectedly"), "{error}");
    assert!(client.rows.iter().all(|row| !matches!(
        row.body,
        ItemBody::Assistant {
            streaming: true,
            ..
        }
    )));
    assert_eq!(client.exited().await, Some(error));
}

#[tokio::test]
async fn shutting_down_ends_the_process_without_an_error() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.say("hello").await;
    client.send(AgentCommand::Shutdown).await;
    assert_eq!(client.exited().await, None);
    // Agents that cannot close a session are told to stop and left to end on their own.
    let mut idle = started(&world, "").await;
    idle.send(AgentCommand::Shutdown).await;
    assert_eq!(idle.exited().await, None);
}

#[tokio::test]
async fn shutting_down_during_a_turn_interrupts_it() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.prompt("long").await;
    client
        .until(|event| matches!(event, AgentEvent::Append { .. }).then_some(()))
        .await;
    client.send(AgentCommand::Shutdown).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    assert_eq!(client.exited().await, None);
}

/// Processes that run with this fake data folder, found through their environment.
fn running_with(home: &std::path::Path) -> usize {
    let needle = format!("RUSTYCREW_FAKE_HOME={}", home.display());
    let found = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let environment = std::fs::read(entry.path().join("environ")).unwrap_or_default();
            environment
                .split(|byte| *byte == 0)
                .any(|var| var == needle.as_bytes())
        });
    found.count()
}

#[tokio::test]
async fn dropping_the_session_ends_the_process() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.say("hello").await;
    assert_eq!(running_with(world.home.path()), 1);
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(10);
    while running_with(world.home.path()) > 0 {
        assert!(Instant::now() < deadline, "the agent is still running");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn many_sessions_do_not_disturb_each_other() {
    let world = std::sync::Arc::new(World::new());
    let tasks: Vec<_> = (0..8)
        .map(|n| {
            let world = world.clone();
            tokio::spawn(async move {
                let mut client = started(&world, "").await;
                for round in 0..3 {
                    let text = format!("session {n} round {round} é");
                    assert_eq!(client.say(&text).await, format!("You said: {text}"));
                }
                client.send(AgentCommand::Shutdown).await;
                client.exited().await
            })
        })
        .collect();
    for task in tasks {
        assert_eq!(task.await.expect("no panic"), None);
    }
}

#[tokio::test]
async fn an_unknown_answer_changes_nothing() {
    let world = World::new();
    let mut client = started(&world, "").await;
    client.respond("ask:99", ALLOW).await;
    client.respond("", DENY).await;
    assert_eq!(client.say("hello").await, "You said: hello");
}
