//! The Claude Code driver against the fake agent, and once against the real one.

mod support;

use rustycrew_agents::*;
use rustycrew_proto::*;
use std::time::Duration;
use support::*;

fn spec(world: &World) -> SessionSpec {
    world.spec(Driver::Claude, &[])
}

async fn started(world: &World) -> Client {
    Client::start(spec(world)).await
}

#[tokio::test]
async fn greets_and_answers() {
    let world = World::new();
    let mut client = started(&world).await;
    let current = client
        .until(|event| match event {
            AgentEvent::Models { models, current } => Some((models.len(), current.clone())),
            _ => None,
        })
        .await;
    assert_eq!(current, (3, Some("claude-fake-large".to_owned())));

    assert_eq!(client.say("héllo 🦀").await, "You said: héllo 🦀");
    assert!(!native_id(&client).is_empty());
    let appended = |event: &&AgentEvent| matches!(event, AgentEvent::Append { .. });
    assert!(client.events.iter().filter(appended).count() >= 1);
    let AgentEvent::Commands { commands } = client
        .events
        .iter()
        .rfind(|event| matches!(event, AgentEvent::Commands { .. }))
        .unwrap()
    else {
        unreachable!()
    };
    assert!(commands.iter().all(|command| command.name != "doctor"));
    assert!(
        client
            .events
            .iter()
            .any(|event| { matches!(event, AgentEvent::Limits { limits } if limits.len() == 2) })
    );
    client
        .until(|event| matches!(event, AgentEvent::Context(_)).then_some(()))
        .await;
}

#[tokio::test]
async fn servers_and_skills_of_the_settings_reach_claude_code() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.tools = tooling();
    let mut client = Client::start(spec).await;
    let status = client.say("status").await;
    assert!(
        status
            .ends_with(" docs=[npx -y a b] web=[https://x/?k=s3cret] without=old skill-off=review"),
        "{status}"
    );
}

#[tokio::test]
async fn a_new_process_gets_the_servers_again() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.launch
        .env
        .insert("RUSTYCREW_FAKE_OLD".into(), "1".into());
    spec.tools = tooling();
    let Reach::Program { args, .. } = &mut spec.tools.servers[0].how else {
        unreachable!()
    };
    args[1] = "${HOME} $${A:-b}".into();
    spec.tools.warnings = vec!["Careful.".into()];
    let mut client = Client::start(spec).await;
    for effort in ["low", "high"] {
        let mode = PermissionMode::Supervised;
        client.send(configure(None, Some(effort), mode)).await;
        let status = client.say("status").await;
        assert!(status.contains(&format!("effort={effort}")), "{status}");
        assert!(
            status.ends_with(" docs=[npx -y ${HOME} $${A:-b}] web=[https://x/?k=s3cret] without=old skill-off=review"),
            "{status}"
        );
    }
    let warned = (NoticeLevel::Warning, "Careful.".to_owned());
    assert_eq!(notices(&client), [warned]);
}

#[tokio::test]
async fn usage_is_per_turn() {
    let world = World::new();
    let mut spec = spec(&world);
    // Without this, only running totals are reported.
    spec.launch
        .env
        .insert("RUSTYCREW_FAKE_OLD".into(), "1".into());
    let mut client = Client::start(spec).await;
    let mut costs = Vec::new();
    for _ in 0..3 {
        client.prompt("same words").await;
        let ended = client.ended().await;
        assert_eq!(ended.model.as_deref(), Some("claude-fake-large"));
        costs.push(ended.usage.unwrap().cost_usd.unwrap());
    }
    assert!(costs[0] > 0.0);
    assert!((costs[0] - costs[2]).abs() < 1e-9, "{costs:?}");
}

