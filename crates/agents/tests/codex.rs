//! The Codex driver against the fake agent. Nothing here ran against a real Codex.

mod support;

use base64::{Engine, prelude::BASE64_STANDARD};
use rustycrew_agents::*;
use rustycrew_proto::*;
use std::time::Duration;
use support::*;

fn spec(world: &World) -> SessionSpec {
    world.spec(Driver::Codex, &[])
}

/// Nothing asks, so a test about something else is not stopped by an approval.
fn unrestricted(world: &World) -> SessionSpec {
    let mut spec = spec(world);
    spec.mode = PermissionMode::FullAccess;
    spec
}

fn with_env(mut spec: SessionSpec, name: &str, value: &str) -> SessionSpec {
    spec.launch.env.insert(name.into(), value.into());
    spec
}

async fn started(world: &World) -> Client {
    Client::start(spec(world)).await
}

async fn first_text(client: &mut Client) {
    client
        .until(|event| matches!(event, AgentEvent::Append { .. }).then_some(()))
        .await;
}

#[tokio::test]
async fn greets_and_answers() {
    let world = World::new();
    let mut client = started(&world).await;
    let (models, current) = client
        .until(|event| match event {
            AgentEvent::Models { models, current } => Some((models.clone(), current.clone())),
            _ => None,
        })
        .await;
    // Two pages, the hidden model left out, efforts weakest first.
    let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["fake-large", "fake-small", "fake-xl"]);
    assert_eq!(efforts(&models[0]), ["low", "medium", "high"]);
    assert_eq!(efforts(&models[1]), ["minimal"]);
    assert_eq!(efforts(&models[2]), ["low", "medium", "xhigh"]);
    assert_eq!(models[0].name, "Fake fake-large");
    assert_eq!(current.as_deref(), Some("fake-large"));

    assert_eq!(client.say("héllo 🦀").await, "You said: héllo 🦀");
    assert!(!native_id(&client).is_empty());
    assert!(count(&client, |event| matches!(event, AgentEvent::Append { .. })) >= 1);
    let limits = client
        .events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Limits { limits } => Some(limits.clone()),
            _ => None,
        })
        .expect("limits");
    let labels: Vec<&str> = limits.iter().map(|limit| limit.label.as_str()).collect();
    assert_eq!(labels, ["5 hours", "Week"]);
    assert!((limits[0].used - 0.25).abs() < 1e-9 && (limits[1].used - 0.5).abs() < 1e-9);
    assert_eq!(limits[0].resets_at, Some(1_798_042_200_000));
    assert_eq!(limits[0].agent, AgentId::new("codex"));
}

#[tokio::test]
async fn usage_and_context_are_per_turn() {
    let world = World::new();
    let mut client = started(&world).await;
    let mut spent = Vec::new();
    for _ in 0..3 {
        client.prompt("same words").await;
        let ended = client.ended().await;
        assert_eq!(ended.model.as_deref(), Some("fake-large"));
        spent.push(ended.usage.expect("usage"));
    }
    // Input counts cached tokens in Codex: 1000 in all, 800 of them from the cache.
    assert_eq!(
        (spent[0].input, spent[0].cache_read, spent[0].cache_write),
        (200, 800, 0)
    );
    assert!(spent[0].output > 0);
    assert_eq!(spent[0], spent[1]);
    assert_eq!(spent[0], spent[2]);
    let context = client
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            AgentEvent::Context(context) => Some(*context),
            _ => None,
        })
        .expect("a context gauge");
    assert_eq!(context.window, Some(258_400));
    assert_eq!(context.used, 1000 + spent[0].output);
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
        reason,
        changes,
        can_allow_session,
        ..
    } = body
    else {
        panic!("{body:?}");
    };
    assert_eq!((tool.as_str(), kind), ("apply_patch", ToolKind::Edit));
    assert_eq!((title.as_str(), can_allow_session), ("é.md", true));
    assert!(reason.is_some());
    let patch = changes[0].patch.as_ref().unwrap();
    assert!(patch.starts_with("--- /dev/null\n+++ b/é.md\n"), "{patch}");
    assert!(patch.contains("+# Notes"), "{patch}");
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
    assert_eq!(first.changes[0].path, "é.md", "relative to the folder");
    assert!(first.ended_at.is_some());

    // Allowed for the session: the second edit does not ask.
    client.say("edit é.md").await;
    let second = client.tools()[1];
    assert_eq!(
        (second.name.as_str(), second.title.as_str()),
        ("apply_patch", "é.md")
    );
    assert_eq!(second.changes[0].kind, ChangeKind::Modified);
    let patch = second.changes[0].patch.as_ref().unwrap();
    assert!(
        patch.starts_with("--- a/é.md\n+++ b/é.md\n@@ -1,3 +1,4 @@"),
        "{patch}"
    );
    assert!(patch.ends_with("+Line 4 added.\n"), "{patch}");
    // Codex confirming a decision it already got is not a cancellation.
    assert_eq!(
        count(&client, |e| matches!(
            e,
            AgentEvent::RequestCancelled { .. }
        )),
        0
    );
}

