//! Messages, permissions, questions, diffs, commits and going back.

use crate::harness::*;
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::{rpc::*, *};
use std::path::Path;

const NOTES: &str = "# Notes\n\nÉcrit par the fake agent.\n";

fn allow() -> RequestAnswer {
    RequestAnswer::Allow {
        scope: AllowScope::Once,
    }
}

#[tokio::test]
async fn an_approved_edit_in_a_worktree_is_compared_then_committed() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    assert!(project.is_git);
    assert_eq!(project.default_branch.as_deref(), Some("main"));

    let thread = client
        .call(ThreadCreate {
            workspace: WorkspaceKind::Worktree,
            message: Some(message("edit notes.md please")),
            ..thread_in(&project, ACP, PermissionMode::Supervised)
        })
        .await;
    let id = &thread.id;
    client.follow(id).await;
    let request = client.request(id).await;
    let RequestBody::Approval { kind, changes, .. } = &request.body else {
        panic!("{request:?}")
    };
    assert_eq!(*kind, ToolKind::Edit);
    assert_eq!(changes.len(), 1);
    client
        .until("the list to show that it waits", |state| {
            (state.thread(id)?.status == ThreadStatus::NeedsApproval).then_some(())
        })
        .await;
    let workspace = client.view(id).thread.workspace;
    let folder = Path::new(&workspace.path);
    assert!(folder.starts_with(canonicalize(world.home()).unwrap().join("worktrees")));
    assert!(
        !folder.join("notes.md").exists(),
        "nothing before the answer"
    );

    client
        .call(RequestRespond {
            thread_id: id.clone(),
            request_id: request.id.clone(),
            answer: allow(),
            within_ms: None,
        })
        .await;
    let turn = client.turn_end(id, 1).await;
    assert_eq!(turn.status, TurnStatus::Completed, "{turn:?}");
    let expected = Checkpoint::Ready {
        files: 1,
        additions: 3,
        deletions: 0,
    };
    assert_eq!(turn.checkpoint, expected);
    assert_eq!(assistant_text(&client.view(id), &turn.id), "Done.");
    assert_eq!(
        std::fs::read_to_string(folder.join("notes.md")).unwrap(),
        NOTES
    );
    assert!(!world.project().join("notes.md").exists());

    let diff = client
        .call(GitDiffGet {
            thread_id: id.clone(),
            scope: DiffScope::Turn {
                turn_id: turn.id.clone(),
            },
            ignore_whitespace: false,
            base: None,
        })
        .await;
    assert_eq!(diff.files.len(), 1);
    assert_eq!(diff.files[0].path, "notes.md");
    let lines = diff.files[0].hunks[0].lines.iter();
    let lines: Vec<&str> = lines.map(|line| line.text.as_str()).collect();
    assert_eq!(lines, NOTES.lines().collect::<Vec<_>>());

    let commit = client
        .call(GitCommit {
            thread_id: id.clone(),
            message: "feat: add notes é漢🦀".into(),
            paths: None,
        })
        .await;
    assert_eq!(commit.subject, "feat: add notes é漢🦀");
    let branch = workspace.branch.unwrap();
    assert_eq!(
        world.git(&["log", "-1", "--format=%H %s", &branch]),
        format!("{} feat: add notes é漢🦀", commit.sha)
    );
    let thread_id = id.clone();
    let status = client.call(GitStatusGet { thread_id }).await;
    assert!(status.files.is_empty(), "{status:?}");
}

#[tokio::test]
async fn a_refused_edit_changes_nothing_and_is_answered_once() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("edit notes.md")),
            ..thread_in(&project, CLAUDE, PermissionMode::Supervised)
        })
        .await;
    let id = &thread.id;
    client.follow(id).await;
    let request = client.request(id).await;
    let refuse = RequestRespond {
        thread_id: id.clone(),
        request_id: request.id,
        answer: RequestAnswer::Deny {
            feedback: Some("Not é this one".into()),
        },
        within_ms: None,
    };
    client.call(refuse.clone()).await;
    let turn = client.turn_end(id, 1).await;
    assert_eq!(turn.status, TurnStatus::Completed);
    let text = assistant_text(&client.view(id), &turn.id);
    assert!(text.contains("I left notes.md alone"), "{text}");
    assert!(text.contains("Not é this one"), "{text}");
    assert!(!world.project().join("notes.md").exists());

    let error = client.refused(refuse).await;
    assert_eq!(error.code, ErrorCode::Conflict);
}