#[tokio::test]
async fn edit_is_approved_then_done() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("edit é.md").await;
    let (id, body) = client.request().await;
    let RequestBody::Approval {
        tool,
        kind,
        title,
        changes,
        can_allow_session,
        ..
    } = body
    else {
        panic!("{body:?}");
    };
    assert_eq!((tool.as_str(), kind), ("Write", ToolKind::Edit));
    // Claude Code proposes a mode for the whole conversation, which is the user's to choose.
    assert_eq!((title.as_str(), can_allow_session), ("é.md", false));
    assert!(changes[0].patch.as_ref().unwrap().contains("+# Notes"));
    assert!(world.file("é.md").is_none(), "not before the answer");

    client
        .respond(
            &id,
            RequestAnswer::Allow {
                scope: AllowScope::Session,
            },
        )
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(world.file("é.md").is_some());
    let first = client.tools()[0];
    assert_eq!(first.status, ToolStatus::Completed);
    assert_eq!(first.changes[0].kind, ChangeKind::Added);

    // The answer said the session: the second edit asks all the same.
    client.prompt("edit é.md").await;
    let (id, _) = client.request().await;
    let scope = AllowScope::Once;
    client.respond(&id, RequestAnswer::Allow { scope }).await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    let second = client.tools()[1];
    assert_eq!(
        (second.name.as_str(), second.title.as_str()),
        ("Edit", "é.md")
    );
    let patch = second.changes[0].patch.as_ref().unwrap();
    assert!(patch.contains("@@ -1,3 +1,4 @@"), "{patch}");
    assert!(patch.ends_with("+Line 4 added.\n"), "{patch}");
}

#[tokio::test]
async fn denied_edit_changes_nothing() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("edit").await;
    let (id, _) = client.request().await;
    let feedback = Some("not today".to_owned());
    client.respond(&id, RequestAnswer::Deny { feedback }).await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert_eq!(client.tools()[0].status, ToolStatus::Cancelled);
    assert!(client.answers(0).contains("not today"));
    assert!(world.file("notes.md").is_none());
}

#[tokio::test]
async fn commands_report_output_and_exit_code() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.mode = PermissionMode::FullAccess;
    let mut client = Client::start(spec).await;
    client.say("run").await;
    client.say("run `echo é; exit 3`").await;
    client.say("run `true`").await;
    let calls = client.tools();
    assert_eq!(calls[0].output, "step 1 of 3\nstep 2 of 3\nstep 3 of 3");
    assert_eq!(calls[0].exit_code, Some(0));
    assert_eq!(calls[1].status, ToolStatus::Failed);
    assert_eq!(
        (calls[1].exit_code, calls[1].output.as_str()),
        (Some(3), "é\n")
    );
    assert_eq!(
        (calls[2].exit_code, calls[2].output.as_str()),
        (Some(0), "")
    );
    assert!(calls.iter().all(|call| call.ended_at.is_some()));
}

#[tokio::test]
async fn questions_are_answered_or_dismissed() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("ask").await;
    let (id, body) = client.request().await;
    let RequestBody::Questions { questions } = body else {
        panic!("{body:?}");
    };
    assert_eq!(questions.len(), 2);
    assert!(!questions[0].multiple && questions[1].multiple);
    let answers = [
        (questions[0].id.clone(), vec!["SQLite".to_owned()]),
        (
            questions[1].id.clone(),
            vec!["Lints".to_owned(), "Tests".to_owned()],
        ),
    ]
    .into();
    client
        .respond(&id, RequestAnswer::Answers { answers })
        .await;
    client.ended().await;
    let text = client.answers(0);
    assert!(text.contains("Database: SQLite"), "{text}");
    assert!(text.contains("Checks: Lints, Tests"), "{text}");

    let before = client.rows.len();
    client.prompt("ask").await;
    let (id, _) = client.request().await;
    let feedback = None;
    client.respond(&id, RequestAnswer::Deny { feedback }).await;
    client.ended().await;
    assert!(client.answers(before).contains("did not answer"));
}