#[tokio::test]
async fn denied_edit_carries_the_feedback() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("edit").await;
    let (id, _) = client.request().await;
    let answer = RequestAnswer::Deny {
        feedback: Some("use tabs".to_owned()),
    };
    client.respond(&id, answer).await;
    let ended = client.ended().await;
    assert_eq!((ended.status, ended.error), (TurnStatus::Completed, None));
    assert!(world.file("notes.md").is_none());
    assert_eq!(client.tools()[0].status, ToolStatus::Cancelled);
    let text = client.answers(0);
    assert!(text.contains("I left notes.md alone."), "{text}");
    assert!(
        text.contains("Noted: use tabs"),
        "the feedback reached the model: {text}"
    );

    // Without feedback, nothing else is said.
    client.prompt("edit").await;
    let (id, _) = client.request().await;
    let before = client.rows.len();
    client
        .respond(&id, RequestAnswer::Deny { feedback: None })
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    let text = client.answers(before);
    assert_eq!(text, "I left notes.md alone.");
}

#[tokio::test]
async fn commands_report_output_and_exit_code() {
    let world = World::new();
    let mut client = Client::start(unrestricted(&world)).await;
    client.say("run `echo héllo; echo oops >&2; exit 3`").await;
    let call = client.tools()[0];
    assert_eq!(
        (call.name.as_str(), call.kind),
        ("shell", ToolKind::Command)
    );
    assert_eq!(
        call.title, "echo héllo; echo oops >&2; exit 3",
        "the shell around it is gone"
    );
    assert_eq!((call.status, call.exit_code), (ToolStatus::Failed, Some(3)));
    assert_eq!(call.output, "héllo\noops\n");
    assert!(
        count(
            &client,
            |event| matches!(event, AgentEvent::Append { key, .. } if key.contains("/call-"))
        ) >= 1,
        "output arrived piece by piece"
    );
    client.say("run `printf 'a b'`").await;
    assert_eq!(
        client.tools()[1].title,
        "printf 'a b'",
        "quotes it cannot undo stay"
    );
    assert_eq!(client.tools()[1].status, ToolStatus::Completed);
}

#[tokio::test]
async fn commands_ask_when_supervised() {
    let world = World::new();
    let mut client = started(&world).await;
    for _ in 0..2 {
        client.prompt("run `echo hi`").await;
        let (id, body) = client.request().await;
        let RequestBody::Approval {
            tool,
            kind,
            title,
            input,
            can_allow_session,
            ..
        } = body
        else {
            panic!("{body:?}");
        };
        assert_eq!(
            (tool.as_str(), kind, title.as_str()),
            ("shell", ToolKind::Command, "echo hi")
        );
        // The title is short, the command is the one that will run.
        assert_eq!(input["command"], "/bin/bash -lc 'echo hi'");
        assert!(can_allow_session);
        client.respond(&id, ALLOW).await;
        assert_eq!(client.ended().await.status, TurnStatus::Completed);
    }
    assert_eq!(client.tools()[1].output, "hi\n");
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
    assert_eq!(
        (questions[0].id.as_str(), questions[0].header.as_str()),
        ("q0", "Database")
    );
    assert_eq!(questions[0].options[1].label, "PostgreSQL");
    assert!(!questions[0].allow_other);
    let answers = [
        ("q0".to_owned(), vec!["SQLite".to_owned()]),
        (
            "q1".to_owned(),
            vec!["Lints".to_owned(), "Tests".to_owned()],
        ),
    ];
    client
        .respond(
            &id,
            RequestAnswer::Answers {
                answers: answers.into(),
            },
        )
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    let text = client.answers(0);
    assert!(
        text.contains("- Database: SQLite\n- Checks: Lints, Tests"),
        "{text}"
    );

    client.prompt("ask").await;
    let (id, _) = client.request().await;
    let before = client.rows.len();
    client
        .respond(&id, RequestAnswer::Deny { feedback: None })
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(client.answers(before).contains("You did not answer"));
}

#[tokio::test]
async fn plans_become_a_task_list() {
    let world = World::new();
    let mut client = started(&world).await;
    client.say("todo").await;
    let todos: Vec<&Row> = client
        .rows
        .iter()
        .filter(|row| matches!(row.body, ItemBody::Todo { .. }))
        .collect();
    assert_eq!(todos.len(), 1, "one row, updated in place");
    let ItemBody::Todo { steps } = &todos[0].body else {
        unreachable!()
    };
    let texts: Vec<&str> = steps.iter().map(|step| step.text.as_str()).collect();
    assert_eq!(texts, ["Read the code", "Change it", "Run the tests"]);
    assert!(steps.iter().all(|step| step.status == StepStatus::Done));
    let updates = |event: &AgentEvent| {
        matches!(event, AgentEvent::Item { key, body: ItemBody::Todo { steps }, .. }
            if key.starts_with("todo:") && steps.iter().any(|s| s.status == StepStatus::Active))
    };
    assert!(count(&client, updates) >= 2, "progress was shown");
}

#[tokio::test]
async fn interrupting_text() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("long").await;
    first_text(&mut client).await;
    client.send(AgentCommand::Interrupt).await;
    let ended = client.ended().await;
    assert_eq!((ended.status, ended.error), (TurnStatus::Interrupted, None));
    assert!(
        client.answers(0).starts_with("Line 1"),
        "closed, not left streaming"
    );
    assert_eq!(client.say("again").await, "You said: again");
}