#[tokio::test]
async fn questions_reach_the_user_and_answers_the_agent() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("ask me")),
            ..thread_in(&project, CLAUDE, PermissionMode::Supervised)
        })
        .await;
    let id = &thread.id;
    client.follow(id).await;
    let request = client.request(id).await;
    let RequestBody::Questions { questions } = &request.body else {
        panic!("{request:?}")
    };
    assert_eq!(questions.len(), 2);
    let answer = |labels: &[&str]| labels.iter().map(|label| (*label).to_owned()).collect();
    client
        .call(RequestRespond {
            thread_id: id.clone(),
            request_id: request.id.clone(),
            answer: RequestAnswer::Answers {
                answers: [
                    (questions[0].id.clone(), answer(&["SQLite"])),
                    (questions[1].id.clone(), answer(&["Lints", "Tests"])),
                ]
                .into(),
            },
            within_ms: None,
        })
        .await;
    let turn = client.turn_end(id, 1).await;
    let view = client.view(id);
    let text = assistant_text(&view, &turn.id);
    assert!(text.contains("Database: SQLite"), "{text}");
    assert!(text.contains("Lints") && text.contains("Tests"), "{text}");
    let kept = view.items.iter().any(|item| match &item.body {
        ItemBody::Answered { answers, .. } => answers.len() == 2,
        _ => false,
    });
    assert!(kept, "the conversation keeps the questions");
}

#[tokio::test]
async fn going_back_restores_files_and_the_agent_forgets() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("edit notes.md first")),
            ..thread_in(&project, ACP, PermissionMode::FullAccess)
        })
        .await;
    let id = &thread.id;
    client.follow(id).await;
    client.turn_end(id, 1).await;
    let file = world.project().join("notes.md");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), NOTES);

    client
        .call(MessageSend {
            thread_id: id.clone(),
            client_key: "second".into(),
            message: message("edit notes.md second"),
            delivery: Delivery::Queue,
        })
        .await;
    let second = client.turn_end(id, 2).await;
    assert_ne!(std::fs::read_to_string(&file).unwrap(), NOTES);

    client
        .call(ThreadRevert {
            thread_id: id.clone(),
            turn_id: second.id.clone(),
            restore_files: true,
        })
        .await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), NOTES);
    client
        .until_in(id, "the second turn to go", |view| {
            let gone = view.turns.len() == 1
                && view
                    .items
                    .iter()
                    .all(|item| item.turn_id.as_ref() != Some(&second.id));
            gone.then_some(())
        })
        .await;

    client
        .call(MessageSend {
            thread_id: id.clone(),
            client_key: "third".into(),
            message: message("history"),
            delivery: Delivery::Queue,
        })
        .await;
    let turn = client.turn_end(id, 2).await;
    let text = assistant_text(&client.view(id), &turn.id);
    assert!(text.contains("edit notes.md first"), "{text}");
    assert!(!text.contains("edit notes.md second"), "{text}");
    let other = server.pair(&world, false).await;
    client.check_copy(&other, id).await;
}

#[tokio::test]
async fn a_failed_turn_says_why_and_the_next_one_works() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    for agent in [ACP, CLAUDE] {
        let thread = client
            .call(ThreadCreate {
                message: Some(message("crash")),
                ..thread_in(&project, agent, PermissionMode::Supervised)
            })
            .await;
        let id = &thread.id;
        client.follow(id).await;
        let turn = client.turn_end(id, 1).await;
        assert_eq!(turn.status, TurnStatus::Failed);
        let error = turn.error.unwrap();
        assert!(error.contains("crashed as asked"), "{error}");
        client
            .call(MessageSend {
                thread_id: id.clone(),
                client_key: "again".into(),
                message: message("history"),
                delivery: Delivery::Queue,
            })
            .await;
        let turn = client.turn_end(id, 2).await;
        let text = assistant_text(&client.view(id), &turn.id);
        assert!(text.contains("1. crash"), "it goes on where it was: {text}");
    }
}

#[tokio::test]
async fn turns_are_counted_in_the_usage() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    for agent in [ACP, CLAUDE] {
        let thread = client
            .call(ThreadCreate {
                message: Some(message("hello")),
                ..thread_in(&project, agent, PermissionMode::Supervised)
            })
            .await;
        client.follow(&thread.id).await;
        let turn = client.turn_end(&thread.id, 1).await;
        assert!(turn.usage.is_some(), "{agent}: {turn:?}");
        let report = client
            .call(UsageGet {
                since: 0,
                utc_offset_minutes: 60,
                bucket: UsageBucket::Day,
            })
            .await;
        let row = report.rows.iter().find(|row| row.agent.as_str() == agent);
        let row = row.unwrap_or_else(|| panic!("no usage of {agent}: {report:?}"));
        assert_eq!(row.turns, 1);
        assert_eq!(Some(&row.usage), turn.usage.as_ref());
    }
}