#[tokio::test]
async fn an_approved_plan_changes_the_mode() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.plan = true;
    let mut client = Client::start(spec).await;
    client.prompt("plan").await;
    let (id, body) = client.request().await;
    let RequestBody::Plan { markdown } = body else {
        panic!("{body:?}");
    };
    assert!(markdown.starts_with("# Add notes"));
    let shown = client.rows.last().unwrap();
    assert_eq!(shown.body, ItemBody::Plan { markdown });

    let feedback = "shorter".to_owned();
    client
        .respond(&id, RequestAnswer::RejectPlan { feedback })
        .await;
    client.ended().await;
    assert!(client.answers(0).contains("shorter"));
    assert!(world.file("notes.md").is_none());

    client.prompt("plan").await;
    let (id, _) = client.request().await;
    let mode = PermissionMode::AcceptEdits;
    client
        .respond(&id, RequestAnswer::ApprovePlan { mode })
        .await;
    // The edit that follows would ask again in any stricter mode.
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(world.file("notes.md").is_some());
    assert!(client.say("status").await.contains("mode=acceptEdits"));
}

#[tokio::test]
async fn plan_mode_asks_even_when_a_rule_of_the_user_allows_the_command() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.plan = true;
    spec.mode = PermissionMode::FullAccess;
    spec.launch
        .env
        .insert("RUSTYCREW_FAKE_ALLOWED".into(), "1".into());
    let mut client = Client::start(spec).await;
    client.prompt("run `touch made.txt`").await;
    let (id, body) = client.request().await;
    let RequestBody::Approval { title, .. } = body else {
        panic!("{body:?}");
    };
    assert_eq!(title, "touch made.txt");
    client
        .respond(&id, RequestAnswer::Deny { feedback: None })
        .await;
    client.ended().await;
    assert!(world.file("made.txt").is_none());

    // What only looks goes on without a question.
    assert!(client.say("run `echo fine`").await.contains("Done."));
    // Out of plan mode, the rule counts again.
    client
        .send(configure(None, None, PermissionMode::Supervised))
        .await;
    client.say("run `touch made.txt`").await;
    assert!(world.file("made.txt").is_some());
}

#[tokio::test]
async fn task_lists_are_one_row() {
    let world = World::new();
    let mut client = started(&world).await;
    client.say("todo").await;
    let lists: Vec<&Row> = client
        .rows
        .iter()
        .filter(|row| matches!(row.body, ItemBody::Todo { .. }))
        .collect();
    let [
        Row {
            body: ItemBody::Todo { steps },
            ..
        },
    ] = lists[..]
    else {
        panic!("{lists:?}");
    };
    assert_eq!(steps.len(), 3);
    assert!(steps.iter().all(|step| step.status == StepStatus::Done));
    assert!(client.tools().is_empty());
}

#[tokio::test]
async fn subagent_rows_have_a_parent() {
    let world = World::new();
    std::fs::write(world.project.path().join("a.txt"), "a").unwrap();
    let mut client = started(&world).await;
    client.say("subagent").await;
    let agent = client.tools()[0];
    assert_eq!(agent.kind, ToolKind::Subagent);
    assert_eq!(agent.title, "Explore the project");
    assert_eq!(agent.output, "The folder has 1 entries.");
    let parent = client.rows[0].key.clone();
    let nested: Vec<&Row> = client
        .rows
        .iter()
        .filter(|row| row.parent.as_ref() == Some(&parent))
        .collect();
    assert_eq!(nested.len(), 2, "a message and a search");
    assert!(client.rows.last().unwrap().parent.is_none());
}

#[tokio::test]
async fn interrupting_text() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("long").await;
    client
        .until(|event| matches!(event, AgentEvent::Append { .. }).then_some(()))
        .await;
    client.send(AgentCommand::Interrupt).await;
    let ended = client.ended().await;
    assert_eq!((ended.status, ended.error), (TurnStatus::Interrupted, None));
    assert!(client.answers(0).starts_with("Line 1"));
    assert_eq!(client.say("again").await, "You said: again");
}

#[tokio::test]
async fn interrupting_right_after_the_prompt() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("long").await;
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
}