#[tokio::test]
async fn interrupting_before_codex_took_the_prompt() {
    let world = World::new();
    // Before the conversation is open: the prompt never leaves.
    let mut client = started(&world).await;
    client.prompt("long").await;
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    assert_eq!(client.say("after").await, "You said: after");

    // After it, but before Codex said the turn's id.
    client.prompt("long").await;
    client.send(AgentCommand::Interrupt).await;
    let ended = client.ended().await;
    assert_eq!((ended.status, ended.error), (TurnStatus::Interrupted, None));

    // With nothing to interrupt.
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.say("idle").await, "You said: idle");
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
    assert_eq!(
        client.tools()[0].status,
        ToolStatus::Cancelled,
        "never finished"
    );
    // Too late: nobody waits for it, and nothing breaks.
    client.respond(&id, ALLOW).await;

    client.prompt("run `echo started; sleep 60`").await;
    let (id, _) = client.request().await;
    client.respond(&id, ALLOW).await;
    client
        .until(|event| matches!(event, AgentEvent::Append { .. }).then_some(()))
        .await;
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    assert_eq!(client.tools()[1].status, ToolStatus::Cancelled);
    assert!(world.file("notes.md").is_none());
    assert_eq!(client.say("fine").await, "You said: fine");
}

#[tokio::test]
async fn steering_joins_the_running_turn() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("long").await;
    first_text(&mut client).await;
    client.prompt("hurry").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    let text = client.answers(0);
    assert!(text.contains("Noted: hurry"), "{text}");
    assert!(text.contains("Line 100 of 100"));
    assert!(!client.events.contains(&AgentEvent::TurnStarted));
}

#[tokio::test]
async fn a_message_codex_refuses_to_steer_starts_the_next_turn() {
    let world = World::new();
    let mut client = Client::start(with_env(
        unrestricted(&world),
        "RUSTYCREW_FAKE_NO_STEER",
        "1",
    ))
    .await;
    client.prompt("long").await;
    first_text(&mut client).await;
    client.prompt("second").await;
    // It waits for the end of the turn it could not join.
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    assert!(!client.answers(0).contains("second"));

    // Without an interruption it runs after the turn.
    client.prompt("run `sleep 0.3`").await;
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
    client.prompt("third").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    client
        .until(|event| matches!(event, AgentEvent::TurnStarted).then_some(()))
        .await;
    let before = client.rows.len();
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert_eq!(client.answers(before), "You said: third");
}

#[tokio::test]
async fn messages_before_the_conversation_is_open_are_held() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("one").await;
    client.prompt("two").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    let text = client.answers(0);
    // Both were one turn's input, or one steered the other: none is lost.
    assert!(text.contains("one") && text.contains("two"), "{text}");
}

#[tokio::test]
async fn failures_are_errors_not_messages() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("fail").await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Failed);
    let error = ended.error.unwrap();
    assert_eq!(error, "The fake agent was asked to fail");
    assert!(!client.answers(0).contains(&error));
    assert_eq!(client.say("still there?").await, "You said: still there?");

    // The error said before the end, and nothing at the end.
    client.prompt("/errored").await;
    let ended = client.ended().await;
    assert_eq!(ended.error.as_deref(), Some("The model is overloaded"));

    client.prompt("/unauthorized").await;
    let error = client.ended().await.error.unwrap();
    assert_eq!(
        error,
        "Codex is signed out. Run `codex login` in a terminal, then try again."
    );

    let limits = |client: &Client| count(client, |e| matches!(e, AgentEvent::Limits { .. }));
    let before = limits(&client);
    client.prompt("/limit").await;
    let error = client.ended().await.error.unwrap();
    assert_eq!(error, "You've hit your usage limit. Try again later.");
    client.say("fine").await;
    assert!(limits(&client) > before, "the windows were read again");
}

#[tokio::test]
async fn errors_that_are_retried_are_one_notice() {
    let world = World::new();
    let mut client = started(&world).await;
    assert_eq!(client.say("/retry").await, "Recovered.");
    let rows: Vec<&Row> = client
        .rows
        .iter()
        .filter(|row| row.key.starts_with("retry:"))
        .collect();
    assert_eq!(rows.len(), 1, "updated in place");
    let ItemBody::Notice { level, text } = &rows[0].body else {
        panic!("{:?}", rows[0].body);
    };
    assert_eq!(*level, NoticeLevel::Warning);
    assert!(text.contains("Reconnecting... 2/5"), "{text}");
}

#[tokio::test]
async fn warnings_become_notices() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("/warn").await;
    let ended = client.ended().await;
    assert_eq!(
        ended.model.as_deref(),
        Some("fake-small"),
        "the model Codex used"
    );
    let texts: Vec<String> = notices(&client).into_iter().map(|(_, text)| text).collect();
    assert_eq!(
        texts,
        [
            "Heads up about the sandbox",
            "Codex configuration: Bad configuration: line 3 is wrong",
            "Codex used fake-small instead of fake-large for this turn.",
            "MCP server docs did not start: spawn failed",
        ]
    );
}

