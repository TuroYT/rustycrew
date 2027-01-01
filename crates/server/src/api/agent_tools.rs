//! `AgentToolsGet`: the MCP servers and the skills that an agent starts with, and which of them the
//! settings keep from it.

use super::{Reply, existing_project, not_found, paths, skills, workspace};
use crate::{Shared, catalog, tooling, util::internal};
use rustycrew_agents::Launch;
use rustycrew_proto::{rpc::AgentToolsGet, *};
use std::path::Path;

pub async fn get(app: &Shared, call: AgentToolsGet) -> Reply<AgentTools> {
    let settings = app.store.settings().await.map_err(internal)?;
    let mut all = catalog::described(&settings).into_iter();
    let Some((agent, launch)) = all.find(|(id, _)| *id == call.agent) else {
        return Err(not_found("This agent is no longer in the settings."));
    };
    let folder = match &call.project_id {
        None => None,
        Some(id) => {
            let project = existing_project(app, id).await?;
            Some(workspace::canonical_folder(&project.path).await?)
        }
    };
    let home = paths::home()?;
    tokio::task::spawn_blocking(move || {
        describe(&settings, &agent, &launch, &home, folder.as_deref())
    })
    .await
    .map_err(internal)
}

fn describe(
    settings: &Settings,
    agent: &AgentId,
    launch: &Launch,
    home: &Path,
    folder: Option<&Path>,
) -> AgentTools {
    let entry = settings.agents.get(agent).cloned().unwrap_or_default();
    let own = tooling::read(launch, home, folder);
    let mut servers: Vec<ToolServer> = own
        .servers
        .into_iter()
        .map(|server| ToolServer {
            off: entry.mcp_off.contains(&server.name),
            can_switch: plain_mcp_name(&server.name),
            name: server.name,
            origin: server.origin,
            remote: server.remote,
        })
        .collect();
    for (name, server) in settings.mcp_servers.iter().filter(|(_, one)| one.enabled) {
        // The agent's own one of this name is used.
        if !servers.iter().any(|known| known.name == *name) {
            servers.push(ToolServer {
                name: name.clone(),
                origin: ToolOrigin::Here,
                remote: !server.url.is_empty(),
                off: entry.mcp_off.contains(name),
                can_switch: true,
            });
        }
    }
    let skills = skills::of_entry(agent, launch, home, folder).into_iter();
    let skills = skills.map(|skill| {
        let key = skills::key(launch.driver, &skill);
        ToolSkill {
            off: key
                .as_ref()
                .is_some_and(|key| entry.skills_off.contains(key)),
            key,
            skill,
        }
    });
    AgentTools {
        servers,
        skills: skills.collect(),
        problems: own.problems,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::harness::*;
    use rustycrew_proto::rpc::SkillsList;

    #[tokio::test]
    async fn the_tools_of_an_agent_are_listed_and_turned_off() {
        let world = World::new().await;
        let account = world.dir.path().join("account");
        let skill = |folder: &Path, name: &str| {
            let folder = folder.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            // The name inside differs from the folder, which Claude Code goes by.
            let text = format!("---\nname: {name}-name\n---\n");
            std::fs::write(folder.join("SKILL.md"), text).unwrap();
        };
        skill(&account.join("skills"), "mine");
        skill(
            &Path::new(&world.project.path).join(".claude/skills"),
            "ours",
        );
        std::fs::write(
            account.join(".claude.json"),
            r#"{"mcpServers":{"old":{"command":"x","args":["s3cret"]},"with.dot":{"url":"https://s3cret"}}}"#,
        )
        .unwrap();
        let mut settings = world.app.store.settings().await.unwrap();
        settings.agents.insert(
            "work".into(),
            AgentSettings {
                driver: Some(Driver::Claude),
                command: "missing-program".into(),
                env: [("CLAUDE_CONFIG_DIR".into(), account.to_str().unwrap().into())].into(),
                ..AgentSettings::default()
            },
        );
        for name in ["docs", "old"] {
            let server = McpServer {
                command: "npx".into(),
                ..McpServer::default()
            };
            settings.mcp_servers.insert(name.into(), server);
        }
        world.save(settings.clone()).await.unwrap();
        let get = |project: bool| {
            world.call(AgentToolsGet {
                agent: "work".into(),
                project_id: project.then(|| world.project.id.clone()),
            })
        };
        let tools = get(true).await.unwrap();
        let servers: Vec<_> = tools
            .servers
            .iter()
            .map(|s| (s.name.as_str(), s.origin))
            .collect();
        assert_eq!(
            servers,
            [
                ("old", ToolOrigin::Personal),
                ("with.dot", ToolOrigin::Personal),
                ("docs", ToolOrigin::Here),
            ]
        );
        assert!(!tools.servers[1].can_switch && tools.servers[1].remote);
        assert!(!format!("{tools:?}").contains("s3cret"));
        let keys: Vec<_> = tools
            .skills
            .iter()
            .map(|s| s.key.as_deref().unwrap())
            .collect();
        assert_eq!(keys, ["ours", "mine"]);
        assert_eq!(get(false).await.unwrap().skills.len(), 1);

        let entry = settings.agents.get_mut(&AgentId::new("work")).unwrap();
        entry.mcp_off = vec!["old".into()];
        entry.skills_off = vec!["mine".into()];
        world.save(settings).await.unwrap();
        let tools = get(true).await.unwrap();
        assert!(tools.servers[0].off && !tools.servers[2].off);
        assert!(!tools.skills[0].off && tools.skills[1].off);
        // The composer does not offer what the agent starts without.
        let call = SkillsList {
            project_id: world.project.id.clone(),
            agent: Some("work".into()),
        };
        let names: Vec<_> = world
            .call(call)
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["ours-name"]);

        let gone = AgentToolsGet {
            agent: "gone".into(),
            project_id: None,
        };
        assert_eq!(
            world.call(gone).await.unwrap_err().code,
            ErrorCode::NotFound
        );
    }

    #[tokio::test]
    async fn servers_that_cannot_work_are_refused() {
        let world = World::new().await;
        let stored = world.app.store.settings().await.unwrap();
        let save = |name: &str, change: &dyn Fn(&mut McpServer)| {
            let mut server = McpServer {
                command: "npx".into(),
                ..McpServer::default()
            };
            change(&mut server);
            let mut settings = stored.clone();
            settings.mcp_servers.insert(name.to_owned(), server);
            world.save(settings)
        };
        let pair = |name: &str, value: &str| [(name.to_owned(), value.to_owned())].into();
        assert!(save("docs", &|_| {}).await.is_ok());
        assert!(
            save("docs", &|s| s.env = pair("API_KEY", "x"))
                .await
                .is_ok()
        );
        for name in ["", "Docs", "a.b", "rustycrew"] {
            assert_eq!(
                save(name, &|_| {}).await.unwrap_err().code,
                ErrorCode::Invalid,
                "{name:?}"
            );
        }
        let web = |s: &mut McpServer, url: &str| {
            s.command.clear();
            s.url = url.into();
        };
        assert!(
            save("web", &|s| web(s, "https://example.com/mcp"))
                .await
                .is_ok()
        );
        let bad: [&dyn Fn(&mut McpServer); 10] = [
            &|s| s.command.clear(),
            &|s| s.command = "a\0b".into(),
            &|s| s.args = vec![String::new(); 65],
            &|s| s.env = pair("A B", "x"),
            &|s| s.url = "https://example.com".into(),
            &|s| web(s, "file:///etc/passwd"),
            &|s| web(s, "https://user:pass@example.com"),
            &|s| web(s, "example.com"),
            &|s| {
                web(s, "https://example.com");
                s.headers = pair("X Key", "x");
            },
            &|s| {
                web(s, "https://example.com");
                s.headers = pair("X-Key", "a\r\nb: c");
            },
        ];
        for (at, change) in bad.into_iter().enumerate() {
            assert_eq!(
                save("bad", change).await.unwrap_err().code,
                ErrorCode::Invalid,
                "{at}"
            );
        }
    }
}