#[tokio::test]
async fn interrupting_an_approval_and_a_command() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("edit").await;
    let (id, _) = client.request().await;
    client.send(AgentCommand::Interrupt).await;
    client
        .until(|event| {
            matches!(event, AgentEvent::RequestCancelled { id: i } if *i == id).then_some(())
        })
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    assert_eq!(client.tools()[0].status, ToolStatus::Cancelled);
    // Too late: nobody waits for it, and nothing breaks.
    client.respond(&id, ALLOW).await;

    client.prompt("run `echo started; sleep 60`").await;
    let (id, _) = client.request().await;
    client.respond(&id, ALLOW).await;
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    assert_eq!(client.tools()[1].status, ToolStatus::Cancelled);
    assert!(world.file("notes.md").is_none());
}

#[tokio::test]
async fn steering_joins_the_running_turn() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("long").await;
    client
        .until(|event| matches!(event, AgentEvent::Append { .. }).then_some(()))
        .await;
    client.prompt("hurry").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    let text = client.answers(0);
    assert!(text.contains("Noted: hurry"), "{text}");
    assert!(text.contains("Line 100 of 100"));
    assert!(!client.events.contains(&AgentEvent::TurnStarted));
}

#[tokio::test]
async fn failure_is_an_error_not_a_message() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("fail").await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Failed);
    let error = ended.error.unwrap();
    assert_eq!(error, "The fake agent was asked to fail");
    assert!(!client.answers(0).contains(&error));
    assert_eq!(client.say("still there?").await, "You said: still there?");
}

#[tokio::test]
async fn crash_ends_the_turn_then_the_session() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("crash").await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Failed);
    let error = client.exited().await.unwrap();
    assert!(error.contains(&exited_with(3)), "{error}");
    assert!(error.contains("crashed as asked"), "{error}");
    assert_eq!(ended.error, Some(error));
}

#[tokio::test]
async fn conversations_resume_and_fork() {
    let world = World::new();
    let mut client = started(&world).await;
    client.say("first").await;
    let id = native_id(&client);
    client.send(AgentCommand::Shutdown).await;
    assert_eq!(client.exited().await, None);

    let mut fork = spec(&world);
    fork.resume = Some(id.clone());
    fork.fork = true;
    let mut fork = Client::start(fork).await;
    assert!(fork.say("history").await.contains("1. first"));
    assert_ne!(native_id(&fork), id);

    let mut resumed = spec(&world);
    resumed.resume = Some(id.clone());
    let mut resumed = Client::start(resumed).await;
    let text = resumed.say("history").await;
    assert!(text.contains("1. first") && !text.contains("3."), "{text}");
    assert_eq!(native_id(&resumed), id);
}

#[tokio::test]
async fn unknown_conversation_is_explained() {
    let world = World::new();
    for prompt in [false, true] {
        let mut spec = spec(&world);
        spec.resume = Some("11111111-2222-4333-8444-555555555555".into());
        let mut client = Client::start(spec).await;
        if prompt {
            client.prompt("hi").await;
        }
        let error = client.exited().await.unwrap();
        assert_eq!(
            error,
            "No conversation found with session ID: 11111111-2222-4333-8444-555555555555"
        );
        let failed = |event: &AgentEvent| matches!(event, AgentEvent::TurnEnded { status: TurnStatus::Failed, error: Some(e), .. } if e.message == error);
        assert_eq!(client.events.iter().any(failed), prompt);
    }
}

#[tokio::test]
async fn settings_change_between_turns() {
    let world = World::new();
    let mut client = started(&world).await;
    client.say("hi").await;
    let mode = PermissionMode::FullAccess;
    client
        .send(configure(Some("small"), Some("high"), mode))
        .await;
    let status = client.say("status").await;
    assert_eq!(
        status,
        "model=small effort=high mode=bypassPermissions turn=2"
    );
    let mode = PermissionMode::Supervised;
    client.send(configure(None, None, mode)).await;
    let status = client.say("status").await;
    assert_eq!(status, "model=default effort=default mode=default turn=3");

    client.send(configure(Some("nope"), None, mode)).await;
    let text = client
        .until(|event| match event {
            AgentEvent::Item {
                body: ItemBody::Notice { text, .. },
                ..
            } => Some(text.clone()),
            _ => None,
        })
        .await;
    assert!(text.contains("'nope' not found"), "{text}");
}