#[tokio::test]
async fn other_threads_change_nothing() {
    let world = World::new();
    let mut client = started(&world).await;
    // The events of another thread end no turn, add no row and move no gauge.
    assert_eq!(client.say("/foreign").await, "Still here.");
    assert_eq!(
        count(&client, |e| matches!(e, AgentEvent::TurnEnded { .. })),
        1
    );
    let gauge = |event: &AgentEvent| matches!(event, AgentEvent::Context(c) if c.used > 100_000);
    assert_eq!(count(&client, gauge), 0);
    // A stale message about a turn that is over, either.
    assert_eq!(client.say("/stale").await, "Fresh.");
    assert_eq!(
        count(&client, |e| matches!(e, AgentEvent::TurnEnded { .. })),
        2
    );
    assert!(
        client
            .rows
            .iter()
            .all(|row| !format!("{row:?}").contains("STALE"))
    );
    assert!(
        client
            .rows
            .iter()
            .all(|row| !format!("{row:?}").contains("FOREIGN"))
    );
}

#[tokio::test]
async fn a_subagent_may_ask() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("/childask").await;
    let (id, body) = client.request().await;
    assert!(
        matches!(&body, RequestBody::Approval { title, .. } if title == "ls -la"),
        "{body:?}"
    );
    client.respond(&id, ALLOW).await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(client.answers(0).contains("accept"));
}

#[tokio::test]
async fn requests_ids_are_echoed_and_unknown_ones_refused() {
    let world = World::new();
    let mut client = started(&world).await;
    // Refusing is a decision too.
    client.prompt("/probe").await;
    let (id, _) = client.request().await;
    client
        .respond(&id, RequestAnswer::Deny { feedback: None })
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(client.answers(0).contains("permissions: {} \"turn\""));

    client.prompt("/probe").await;
    // The numbers and strings Codex uses as ids are also the driver's own.
    let (id, body) = client.request().await;
    let RequestBody::Approval {
        tool,
        title,
        can_allow_session,
        ..
    } = body
    else {
        panic!("{body:?}");
    };
    assert_eq!(
        (tool.as_str(), title.as_str(), can_allow_session),
        ("permissions", "Extra permissions", true)
    );
    client
        .respond(
            &id,
            RequestAnswer::Allow {
                scope: AllowScope::Session,
            },
        )
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    let text = client.answers(0);
    assert!(text.contains("unknown: -32601"), "{text}");
    assert!(text.contains("elicitation: \"decline\""), "{text}");
    assert!(
        text.contains(r#"{"network":{"enabled":true}} "turn""#),
        "Codex is not told to remember it: {text}"
    );
    // It is remembered all the same.
    let text = client.say("/probe").await;
    assert!(
        text.contains(r#"{"network":{"enabled":true}} "turn""#),
        "{text}"
    );
}

#[tokio::test]
async fn an_mcp_tool_asks_like_any_other_approval() {
    let world = World::new();
    let mut client = started(&world).await;
    for (answer, expected) in [
        (ALLOW, "mcp: \"accept\" null"),
        (
            RequestAnswer::Deny { feedback: None },
            "mcp: \"decline\" null",
        ),
    ] {
        client.prompt("/mcp").await;
        let (id, body) = client.request().await;
        let RequestBody::Approval {
            tool,
            kind,
            title,
            reason,
            input,
            can_allow_session,
            ..
        } = body
        else {
            panic!("{body:?}");
        };
        assert_eq!((tool.as_str(), kind), ("mcp__docs__search", ToolKind::Mcp));
        assert_eq!(title, "docs: Search the docs");
        assert!(reason.is_some_and(|reason| reason.contains("search")));
        assert_eq!(input["query"], "rust");
        assert!(can_allow_session);
        client.respond(&id, answer).await;
        assert_eq!(client.ended().await.status, TurnStatus::Completed);
        assert!(
            client.answers(0).contains(expected),
            "{}",
            client.answers(0)
        );
    }

    // Stopping the turn is neither a yes nor a no.
    client.prompt("/mcp").await;
    client.request().await;
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);

    // Allowed for the conversation, which Codex is not told: a plan would not stop it.
    client.prompt("/mcp").await;
    let (id, _) = client.request().await;
    let scope = AllowScope::Session;
    client.respond(&id, RequestAnswer::Allow { scope }).await;
    client.ended().await;
    assert!(client.say("/mcp").await.contains("mcp: \"accept\" null"));
    client.send(planning(PermissionMode::FullAccess)).await;
    client.prompt("/mcp").await;
    let (_, body) = client.request().await;
    assert!(matches!(
        body,
        RequestBody::Approval {
            can_allow_session: false,
            ..
        }
    ));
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
    resumed.prompt("history").await;
    let ended = resumed.ended().await;
    let text = resumed.answers(0);
    assert!(text.contains("1. first") && !text.contains("3."), "{text}");
    assert_eq!(native_id(&resumed), id);
    // Codex counts the whole conversation: the turn still used one turn's worth.
    assert_eq!(
        ended.usage.map(|usage| (usage.input, usage.cache_read)),
        Some((200, 800))
    );
}

#[tokio::test]
async fn unknown_conversations_and_models_are_explained() {
    let world = World::new();
    let mut spec_unknown = spec(&world);
    spec_unknown.resume = Some("11111111-2222-4333-8444-555555555555".into());
    let mut client = Client::start(spec_unknown).await;
    let error = client.exited().await.unwrap();
    assert!(
        error.starts_with("Codex could not open the conversation: "),
        "{error}"
    );
    assert!(
        error.contains("no rollout found for thread id 11111111"),
        "{error}"
    );
    assert!(
        !client
            .events
            .iter()
            .any(|e| matches!(e, AgentEvent::SessionReady { .. }))
    );

    // A prompt held for a conversation that never opened still ends.
    let mut spec_model = spec(&world);
    spec_model.model = Some("gpt-nope".into());
    let mut client = Client::start(spec_model).await;
    client.prompt("hi").await;
    let error = client.exited().await.unwrap();
    assert!(
        error.contains("The model `gpt-nope` does not exist"),
        "{error}"
    );
    let failed = |event: &AgentEvent| matches!(event, AgentEvent::TurnEnded { status: TurnStatus::Failed, error: Some(e), .. } if e.message == error);
    assert_eq!(count(&client, failed), 1);
}

#[tokio::test]
async fn settings_change_between_turns() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.model = Some("fake-large".into());
    // Not an effort of this model: its own is used.
    spec.effort = Some("minimal".into());
    let mut client = Client::start(spec).await;
    let status = client.say("status").await;
    assert!(status.starts_with("model=fake-large effort=medium approval=untrusted reviewer=user sandbox=workspaceWrite "), "{status}");

    client
        .send(configure(
            Some("fake-large"),
            Some("high"),
            PermissionMode::Supervised,
        ))
        .await;
    assert!(
        client
            .say("status")
            .await
            .contains("effort=high approval=untrusted")
    );

    client
        .send(configure(Some("fake-xl"), None, PermissionMode::Auto))
        .await;
    let status = client.say("status").await;
    assert!(status.starts_with("model=fake-xl effort=low approval=on-request reviewer=auto_review sandbox=workspaceWrite "), "{status}");

    // The chosen effort does not exist on this model, and the old one is no longer valid.
    client
        .send(configure(
            Some("fake-small"),
            Some("high"),
            PermissionMode::FullAccess,
        ))
        .await;
    let status = client.say("status").await;
    assert!(
        status.starts_with(
            "model=fake-small effort=minimal approval=never reviewer=user sandbox=dangerFullAccess "
        ),
        "{status}"
    );

    // No model chosen: the one the conversation started with.
    client
        .send(configure(None, None, PermissionMode::AcceptEdits))
        .await;
    client.prompt("status").await;
    let ended = client.ended().await;
    assert_eq!(ended.model.as_deref(), Some("fake-large"));
    let status = client.answers(0);
    assert!(
        status.contains("model=fake-large effort=medium approval=untrusted"),
        "{status}"
    );
}

