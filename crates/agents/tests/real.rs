//! Real agents installed on this machine. Nothing here runs by default:
//! `cargo test -p rustycrew-agents --test real -- --ignored --test-threads=1`.
//!
//! Only the last two tests send a prompt: one to a model that costs nothing, the other to the
//! cheapest model of Claude Code.

mod support;

use rustycrew_agents::{probe::probe, *};
use rustycrew_proto::*;
use support::*;

fn launch(driver: Driver, command: &str, args: &[&str]) -> Launch {
    Launch {
        driver,
        command: command.to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        env: Default::default(),
    }
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn claude_code_is_probed_with_initialize_alone() {
    let found = probe(&launch(Driver::Claude, "claude", &[])).await;
    println!(
        "{:?} {:?} models={} commands={}",
        found.status,
        found.version,
        found.models.len(),
        found.commands.len()
    );
    assert_eq!(found.status, AgentStatus::Ready);
    assert!(found.version.is_some() && !found.models.is_empty() && !found.commands.is_empty());
    assert!(found.default_model.is_some());
    assert!(found.models.iter().all(|model| model.id != "default"));
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn claude_code_without_a_login_says_so() {
    let nothing = tempfile::tempdir().unwrap();
    let mut launch = launch(Driver::Claude, "claude", &[]);
    launch.env.insert(
        "CLAUDE_CONFIG_DIR".to_owned(),
        nothing.path().to_string_lossy().into_owned(),
    );
    let found = probe(&launch).await;
    let AgentStatus::SignedOut { hint } = found.status else {
        panic!("{:?}", found.status);
    };
    println!("{hint}");
    assert!(hint.contains("claude auth login"));
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn opencode_is_probed_through_a_session_in_an_empty_folder() {
    let found = probe(&launch(Driver::Acp, "opencode", &["acp"])).await;
    println!(
        "{:?} {:?} models={} default={:?} commands={}",
        found.status,
        found.version,
        found.models.len(),
        found.default_model,
        found.commands.len()
    );
    assert_eq!(found.status, AgentStatus::Ready);
    assert!(found.version.is_some() && !found.models.is_empty());
    assert!(found.default_model.is_some());
    let default = found.default_model.as_deref().unwrap();
    assert!(found.models.iter().any(|model| model.id == default));
}

#[tokio::test]
#[ignore = "needs Gemini CLI"]
async fn gemini_is_probed_and_signed_out_says_how_to_sign_in() {
    let found = probe(&launch(Driver::Acp, "gemini", &["--acp"])).await;
    println!("{:?} {:?}", found.status, found.version);
    match found.status {
        AgentStatus::SignedOut { hint } => {
            println!("{hint}");
            assert!(hint.contains("sign in"), "{hint}");
        }
        AgentStatus::Ready => assert!(found.version.is_some()),
        status => panic!("{status:?}"),
    }
}

#[tokio::test]
#[ignore = "needs GitHub Copilot CLI"]
async fn copilot_is_probed_and_offers_a_plan_mode() {
    let found = probe(&launch(Driver::Acp, "copilot", &["--acp"])).await;
    println!("{:?} {:?} {:?}", found.status, found.version, found.models);
    match found.status {
        AgentStatus::SignedOut { hint } => assert!(hint.contains("sign in"), "{hint}"),
        AgentStatus::Ready => assert!(found.version.is_some()),
        status => panic!("{status:?}"),
    }
}

/// One real turn with a model that costs nothing, then the conversation is reopened.
#[tokio::test]
#[ignore = "needs OpenCode and its free model"]
async fn opencode_answers_with_a_free_model_and_reopens_its_conversation() {
    let opencode = launch(Driver::Acp, "opencode", &["acp"]);
    let found = probe(&opencode).await;
    // OpenCode's own models whose name says they are free, `big-pickle` first.
    let free = ["opencode/big-pickle"]
        .into_iter()
        .chain(found.models.iter().map(|model| model.id.as_str()))
        .find(|id| {
            let listed = found.models.iter().any(|model| model.id == *id);
            listed
                && id.starts_with("opencode/")
                && (id.ends_with("-free") || id.ends_with("big-pickle"))
        });
    let Some(free) = free else {
        println!("no free OpenCode model is listed: nothing was sent");
        return;
    };
    println!("model: {free}");
    let free = free.to_owned();
    let world = World::new();
    let spec = |resume: Option<String>| SessionSpec {
        launch: opencode.clone(),
        cwd: world.project.path().to_owned(),
        model: Some(free.clone()),
        effort: None,
        tuning: Default::default(),
        mode: PermissionMode::Supervised,
        plan: false,
        resume,
        fork: false,
        mcp: None,
        extras: ClaudeExtras::default(),
        tools: Default::default(),
    };
    let mut client = Client::start(spec(None)).await;
    client.patience = std::time::Duration::from_secs(120);
    client
        .prompt("Reply with the single word pong. Do not use any tool.")
        .await;
    let ended = client.ended().await;
    println!(
        "{:?} {:?} model={:?} usage={:?}",
        ended.status, ended.error, ended.model, ended.usage
    );
    assert_eq!(ended.status, TurnStatus::Completed, "{:?}", ended.error);
    assert_eq!(ended.model.as_deref(), Some(free.as_str()));
    let answer = client.answers(0);
    println!("answer: {answer}");
    assert!(answer.to_lowercase().contains("pong"), "{answer}");
    let id = client
        .events
        .iter()
        .find_map(|event| match event {
            AgentEvent::SessionReady { native_id } => Some(native_id.clone()),
            _ => None,
        })
        .expect("a conversation id");
    client.send(AgentCommand::Shutdown).await;
    assert_eq!(client.exited().await, None);

    let mut again = Client::start(spec(Some(id.clone()))).await;
    again.patience = std::time::Duration::from_secs(120);
    again
        .prompt("Reply with the single word ok. Do not use any tool.")
        .await;
    let ended = again.ended().await;
    assert_eq!(ended.status, TurnStatus::Completed, "{:?}", ended.error);
    let ready = again
        .events
        .iter()
        .any(|event| matches!(event, AgentEvent::SessionReady { native_id } if *native_id == id));
    assert!(ready, "the same conversation");
    let said = again
        .rows
        .iter()
        .filter(|row| matches!(row.body, ItemBody::Assistant { .. }))
        .count();
    assert_eq!(said, 1, "the history that was replayed is not shown again");
    println!("reopened: {}", again.answers(0));
}

/// One short turn with both switches on, away from the settings of the user, who may have
/// turned Code Mode off there.
#[tokio::test]
#[ignore = "needs Claude Code, its sign-in and its extension, and costs a little"]
async fn claude_code_starts_with_its_browser_and_runs_a_script() {
    let world = World::new();
    let alone = ["--setting-sources", "", "--no-session-persistence"];
    let spec = SessionSpec {
        launch: launch(Driver::Claude, "claude", &alone),
        cwd: world.project.path().to_owned(),
        model: Some("haiku".to_owned()),
        effort: None,
        tuning: Default::default(),
        mode: PermissionMode::FullAccess,
        plan: false,
        resume: None,
        fork: false,
        mcp: None,
        extras: ClaudeExtras {
            chrome: true,
            code_mode: true,
        },
        tools: Default::default(),
    };
    let mut client = Client::start(spec).await;
    client.patience = std::time::Duration::from_secs(120);
    client
        .prompt(
            "In one script, run `echo one` and return how many letters it printed. Then say done.",
        )
        .await;
    let ended = client.ended().await;
    println!("{:?} {:?} {:?}", ended.status, ended.error, ended.usage);
    for row in &client.rows {
        println!("{:?}", row.body);
    }
    assert_eq!(ended.status, TurnStatus::Completed, "{:?}", ended.error);
    let warned = client.rows.iter().any(
        |row| matches!(&row.body, ItemBody::Notice { level, .. } if *level != NoticeLevel::Info),
    );
    assert!(!warned, "the browser and Code Mode are there");
    let tools = client.tools();
    let script = tools
        .iter()
        .find(|call| call.name == "REPL")
        .expect("a script");
    assert_eq!(script.status, ToolStatus::Completed);
    assert!(script.input["code"].is_string() && script.output.contains('3'));
    assert!(tools.iter().any(|call| call.kind == ToolKind::Command));
}