#[tokio::test]
async fn effort_restarts_older_versions() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.launch
        .env
        .insert("RUSTYCREW_FAKE_OLD".into(), "1".into());
    let mut client = Client::start(spec).await;
    let mode = PermissionMode::Supervised;
    // Before any turn there is no conversation to resume yet.
    client.send(configure(None, Some("low"), mode)).await;
    let status = client.say("status").await;
    assert!(status.contains("effort=low"), "{status}");
    let id = native_id(&client);

    client.send(configure(None, Some("high"), mode)).await;
    client.prompt("status").await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Completed);
    let status = client.answers(0);
    assert!(
        status.contains("effort=high mode=default turn=2"),
        "{status}"
    );
    assert_eq!(native_id(&client), id, "the same conversation");
    // The new process reports totals that include the first turn.
    let cost = ended.usage.unwrap().cost_usd.unwrap();
    assert!(cost < 0.0002, "{cost}");
}

#[tokio::test]
async fn background_work_starts_a_turn() {
    let world = World::new();
    let mut client = started(&world).await;
    client.say("background").await;
    client
        .until(|event| (*event == AgentEvent::TurnStarted).then_some(()))
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(client.answers(0).contains("The background task is done."));
    assert_eq!(client.tools()[0].output, "The task finished");
}

#[tokio::test]
async fn compaction_leaves_a_mark() {
    let world = World::new();
    let mut client = started(&world).await;
    client.say("/compact").await;
    let mark = |row: &&Row| {
        matches!(
            row.body,
            ItemBody::Compacted {
                state: CompactState::Done,
                ..
            }
        )
    };
    assert_eq!(client.rows.iter().filter(mark).count(), 1);
    assert!(client.say("/context").await.contains("Context Usage"));
}

#[tokio::test]
async fn pieces_add_up_to_the_final_text() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("markdown").await;
    let mut streamed = String::new();
    loop {
        match client.next().await {
            AgentEvent::Append { text, .. } => streamed.push_str(&text),
            AgentEvent::Item {
                body: ItemBody::Assistant { text, streaming },
                ..
            } => {
                if !streaming {
                    assert_eq!(text, streamed);
                    assert!(text.contains("漢字, 🦀"));
                    break;
                }
                streamed = text;
            }
            _ => {}
        }
    }
    client.ended().await;
}

#[tokio::test]
async fn shutdown_during_a_turn() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("long").await;
    client
        .until(|event| matches!(event, AgentEvent::Append { .. }).then_some(()))
        .await;
    client.send(AgentCommand::Shutdown).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    assert_eq!(client.exited().await, None);
}

#[tokio::test]
async fn dropping_a_session_kills_everything() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.mode = PermissionMode::FullAccess;
    let client = Client::start(spec).await;
    start_beating(&client, &world).await;
    drop(client);
    assert_stops_beating(&world).await;
}

#[tokio::test]
async fn programs_that_are_not_claude() {
    let world = World::new();
    let mut missing = spec(&world);
    missing.launch.command = "rustycrew-no-such-agent".into();
    let error = start(missing).await.err().unwrap().to_string();
    assert_eq!(
        error,
        "rustycrew-no-such-agent is not installed or not on PATH"
    );
    let mut wrong = spec(&world);
    wrong.launch.command = MUTE.into();
    let mut client = Client::start(wrong).await;
    let error = client.exited().await.unwrap();
    assert!(
        error.starts_with(&format!("{MUTE} ended unexpectedly")),
        "{error}"
    );
}