#[tokio::test]
async fn modes_decide_what_asks() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.mode = PermissionMode::Auto;
    let mut client = Client::start(spec).await;
    // Neither a patch nor a command waits in this mode.
    client.say("edit a.txt").await;
    client.say("run `echo ok`").await;
    assert_eq!(world.file("a.txt").map(|text| !text.is_empty()), Some(true));
    assert_eq!(client.tools()[1].output, "ok\n");

    let mut spec = self::spec(&world);
    spec.mode = PermissionMode::FullAccess;
    let mut client = Client::start(spec).await;
    client.say("edit b.txt").await;
    client.say("run `echo ok`").await;
    assert!(world.file("b.txt").is_some());
}

#[tokio::test]
async fn permissions_that_are_not_the_ones_asked_for_are_reported() {
    let world = World::new();
    let mut client = Client::start(with_env(spec(&world), "RUSTYCREW_FAKE_MANAGED", "1")).await;
    client.say("hello").await;
    let texts = notices(&client);
    assert_eq!(texts.len(), 1, "{texts:?}");
    assert_eq!(texts[0].0, NoticeLevel::Warning);
    assert!(
        texts[0]
            .1
            .contains("on-request approvals, workspaceWrite sandbox"),
        "{}",
        texts[0].1
    );

    // Asking for what it already does is no news.
    let mut spec = self::spec(&world);
    spec.mode = PermissionMode::Auto;
    let spec = with_env(spec, "RUSTYCREW_FAKE_MANAGED", "1");
    let mut client = Client::start(spec).await;
    client.say("hello").await;
    // The reviewer still differs: it asked for auto_review.
    assert_eq!(notices(&client).len(), 1);
}

#[tokio::test]
async fn servers_and_skills_of_the_settings_reach_codex() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.tools = tooling();
    spec.tools.warnings = vec!["Careful.".into()];
    let mut client = Client::start(spec).await;
    let status = client.say("status").await;
    let warned = (NoticeLevel::Warning, "Careful.".to_owned());
    assert!(notices(&client).contains(&warned));
    for part in [
        r#"mcp_servers.docs.command="npx""#,
        r#"mcp_servers.docs.args=["-y","a b"]"#,
        r#"mcp_servers.web.url="https://x/?k=s3cret""#,
        "mcp_servers.old.enabled=false",
        r#"skills.config=[{"enabled":false,"name":"review"}]"#,
    ] {
        assert!(status.contains(part), "{part} in {status}");
    }
}

