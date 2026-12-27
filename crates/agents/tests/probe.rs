//! Probing agents without a conversation, against the fake agent and small scripts.
//! The real agents are in `tests/real.rs`, behind `#[ignore]`.

mod support;

use rustycrew_agents::{probe::probe, *};
use rustycrew_proto::*;
use std::time::{Duration, Instant};
use support::*;

fn launch(world: &World, driver: Driver, args: &[&str], env: &[(&str, &str)]) -> Launch {
    let mut launch = world.spec(driver, args).launch;
    launch.env.extend(
        env.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
    );
    launch
}

/// An executable script, for agents that say things the fake does not.
#[cfg(unix)]
fn script(world: &World, body: &str) -> String {
    let path = world.home.path().join("agent");
    let draft = path.with_extension("draft");
    std::fs::write(&draft, format!("#!/bin/sh\n{body}\n")).unwrap();
    // Not written by this process: a test that starts a program at the same time would
    // hold the file open for a moment, and Linux refuses to run a file open for writing.
    let mut install = std::process::Command::new("install");
    let made = install.args(["-m", "755"]).args([&draft, &path]).status();
    assert!(made.unwrap().success());
    path.to_string_lossy().into_owned()
}

/// The same through a `.cmd`, which is how npm installs an agent. Found without its ending.
#[cfg(windows)]
fn script(world: &World, body: &str) -> String {
    let path = world.home.path().join("agent");
    std::fs::write(path.with_extension("sh"), format!("{body}\n")).unwrap();
    let bash = rustycrew_platform::program::git_bash().expect("Git for Windows");
    let start = format!("@\"{}\" \"%~dp0agent.sh\"\r\n", bash.display());
    std::fs::write(path.with_extension("cmd"), start).unwrap();
    path.to_string_lossy().into_owned()
}

fn scripted(world: &World, driver: Driver, body: &str) -> Launch {
    Launch {
        driver,
        command: script(world, body),
        args: Vec::new(),
        env: Default::default(),
    }
}

#[tokio::test]
async fn an_acp_agent_tells_what_it_has_without_a_prompt() {
    let world = World::new();
    let found = probe(&launch(&world, Driver::Acp, &["acp"], &[])).await;
    assert_eq!(found.status, AgentStatus::Ready);
    assert_eq!(found.version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
    let ids: Vec<_> = found.models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["large", "small"]);
    assert_eq!(found.default_model.as_deref(), Some("large"));
    let names: Vec<_> = found
        .commands
        .iter()
        .map(|command| command.name.as_str())
        .collect();
    assert_eq!(names, ["compact", "review"]);
}

#[tokio::test]
async fn an_acp_agent_without_models_or_commands_is_still_ready() {
    let world = World::new();
    let launch = scripted(
        &world,
        Driver::Acp,
        r#"read line
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read line
echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s"}}'
read line"#,
    );
    let started = Instant::now();
    let found = probe(&launch).await;
    assert_eq!(found.status, AgentStatus::Ready);
    assert!(found.models.is_empty() && found.commands.is_empty() && found.version.is_none());
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "waiting for commands is brief"
    );
}

#[tokio::test]
async fn a_signed_out_acp_agent_says_how_to_sign_in() {
    let world = World::new();
    let found = probe(&launch(
        &world,
        Driver::Acp,
        &["acp"],
        &[("RUSTYCREW_FAKE_ACP", "auth")],
    ))
    .await;
    let AgentStatus::SignedOut { hint } = found.status else {
        panic!("{:?}", found.status);
    };
    assert!(hint.contains("Sign in to use the fake agent"), "{hint}");
    assert!(hint.contains("Log in with the fake agent"), "{hint}");
    assert!(found.models.is_empty());
}

#[tokio::test]
async fn an_agent_that_is_not_installed_is_missing_for_every_driver() {
    let world = World::new();
    for driver in [Driver::Claude, Driver::Codex, Driver::Acp] {
        let mut missing = launch(&world, driver, &[], &[]);
        missing.command = "/nonexistent/rustycrew-agent".to_owned();
        let found = probe(&missing).await;
        let AgentStatus::Missing { hint } = found.status else {
            panic!("{driver:?}: {:?}", found.status);
        };
        assert!(
            hint.contains("/nonexistent/rustycrew-agent") && hint.contains("PATH"),
            "{hint}"
        );
        assert!(found.version.is_none() && found.models.is_empty());
    }
}

#[tokio::test]
async fn other_protocol_versions_and_broken_agents_are_errors_in_words() {
    let world = World::new();
    let found = probe(&launch(
        &world,
        Driver::Acp,
        &["acp"],
        &[("RUSTYCREW_FAKE_ACP", "bad-version")],
    ))
    .await;
    let AgentStatus::Error { message } = found.status else {
        panic!("{:?}", found.status);
    };
    assert!(message.contains("version 2"), "{message}");

    for driver in [Driver::Claude, Driver::Codex, Driver::Acp] {
        let launch = scripted(&world, driver, "echo 'it went wrong: é' >&2; exit 3");
        let found = probe(&launch).await;
        let AgentStatus::Error { message } = found.status else {
            panic!("{driver:?}: {:?}", found.status);
        };
        assert!(
            message.contains(&exited_with(3)) && message.contains("it went wrong: é"),
            "{driver:?}: {message}"
        );
    }
}

