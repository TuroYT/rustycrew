//! MCP servers and skills of the settings, as the agent of a thread gets them.

use super::*;

fn answer(view: &ThreadView) -> String {
    said(view)
        .last()
        .map(|text| (*text).to_owned())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_change_of_the_servers_applies_from_the_next_message() {
    let world = World::new().await;
    let account = world.dir.path().join("account");
    std::fs::create_dir(&account).unwrap();
    std::fs::write(
        account.join(".claude.json"),
        r#"{"mcpServers":{"old":{"command":"x"},"same":{"command":"own"}}}"#,
    )
    .unwrap();
    let folder = account.to_str().unwrap().to_owned();
    world
        .set(|settings| {
            let fake = settings.agents.get_mut(&AgentId::new("fake")).unwrap();
            fake.env.insert("CLAUDE_CONFIG_DIR".into(), folder);
        })
        .await;
    let id = world.start("status").await;
    world.settled(&id).await;
    let plain = answer(&world.view(&id).await);
    assert!(plain.ends_with("turn=1"), "{plain}");

    let server = |command: &str| McpServer {
        command: command.into(),
        args: vec!["--key=s3cret".into()],
        ..McpServer::default()
    };
    world
        .set(|settings| {
            settings.mcp_servers.insert("docs".into(), server("npx"));
            settings.mcp_servers.insert("same".into(), server("ours"));
            let fake = settings.agents.get_mut(&AgentId::new("fake")).unwrap();
            fake.mcp_off = vec!["old".into(), "gone".into()];
            fake.skills_off = vec!["review".into()];
        })
        .await;
    let view = world.turn(&id, "status").await;
    // The conversation goes on, and the agent's own server of the same name is left to it.
    let told = answer(&view);
    assert!(
        told.ends_with("turn=2 docs=[npx --key=s3cret] without=old without=gone skill-off=review"),
        "{told}"
    );

    world
        .set(|settings| {
            settings.mcp_servers.get_mut("docs").unwrap().enabled = false;
            let fake = settings.agents.get_mut(&AgentId::new("fake")).unwrap();
            (fake.mcp_off, fake.skills_off) = Default::default();
        })
        .await;
    let told = answer(&world.turn(&id, "status").await);
    assert!(told.ends_with("turn=3"), "{told}");
}
