//! A machine that is not ready: every error says what is wrong and what to do.

use crate::harness::*;
use rustycrew_platform::testing::freeze_folder;
use rustycrew_proto::{rpc::*, *};
use std::{fs, net::TcpListener};

async fn fails_to_start(world: &World, options: &[&str]) -> String {
    let exit = Server::spawn(world, options).ended().await;
    assert_eq!(exit.status.code(), Some(1), "{exit:?}");
    assert!(exit.stderr.starts_with("error: "), "{exit:?}");
    assert!(!exit.stdout.contains("running at"), "{exit:?}");
    exit.stderr
}

#[tokio::test]
async fn a_port_in_use_is_named() {
    let world = World::new();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port().to_string();
    let error = fails_to_start(&world, &["--port", &port]).await;
    assert!(error.contains(&port), "{error}");
    assert!(error.contains("choose one with --port"), "{error}");
    drop(other);
    // Nothing was left behind that would stop the next try.
    Server::start(&world).await;
}

#[tokio::test]
async fn one_server_per_data_folder() {
    let world = World::new();
    let server = Server::start(&world).await;
    let mut second = world.command(&["serve", "--no-open", "--port", "0"]);
    let second = second.output().unwrap();
    let error = String::from_utf8(second.stderr).unwrap();
    assert!(!second.status.success());
    assert!(error.contains("already running"), "{error}");
    assert!(error.contains(&server.address), "{error}");
    let status = run(&world, &["status"]).await;
    assert!(status.stdout.contains(&server.address), "{status:?}");
}

#[tokio::test]
async fn a_data_folder_that_cannot_be_used_is_named() {
    let world = World::new();
    fs::write(world.home(), "a file").unwrap();
    let error = fails_to_start(&world, &["--port", "0"]).await;
    assert!(error.contains(world.home().to_str().unwrap()), "{error}");

    fs::remove_file(world.home()).unwrap();
    fs::create_dir(world.home()).unwrap();
    freeze_folder(&world.home());
    if fs::write(world.home().join("probe"), "").is_ok() {
        return; // The administrator may write everywhere.
    }
    let error = fails_to_start(&world, &["--port", "0"]).await;
    assert!(error.contains(world.home().to_str().unwrap()), "{error}");
    assert!(error.contains("denied"), "{error}");
}

#[tokio::test]
async fn a_damaged_database_is_named_and_left_alone() {
    let world = World::new();
    Server::start(&world).await;
    let database = world.home().join("rustycrew.sqlite");
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(world.home().join(format!("rustycrew.sqlite{suffix}")));
    }
    let good = fs::read(&database).unwrap();
    let mut holed = good.clone();
    holed[100..].fill(0xA5);
    for damaged in [b"this is not a database, not at all".repeat(100), holed] {
        fs::write(&database, &damaged).unwrap();
        let error = fails_to_start(&world, &["--port", "0"]).await;
        assert!(error.contains(database.to_str().unwrap()), "{error}");
        assert!(error.contains("damaged"), "{error}");
        assert!(error.contains("Move"), "it says what to do: {error}");
        assert_eq!(fs::read(&database).unwrap(), damaged, "nothing is lost");
    }
    fs::write(&database, good).unwrap();
    Server::start(&world).await;
}

/// Windows programs are also looked for where they install themselves, so git cannot be
/// hidden there. What is said without it is also tested in the git crate, on both systems.
#[cfg(unix)]
#[tokio::test]
async fn without_git_the_error_names_it() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    drop(server);
    world.uninstall("git");
    let server = Server::start(&world).await;
    let client = server.connect(&client.token).await.unwrap();
    let refused = client
        .refused(ThreadCreate {
            workspace: WorkspaceKind::Worktree,
            message: Some(message("hello")),
            ..thread_in(&project, ACP, PermissionMode::Supervised)
        })
        .await;
    assert!(
        refused.message.contains("git is not installed"),
        "{refused:?}"
    );

    // Work in the folder itself needs no git, only what compares files does.
    let thread = client
        .call(ThreadCreate {
            message: Some(message("hello")),
            ..thread_in(&project, ACP, PermissionMode::Supervised)
        })
        .await;
    client.follow(&thread.id).await;
    let turn = client.turn_end(&thread.id, 1).await;
    assert_eq!(turn.status, TurnStatus::Completed, "{turn:?}");
    let thread_id = thread.id.clone();
    let error = client.refused(GitStatusGet { thread_id }).await;
    assert!(error.message.contains("git is not installed"), "{error:?}");

    // A repository is not taken for a plain folder because git is missing today.
    let id = project.id.clone();
    client.call(ProjectRemove { id }).await;
    let path = project.path.clone();
    let trust = Some(UntrustedFolder {
        path: path.clone(),
        repository: None,
    });
    let error = client.refused(ProjectAdd { path, trust }).await;
    assert!(error.message.contains("git is not installed"), "{error:?}");

    let doctor = run(&world, &["doctor"]).await;
    let report = format!("{}{}", doctor.stdout, doctor.stderr);
    assert!(report.contains("git"), "{doctor:?}");
    assert!(!doctor.status.success(), "{doctor:?}");
}

#[tokio::test]
async fn an_agent_that_is_not_installed_is_named_in_its_turn() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let seen = client.read(|state| state.hello.settings.clone());
    let mut settings = seen.clone();
    let agent = settings.agents.get_mut(&AgentId::from(ACP)).unwrap();
    agent.command = "no-such-agent".into();
    let changes = SettingsPatch::between(&seen, &settings).unwrap();
    client.call(SettingsSave { changes }).await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("hello")),
            ..thread_in(&project, ACP, PermissionMode::Supervised)
        })
        .await;
    let id = &thread.id;
    client.follow(id).await;
    let turn = client.turn_end(id, 1).await;
    assert_eq!(turn.status, TurnStatus::Failed);
    let error = turn.error.unwrap();
    assert!(error.contains("no-such-agent is not installed"), "{error}");
    client
        .until("the settings to show it", |state| {
            let mut agents = state.hello.agents.iter();
            let agent = agents.find(|agent| agent.id.as_str() == ACP)?;
            matches!(agent.status, AgentStatus::Missing { .. }).then_some(())
        })
        .await;

    // Once it is there, the same thread works.
    world.set_up_agents(&client).await;
    client
        .call(MessageSend {
            thread_id: id.clone(),
            client_key: "again".into(),
            message: message("hello again"),
            delivery: Delivery::Queue,
        })
        .await;
    let turn = client.turn_end(id, 2).await;
    assert_eq!(turn.status, TurnStatus::Completed, "{turn:?}");
}