#[tokio::test]
async fn many_sessions_at_once() {
    let world = World::new();
    let sessions = (0..20).map(|n| {
        let spec = spec(&world);
        tokio::spawn(async move {
            let mut client = Client::start(spec).await;
            let text = format!("number {n}");
            assert_eq!(client.say(&text).await, format!("You said: {text}"));
            native_id(&client)
        })
    });
    let mut ids = Vec::new();
    for session in sessions.collect::<Vec<_>>() {
        ids.push(session.await.unwrap());
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 20);
}

/// Uses the signed-in Claude Code and about 0.11 USD: with haiku chosen, it still plans with
/// Sonnet.
#[tokio::test]
#[ignore = "talks to the real Claude Code"]
async fn real_claude_code() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.launch.command = "claude".into();
    // The user's own hooks and servers have no part in this.
    spec.launch.args = ["--setting-sources", "", "--strict-mcp-config"]
        .map(str::to_owned)
        .into();
    spec.model = Some("haiku".into());
    let mut client = Client::start(spec).await;
    client.patience = Duration::from_secs(120);

    client
        .prompt("Use the Write tool to create hello.txt containing exactly: héllo. Then reply with one short sentence.")
        .await;
    let (id, body) = client.request().await;
    assert!(
        matches!(&body, RequestBody::Approval { title, changes, .. }
            if title == "hello.txt" && changes[0].kind == ChangeKind::Added),
        "{body:?}"
    );
    client.respond(&id, ALLOW).await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Completed, "{:?}", ended.error);
    assert_eq!(world.file("hello.txt").unwrap().trim(), "héllo");
    assert!(!client.answers(0).is_empty());
    let first = ended.usage.unwrap();
    assert!(first.output > 0 && first.cost_usd.unwrap() > 0.0);
    client
        .until(|event| matches!(event, AgentEvent::Context(_)).then_some(()))
        .await;

    // Plan mode, a lower effort, and an approval that moves on to editing freely.
    client
        .send(AgentCommand::Configure {
            model: Some("haiku".into()),
            effort: Some("low".into()),
            tuning: Default::default(),
            mode: PermissionMode::Supervised,
            plan: true,
        })
        .await;
    client
        .prompt("Plan, in two lines, appending the word plan to hello.txt. Ask nothing, read nothing, and submit the plan with ExitPlanMode. Once approved, carry it out.")
        .await;
    let (id, body) = client.request().await;
    assert!(
        matches!(&body, RequestBody::Plan { markdown } if !markdown.is_empty()),
        "{body:?}"
    );
    let mode = PermissionMode::AcceptEdits;
    client
        .respond(&id, RequestAnswer::ApprovePlan { mode })
        .await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Completed, "{:?}", ended.error);
    assert!(world.file("hello.txt").unwrap().contains("plan"));

    // Steering while a command runs, then an interrupt.
    client
        .send(configure(
            Some("haiku"),
            Some("low"),
            PermissionMode::FullAccess,
        ))
        .await;
    let before = client.rows.len();
    client
        .prompt(
            "Run `sleep 6` with Bash in the foreground, then reply with the single word: finished",
        )
        .await;
    client
        .until(|event| match event {
            AgentEvent::Item {
                body: ItemBody::Tool(call),
                ..
            } => (call.kind == ToolKind::Command && !call.input.is_null()).then_some(()),
            _ => None,
        })
        .await;
    client
        .prompt("Also include the word banana in that reply.")
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(client.answers(before).to_lowercase().contains("banana"));

    client.prompt("Write a 600 word story. Use no tools.").await;
    client
        .until(|event| matches!(event, AgentEvent::Append { .. }).then_some(()))
        .await;
    client.send(AgentCommand::Interrupt).await;
    let ended = client.ended().await;
    assert_eq!((ended.status, ended.error), (TurnStatus::Interrupted, None));
    client.send(AgentCommand::Shutdown).await;
    assert_eq!(client.exited().await, None);
}