#[tokio::test]
async fn an_agent_that_says_nothing_is_given_up_on_after_twenty_seconds() {
    let world = World::new();
    let launch = scripted(&world, Driver::Acp, "sleep 120");
    let started = Instant::now();
    let found = probe(&launch).await;
    let elapsed = started.elapsed();
    let AgentStatus::Error { message } = found.status else {
        panic!("{:?}", found.status);
    };
    assert!(
        message.contains("agent did not answer within 20 seconds"),
        "{message}"
    );
    assert!(
        elapsed >= Duration::from_secs(20) && elapsed < Duration::from_secs(25),
        "{elapsed:?}"
    );
}

#[tokio::test]
async fn an_agent_that_answers_part_of_it_keeps_what_it_said_when_time_runs_out() {
    let world = World::new();
    // Says hello and opens a session, then never lists anything and never ends.
    let launch = scripted(
        &world,
        Driver::Acp,
        r#"read line
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"name":"Slow","version":"9.9"}}}'
read line
sleep 120"#,
    );
    let found = probe(&launch).await;
    assert!(
        matches!(found.status, AgentStatus::Error { .. }),
        "{:?}",
        found.status
    );
    assert_eq!(
        found.version.as_deref(),
        Some("9.9"),
        "what it said before stays"
    );
}