#[tokio::test]
async fn images_and_the_mcp_server_reach_codex() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.mcp = Some(McpEndpoint {
        url: "http://127.0.0.1:9/mcp".into(),
        bearer: "secret-token".into(),
    });
    let mut client = Client::start(spec).await;
    let image = PromptImage {
        mime: "image/png".into(),
        data: b"\x89PNG\r\n".to_vec(),
    };
    let prompt = Prompt {
        text: "status".into(),
        images: vec![image],
    };
    client.send(AgentCommand::Prompt(prompt)).await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    let status = client.answers(0);
    let url = format!(
        "data:image/png;base64,{}",
        BASE64_STANDARD.encode(b"\x89PNG\r\n")
    );
    assert!(status.contains(&format!("images=[{url}]")), "{status}");
    // The address went in the request, the token went into the environment only.
    assert!(
        status.contains("mcp=http://127.0.0.1:9/mcp token=yes"),
        "{status}"
    );
    assert!(!format!("{:?}", client.events).contains("secret-token"));

    // Pictures only.
    let image = PromptImage {
        mime: "image/jpeg".into(),
        data: vec![1, 2, 3],
    };
    let only = Prompt {
        text: String::new(),
        images: vec![image],
    };
    client.send(AgentCommand::Prompt(only)).await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
}

#[tokio::test]
async fn signed_out_ends_with_advice() {
    let world = World::new();
    let mut client = Client::start(with_env(spec(&world), "RUSTYCREW_FAKE_SIGNED_OUT", "1")).await;
    client.prompt("hi").await;
    let error = client.exited().await.unwrap();
    assert_eq!(
        error,
        "Codex is not signed in. Run `codex login` in a terminal, then try again."
    );
    assert!(
        !client
            .events
            .iter()
            .any(|e| matches!(e, AgentEvent::SessionReady { .. }))
    );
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
async fn programs_that_are_not_codex() {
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
    client.prompt("hi").await;
    let error = client.exited().await.unwrap();
    assert!(
        error.starts_with(&format!("{MUTE} ended unexpectedly")),
        "{error}"
    );
}

#[tokio::test]
async fn the_server_may_refuse_the_handshake() {
    // Without a thread to open, a server that does not know the protocol says so.
    let world = World::new();
    let mut spec = spec(&world);
    spec.launch.command = "sh".into();
    spec.launch.args = vec![
        "-c".into(),
        "read line; echo '{\"id\":1,\"error\":{\"code\":-32601,\"message\":\"nope\"}}'; sleep 5"
            .into(),
    ];
    let mut client = Client::start(spec).await;
    // `app-server` comes before the arguments: `sh` takes it for a script name.
    let error = client.exited().await.unwrap();
    assert!(!error.is_empty());
}

#[tokio::test]
async fn background_compaction_subagents_and_markdown() {
    let world = World::new();
    let mut client = Client::start(unrestricted(&world)).await;

    client.say("compact").await;
    assert!(client.rows.iter().any(|row| matches!(
        row.body,
        ItemBody::Compacted {
            state: CompactState::Done,
            ..
        }
    )));

    // What the subagent did is its own thread's: one row, then its report. Its work hangs on
    // that row.
    assert_eq!(client.say("subagent").await, "The subagent is back.");
    let agent = client.tools()[0];
    assert_eq!(
        (agent.kind, agent.status),
        (ToolKind::Subagent, ToolStatus::Completed)
    );
    let agents = client
        .rows
        .iter()
        .filter(|row| matches!(&row.body, ItemBody::Tool(call) if call.kind == ToolKind::Subagent));
    let agents: Vec<&str> = agents.map(|row| row.key.as_str()).collect();
    assert_eq!(agents.len(), 1);
    let of_others = client.rows.iter().filter_map(|row| row.parent.as_deref());
    let of_others: Vec<&str> = of_others.collect();
    assert!(
        !of_others.is_empty() && of_others.iter().all(|key| *key == agents[0]),
        "{of_others:?}"
    );

    let before = client.rows.len();
    client.prompt("background").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    client
        .until(|event| matches!(event, AgentEvent::TurnStarted).then_some(()))
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(
        client
            .answers(before)
            .contains("The background task is done.")
    );

    // Every piece of a long text, and the characters on the edges of the pieces.
    let text = client.say("markdown").await;
    assert!(
        text.contains("| proto  | the wire contract   |   900 |"),
        "{text}"
    );
    assert!(
        text.contains("Accents and symbols: é, ñ, 漢字, 🦀."),
        "{text}"
    );
    assert!(text.ends_with("The end.\n"));

    client.say("plan").await.contains("# Add notes");
}

fn planning(mode: PermissionMode) -> AgentCommand {
    AgentCommand::Configure {
        model: None,
        effort: None,
        tuning: Default::default(),
        mode,
        plan: true,
    }
}

#[tokio::test]
async fn accepted_edits_go_through_and_commands_ask() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.mode = PermissionMode::AcceptEdits;
    let mut client = Client::start(spec).await;
    assert_eq!(client.say("edit é.md").await, "Done.");
    assert!(world.file("é.md").is_some());
    client.prompt("run `touch b`").await;
    let (id, body) = client.request().await;
    assert!(matches!(
        body,
        RequestBody::Approval {
            kind: ToolKind::Command,
            ..
        }
    ));
    client
        .respond(&id, RequestAnswer::Deny { feedback: None })
        .await;
    client.ended().await;
    assert!(world.file("b").is_none());

    // The same mode asks about edits again while it plans.
    let mode = PermissionMode::AcceptEdits;
    client.send(planning(mode)).await;
    let status = client.say("status").await;
    assert!(
        status.contains("approval=untrusted reviewer=user sandbox=readOnly"),
        "{status}"
    );
}

