//! The server ending in the middle of work: killed, or asked to stop.

use crate::harness::*;
use rustycrew_platform::testing;
use rustycrew_proto::{rpc::*, *};

async fn at_work(client: &Client, project: &Project, prompt: &str, sign: &str) -> ThreadId {
    let thread = client
        .call(ThreadCreate {
            message: Some(message(prompt)),
            ..thread_in(project, ACP, PermissionMode::FullAccess)
        })
        .await;
    client.follow(&thread.id).await;
    client
        .until_in(&thread.id, "the agent to be at work", |view| {
            let text = assistant_text(view, &view.turns.last()?.id);
            text.contains(sign).then_some(())
        })
        .await;
    thread.id
}

/// A terminal whose program would run for a long time.
async fn open_sleeper(client: &Client, project: &Project) {
    client
        .call(TerminalOpen {
            project_id: project.id.clone(),
            thread_id: None,
            cols: 80,
            rows: 24,
            command: Some(format!("sh -c '{}'", testing::sleeper("../terminal-pid"))),
        })
        .await;
}

#[tokio::test]
async fn a_killed_server_leaves_no_agent_and_its_threads_can_go_on() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    open_sleeper(&client, &project).await;
    let sleeper = world.process_in(&world.path("terminal-pid")).await;
    let id = &at_work(&client, &project, "endless", "Line 20 ").await;
    // This agent ignores that its client is gone, as a stuck one would.
    let stuck = &at_work(&client, &project, "stubborn", "not leaving").await;
    client
        .call(MessageSend {
            thread_id: id.clone(),
            client_key: "waiting".into(),
            message: message("history"),
            delivery: Delivery::Queue,
        })
        .await;
    // With those that were only asked what they offer.
    let agents = world.agent_processes();
    assert!(agents.iter().filter(|agent| agent.is_alive()).count() >= 2);

    server.kill().await;
    client.until_closed().await;
    let seen = client.view(id);
    let seen = assistant_text(&seen, &seen.turns[0].id);

    let server = Server::start(&world).await;
    wait_until_gone(&agents).await;
    wait_until_gone(&[sleeper]).await;
    // The browser is still paired.
    let client = server.connect(&client.token).await.unwrap();
    for thread in [id, stuck] {
        let view = client.follow(thread).await;
        assert_eq!(view.thread.status, ThreadStatus::Idle);
        assert_eq!(
            view.thread.last_turn_outcome,
            Some(TurnOutcome::Interrupted)
        );
        assert_eq!(view.turns[0].status, TurnStatus::Interrupted);
        assert!(view.turns[0].ended_at.is_some());
        assert!(view.items.iter().all(|item| !item.body.is_open()));
        assert!(view.requests.is_empty());
    }
    let view = client.view(id);
    let kept = assistant_text(&view, &view.turns[0].id);
    assert!(kept.starts_with("Line 1 "), "{kept:?}");
    assert!(seen.starts_with(&kept), "{kept:?} is not part of {seen:?}");
    assert!(view.thread.queue_paused && view.queue.len() == 1);

    let thread_id = id.clone();
    client.call(QueueResume { thread_id }).await;
    let turn = client.turn_end(id, 2).await;
    let answer = assistant_text(&client.view(id), &turn.id);
    assert!(
        answer.contains("1. endless") && answer.contains("2. history"),
        "the agent goes on with the same conversation: {answer}"
    );
}

#[tokio::test]
async fn a_server_asked_to_stop_ends_agents_and_terminals_first() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    open_sleeper(&client, &project).await;
    let sleeper = world.process_in(&world.path("terminal-pid")).await;
    at_work(&client, &project, "stubborn", "not leaving").await;
    let running = client
        .call(ThreadCreate {
            message: Some(message(&format!(
                "run `{}`",
                testing::sleeper("../command-pid")
            ))),
            ..thread_in(&project, ACP, PermissionMode::FullAccess)
        })
        .await;
    let command = world.process_in(&world.path("command-pid")).await;
    // An agent notes its number on its own time, not before the thread hears from it.
    let mut processes = eventually("both agents to run", || {
        let agents = world.agent_processes();
        (agents.iter().filter(|agent| agent.is_alive()).count() >= 2).then_some(agents)
    })
    .await;
    processes.extend([sleeper, command]);

    server.ask_to_stop();
    let (code, reason) = client.until_closed().await;
    assert_eq!((code, reason.contains("stopping")), (1001, true));
    let exit = server.ended().await;
    assert!(exit.status.success(), "{exit:?}");
    for process in &processes {
        assert!(!process.is_alive(), "{process:?} outlived the server");
    }
    assert!(!world.home().join("server.json").exists());
    let status = run(&world, &["status"]).await;
    assert!(status.stdout.contains("Not running"), "{status:?}");

    let server = Server::start(&world).await;
    let client = server.connect(&client.token).await.unwrap();
    let view = client.follow(&running.id).await;
    assert_eq!(view.turns[0].status, TurnStatus::Interrupted);
    assert_eq!(view.thread.status, ThreadStatus::Idle);
    assert_ne!(view.turns[0].checkpoint, Checkpoint::Pending);
}

#[tokio::test]
async fn two_signals_stop_at_once() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    at_work(&client, &project, "stubborn", "not leaving").await;
    let agents = world.agent_processes();
    server.interrupt();
    client.until_closed().await;
    server.interrupt();
    server.ended().await;
    // Whatever was left behind goes when the next server starts.
    let _server = Server::start(&world).await;
    wait_until_gone(&agents).await;
}