#[tokio::test]
async fn claude_answers_to_initialize_alone() {
    let world = World::new();
    let found = probe(&launch(&world, Driver::Claude, &[], &[])).await;
    assert_eq!(found.status, AgentStatus::Ready);
    assert_eq!(found.version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
    assert!(!found.models.is_empty());
    assert!(found.default_model.is_some());
    assert!(!found.commands.is_empty());
    assert!(
        found
            .commands
            .iter()
            .all(|command| !command.name.starts_with('/'))
    );
    assert!(found.models.iter().all(|model| model.id != "default"));
    // No user message was ever sent: the fake keeps a transcript of those.
    let kept: Vec<_> = std::fs::read_dir(world.home.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(kept.is_empty(), "{kept:?}");
}

#[tokio::test]
async fn claude_signed_out_is_read_from_the_token_source_only() {
    let world = World::new();
    let reply = |account: &str| {
        format!(
            r#"read line
echo '{{"type":"control_response","response":{{"subtype":"success","request_id":"probe","response":{{"claude_code_version":"9.1.2","models":[],"commands":[],"account":{account}}}}}}}'
sleep 5"#
        )
    };
    let out = probe(&scripted(
        &world,
        Driver::Claude,
        &reply(r#"{"tokenSource":"none","apiProvider":"firstParty"}"#),
    ))
    .await;
    let AgentStatus::SignedOut { hint } = out.status else {
        panic!("{:?}", out.status);
    };
    assert!(hint.contains("claude auth login"), "{hint}");
    assert_eq!(out.version.as_deref(), Some("9.1.2"));
    for account in [
        r#"{"email":"a@b.c","subscriptionType":"max"}"#,
        r#"{"tokenSource":"ANTHROPIC_API_KEY"}"#,
        "null",
    ] {
        let found = probe(&scripted(&world, Driver::Claude, &reply(account))).await;
        assert_eq!(found.status, AgentStatus::Ready, "{account}");
    }
}

#[tokio::test]
async fn claude_refusing_to_start_is_an_error_with_its_reason() {
    let world = World::new();
    let launch = scripted(
        &world,
        Driver::Claude,
        r#"read line
echo 'not json at all'
echo '{"type":"control_response","response":{"subtype":"error","request_id":"other","error":"wrong request"}}'
echo '{"type":"control_response","response":{"subtype":"error","request_id":"probe","error":"No config é"}}'
sleep 5"#,
    );
    let found = probe(&launch).await;
    assert_eq!(
        found.status,
        AgentStatus::Error {
            message: "Claude Code refused to start: No config é".to_owned()
        }
    );
}

#[tokio::test]
async fn codex_is_asked_who_is_signed_in_and_which_models_exist() {
    let world = World::new();
    let found = probe(&launch(&world, Driver::Codex, &[], &[])).await;
    assert_eq!(found.status, AgentStatus::Ready);
    assert_eq!(found.version.as_deref(), Some("0.0.0"));
    let ids: Vec<_> = found.models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(
        ids,
        ["fake-large", "fake-small", "fake-xl"],
        "hidden models stay hidden"
    );
    assert_eq!(
        efforts(&found.models[2]),
        ["low", "medium", "xhigh"],
        "weakest first"
    );
    assert_eq!(found.default_model.as_deref(), Some("fake-large"));

    let signed_out = launch(
        &world,
        Driver::Codex,
        &[],
        &[("RUSTYCREW_FAKE_SIGNED_OUT", "1")],
    );
    let found = probe(&signed_out).await;
    let AgentStatus::SignedOut { hint } = found.status else {
        panic!("{:?}", found.status);
    };
    assert!(hint.contains("codex login"), "{hint}");
    assert!(found.models.is_empty());
}

#[tokio::test]
async fn an_agent_that_asks_us_something_during_the_probe_is_told_no() {
    let world = World::new();
    let launch = scripted(
        &world,
        Driver::Codex,
        r#"read line
echo '{"id":"a1","method":"item/commandExecution/requestApproval","params":{}}'
read answer
case "$answer" in *-32601*) ;; *) echo "unexpected: $answer" >&2; exit 9;; esac
echo '{"id":1,"result":{"userAgent":"x/1.2.3"}}'
read line
read line
echo '{"id":2,"result":{"account":{"type":"apiKey"},"requiresOpenaiAuth":false}}'
read line
echo '{"id":3,"result":{"data":[{"model":"m","displayName":"M","isDefault":true}],"nextCursor":null}}'
read line
echo '{"id":4,"error":{"code":-32601,"message":"Method not found"}}'
sleep 5"#,
    );
    let found = probe(&launch).await;
    assert_eq!(found.status, AgentStatus::Ready, "{:?}", found.status);
    assert_eq!(found.version.as_deref(), Some("1.2.3"));
    assert_eq!(found.models.len(), 1);
    assert_eq!(found.default_model.as_deref(), Some("m"));
}

#[tokio::test]
async fn the_default_is_the_one_the_user_set_in_the_program() {
    let world = World::new();
    for (driver, own, expected) in [
        (Driver::Claude, "house-x", "house-x"),
        (Driver::Claude, "small", "claude-fake-small"),
        (Driver::Codex, "house-x", "house-x"),
        (Driver::Codex, "fake-small", "fake-small"),
    ] {
        let env = [("RUSTYCREW_FAKE_MODEL", own)];
        let found = probe(&launch(&world, driver, &[], &env)).await;
        assert_eq!(found.status, AgentStatus::Ready, "{driver:?}");
        assert_eq!(found.default_model.as_deref(), Some(expected));
    }
}

#[tokio::test]
async fn an_older_claude_that_does_not_tell_its_settings_is_ready() {
    let world = World::new();
    let launch = scripted(
        &world,
        Driver::Claude,
        r#"read line
echo '{"type":"control_response","response":{"subtype":"success","request_id":"probe","response":{"models":[{"value":"default","resolvedModel":"claude-opus-5-6"},{"value":"opus","resolvedModel":"claude-opus-5-6"}]}}}'
read line
echo '{"type":"control_response","response":{"subtype":"error","request_id":"settings","error":"Unsupported"}}'
sleep 5"#,
    );
    let found = probe(&launch).await;
    assert_eq!(found.status, AgentStatus::Ready);
    assert_eq!(found.default_model.as_deref(), Some("claude-opus-5-6"));
}

#[tokio::test]
async fn many_probes_at_once_do_not_disturb_each_other() {
    let world = std::sync::Arc::new(World::new());
    let tasks: Vec<_> = (0..10)
        .map(|n| {
            let world = world.clone();
            tokio::spawn(async move {
                let driver = [Driver::Claude, Driver::Codex, Driver::Acp][n % 3];
                let args: &[&str] = if driver == Driver::Acp { &["acp"] } else { &[] };
                let found = probe(&launch(&world, driver, args, &[])).await;
                (driver, found.status, found.models.len())
            })
        })
        .collect();
    for task in tasks {
        let (driver, status, models) = task.await.unwrap();
        assert_eq!(status, AgentStatus::Ready, "{driver:?}");
        assert!(models >= 2, "{driver:?}");
    }
}

#[tokio::test]
async fn ultracode_is_offered_for_the_claude_models_that_have_it() {
    let world = World::new();
    let found = probe(&launch(&world, Driver::Claude, &[], &[])).await;
    assert_eq!(found.status, AgentStatus::Ready);
    let has = |id: &str| {
        let model = found.models.iter().find(|model| model.id == id).unwrap();
        let mut options = model.options.iter();
        options.any(|option| option.id == ModelOption::ULTRACODE)
    };
    // The model of the account does not reach `xhigh`: it was asked with one that does.
    assert!(has("claude-fake-deep"), "{:?}", found.models);
    assert!(!has("claude-fake-large"));
    assert!(!has("claude-fake-small"));

    for off in ["RUSTYCREW_FAKE_OLD", "RUSTYCREW_FAKE_NO_ULTRACODE"] {
        let found = probe(&launch(&world, Driver::Claude, &[], &[(off, "1")])).await;
        let mut options = found.models.iter().flat_map(|model| &model.options);
        assert!(
            !options.any(|option| option.id == ModelOption::ULTRACODE),
            "{off}"
        );
    }
}