#[tokio::test]
async fn a_plan_waits_for_the_user_and_is_then_carried_out() {
    let world = World::new();
    let mut spec = unrestricted(&world);
    spec.plan = true;
    let mut client = Client::start(spec).await;
    let status = client.say("status").await;
    assert!(
        status.contains("approval=on-request reviewer=user sandbox=readOnly"),
        "{status}"
    );

    client.prompt("plan").await;
    let (id, body) = client.request().await;
    let RequestBody::Plan { markdown } = body else {
        panic!("{body:?}");
    };
    assert!(markdown.starts_with("# Add notes"));
    let shown = client.rows.last().unwrap();
    assert_eq!(shown.body, ItemBody::Plan { markdown });
    assert!(world.file("notes.md").is_none());

    let feedback = "another plan, shorter".to_owned();
    client
        .respond(&id, RequestAnswer::RejectPlan { feedback })
        .await;
    let (second, _) = client.request().await;
    assert_ne!(id, second);
    // Too late for the first one.
    let mode = PermissionMode::Supervised;
    client
        .respond(&id, RequestAnswer::ApprovePlan { mode })
        .await;
    let mode = PermissionMode::AcceptEdits;
    client
        .respond(&second, RequestAnswer::ApprovePlan { mode })
        .await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Completed);
    assert!(ended.usage.is_some());
    assert!(world.file("notes.md").is_some(), "without another question");
    let turns = |event: &AgentEvent| matches!(event, AgentEvent::TurnEnded { .. });
    assert_eq!(
        count(&client, turns),
        2,
        "the status, and one turn for all of it"
    );
    let status = client.say("status").await;
    assert!(
        status.contains("approval=untrusted reviewer=user sandbox=workspaceWrite"),
        "{status}"
    );
}

#[tokio::test]
async fn a_plan_can_be_left_or_answered_with_a_message() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.plan = true;
    let mut client = Client::start(spec).await;
    client.prompt("plan").await;
    let (id, _) = client.request().await;
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    let cancelled = |id: &str| {
        let id = id.to_owned();
        move |event: &AgentEvent| matches!(event, AgentEvent::RequestCancelled { id: i } if *i == id)
    };
    assert_eq!(count(&client, cancelled(&id)), 1);

    client.prompt("plan").await;
    let (id, _) = client.request().await;
    client.prompt("history").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert_eq!(count(&client, cancelled(&id)), 1);
    assert_eq!(
        count(&client, |e| *e == AgentEvent::PromptsRead { count: 1 }),
        1
    );

    client.prompt("plan").await;
    let (id, _) = client.request().await;
    client
        .respond(&id, RequestAnswer::Deny { feedback: None })
        .await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(world.file("notes.md").is_none());
}

#[tokio::test]
async fn compacting_on_request() {
    let world = World::new();
    let mut client = started(&world).await;
    client.say("hello").await;
    client.prompt("/compact").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    let done = |event: &AgentEvent| {
        matches!(
            event,
            AgentEvent::Item {
                body: ItemBody::Compacted {
                    state: CompactState::Done,
                    ..
                },
                ..
            }
        )
    };
    assert_eq!(count(&client, done), 1);

    // While a turn runs it waits for the end, or Codex would stop that turn.
    client.prompt("long").await;
    first_text(&mut client).await;
    client.prompt("/compact").await;
    client.prompt("after").await;
    for _ in 0..3 {
        assert_eq!(client.ended().await.status, TurnStatus::Completed);
    }
    assert_eq!(count(&client, done), 2);
    assert!(client.answers(0).contains("You said: after"));
    assert_eq!(client.say("more").await, "You said: more");
}

#[tokio::test]
async fn older_versions_say_what_they_cannot_do() {
    let world = World::new();
    let spec = with_env(spec(&world), "RUSTYCREW_FAKE_OLD", "1");
    let mut client = Client::start(spec).await;
    for command in ["/compact", "/goal", "/goal x"] {
        client.prompt(command).await;
        let ended = client.ended().await;
        assert_eq!(ended.status, TurnStatus::Failed);
        assert!(ended.error.unwrap().contains("Update Codex"), "{command}");
    }
    assert_eq!(client.say("fine").await, "You said: fine");
}

#[tokio::test]
async fn a_goal_goes_on_until_it_is_reached() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("/goal").await;
    client.ended().await;
    client.prompt("/goal Ship it").await;
    // The one that was asked for, then two that Codex begins by itself.
    for _ in 0..3 {
        assert_eq!(client.ended().await.status, TurnStatus::Completed);
    }
    let text = client.answers(0);
    assert!(text.contains("Step 2 towards: Ship it"), "{text}");
    let told: Vec<String> = notices(&client).into_iter().map(|(_, text)| text).collect();
    assert!(told[0].starts_with("There is no goal"), "{told:?}");
    assert!(told[1].contains("reached"), "{told:?}");
    client.prompt("/goal").await;
    client.ended().await;
    let told = notices(&client).pop().unwrap().1;
    assert_eq!(told, "Goal (reached, 30 tokens used): Ship it");
    client.prompt("/goal clear").await;
    client.ended().await;
    client.prompt("/goal resume").await;
    client.ended().await;
    assert!(
        notices(&client)
            .pop()
            .unwrap()
            .1
            .starts_with("There is no goal")
    );
}

#[tokio::test]
async fn stopping_pauses_a_goal() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("/goal go on forever").await;
    client.ended().await;
    client
        .until(|event| matches!(event, AgentEvent::TurnStarted).then_some(()))
        .await;
    client.send(AgentCommand::Interrupt).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    client.prompt("/goal").await;
    client.ended().await;
    assert!(
        notices(&client)
            .pop()
            .unwrap()
            .1
            .starts_with("Goal (paused")
    );
    // An ordinary message does not wake it up.
    assert_eq!(client.say("hello").await, "You said: hello");
    let started = |client: &Client| count(client, |e| matches!(e, AgentEvent::TurnStarted));
    let before = started(&client);
    tokio::time::sleep(Duration::from_millis(200)).await;
    client.say("still here").await;
    assert_eq!(started(&client), before);

    client.prompt("/goal resume").await;
    client.ended().await;
    client
        .until(|event| matches!(event, AgentEvent::TurnStarted).then_some(()))
        .await;
    // Other rights only count from a turn that is asked for.
    client
        .send(configure(None, None, PermissionMode::AcceptEdits))
        .await;
    client.ended().await;
    client.prompt("/goal").await;
    client.ended().await;
    let told = notices(&client).pop().unwrap().1;
    assert!(told.starts_with("Goal (paused"), "{told}");
}

#[tokio::test]
async fn a_plan_outside_plan_mode_is_text() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("plan notes.md").await;
    // Codex does not wait for an approval of its plan: the edit is what asks.
    let (id, body) = client.request().await;
    assert!(matches!(body, RequestBody::Approval { .. }));
    client.respond(&id, ALLOW).await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    let text = client.answers(0);
    assert!(
        text.contains("# Add notes") && text.contains("The plan is approved."),
        "{text}"
    );
    assert!(world.file("notes.md").is_some());
}

#[tokio::test]
async fn long_output_is_cut_in_the_middle() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.mode = PermissionMode::FullAccess;
    let mut client = Client::start(spec).await;
    // Three bytes a letter: the middle of the output falls inside one.
    client.say("run `yes é | head -c 600000`").await;
    let call = client.tools()[0];
    assert!(call.output_truncated);
    assert!(call.output.len() < 300_000, "{}", call.output.len());
    assert!(call.output.contains("bytes left out"));
    assert!(!call.output.contains('\u{fffd}'));
    assert_eq!(call.exit_code, Some(0));
}

#[tokio::test]
async fn turns_start_either_way_round() {
    let world = World::new();
    let mut client =
        Client::start(with_env(spec(&world), "RUSTYCREW_FAKE_STARTED_FIRST", "1")).await;
    assert_eq!(client.say("hello").await, "You said: hello");
    client.prompt("long").await;
    first_text(&mut client).await;
    client.prompt("hurry").await;
    assert_eq!(client.ended().await.status, TurnStatus::Completed);
    assert!(client.answers(0).contains("Noted: hurry"));
}

#[tokio::test]
async fn shutdown_during_a_turn() {
    let world = World::new();
    let mut client = started(&world).await;
    client.prompt("long").await;
    first_text(&mut client).await;
    client.send(AgentCommand::Shutdown).await;
    assert_eq!(client.ended().await.status, TurnStatus::Interrupted);
    assert_eq!(client.exited().await, None);

    // A turn that ignores interruptions is stopped all the same.
    let mut client = started(&world).await;
    client.prompt("hang").await;
    client
        .until(|e| matches!(e, AgentEvent::SessionReady { .. }).then_some(()))
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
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

/// Uses the signed-in Codex, and whatever a turn costs there.
#[tokio::test]
#[ignore = "talks to the real Codex"]
async fn real_codex() {
    let world = World::new();
    let mut spec = spec(&world);
    spec.launch.command = "codex".into();
    let mut client = Client::start(spec).await;
    client.patience = Duration::from_secs(120);
    client.prompt("Reply with the single word: ready").await;
    let ended = client.ended().await;
    assert_eq!(ended.status, TurnStatus::Completed, "{:?}", ended.error);
    assert!(!client.answers(0).is_empty());
}
