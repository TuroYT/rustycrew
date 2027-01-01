//! The MCP servers and skills that an agent starts with. Those of the settings are given to it for
//! each session. Its own files are read to know what is there, and never written.

use crate::{
    api::{paths, trust::repository_of},
    util::internal,
};
use rustycrew_agents::{Launch, Reach, ServerSpec, Tooling, history::account_folder};
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::*;
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

/// Claude Code keeps more than its settings in one file, which grows with use.
const MAX_FILE: u64 = 32 * 1024 * 1024;

/// A server that the agent's own files set up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Own {
    pub name: String,
    pub origin: ToolOrigin,
    pub remote: bool,
}

/// What the agent's own files say.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct OwnTools {
    /// Each name once.
    pub servers: Vec<Own>,
    /// Names in files that the agent may read or not.
    elsewhere: Vec<Own>,
    /// The rules about skills in the configuration of Codex.
    skill_rules: Vec<Value>,
    pub problems: Vec<String>,
}

/// What to start the agent with in this folder.
pub(crate) async fn of(
    settings: &Settings,
    agent: &AgentId,
    launch: &Launch,
    folder: &Path,
) -> Result<Tooling, RpcError> {
    let entry = settings.agents.get(agent).cloned().unwrap_or_default();
    if settings.mcp_servers.is_empty() && entry.mcp_off.is_empty() && entry.skills_off.is_empty() {
        return Ok(Tooling::default());
    }
    let driver = launch.driver;
    let (launch, folder, home) = (launch.clone(), folder.to_owned(), paths::home()?);
    let own = tokio::task::spawn_blocking(move || read(&launch, &home, Some(&folder)));
    let own = own.await.map_err(internal)?;
    Ok(choose(settings, &entry, driver, own))
}

fn choose(settings: &Settings, entry: &AgentSettings, driver: Driver, own: OwnTools) -> Tooling {
    let is_own = |name: &str| own.servers.iter().any(|server| server.name == name);
    let known = |name: &str| {
        let mut all = own.servers.iter().chain(&own.elsewhere);
        all.find(|server| server.name == name)
    };
    let is_off = |name: &String| entry.mcp_off.contains(name);
    let servers = settings.mcp_servers.iter();
    Tooling {
        // What the user wrote for the agent itself wins over what is for all of them.
        servers: servers
            .filter(|(name, server)| server.enabled && !is_off(name) && !is_own(name))
            .map(|(name, server)| ServerSpec {
                name: name.clone(),
                how: reach(server),
            })
            .collect(),
        // Claude Code goes by the name, so a server that was not found here stays off too. Codex
        // refuses a rule about a server that it does not know.
        servers_off: entry
            .mcp_off
            .iter()
            .filter(|name| {
                plain_mcp_name(name) && (driver == Driver::Claude || known(name).is_some())
            })
            .cloned()
            .collect(),
        project_servers_off: entry
            .mcp_off
            .iter()
            .filter_map(|name| known(name))
            .filter(|server| server.origin == ToolOrigin::Project)
            .map(|server| (server.name.clone(), server.remote))
            .collect(),
        warnings: still_on(entry, driver, &own).into_iter().collect(),
        skill_rules: match entry.skills_off.is_empty() {
            true => Vec::new(),
            false => own.skill_rules,
        },
        skills_off: entry.skills_off.clone(),
    }
}

/// What to say when servers that were turned off may start all the same.
fn still_on(entry: &AgentSettings, driver: Driver, own: &OwnTools) -> Option<String> {
    let unread = driver == Driver::Codex && !own.problems.is_empty() && !entry.mcp_off.is_empty();
    unread.then(|| {
        format!(
            "MCP servers that you turned off may still start, because RustyCrew could not read a file of Codex. {}",
            own.problems.join(" ")
        )
    })
}

fn reach(server: &McpServer) -> Reach {
    if server.url.is_empty() {
        Reach::Program {
            command: server.command.clone(),
            args: server.args.clone(),
            env: server.env.clone(),
        }
    } else {
        Reach::Http {
            url: server.url.clone(),
            headers: server.headers.clone(),
        }
    }
}

/// Reads the files of an agent. `folder` is where it works, when that is known.
pub(crate) fn read(launch: &Launch, home: &Path, folder: Option<&Path>) -> OwnTools {
    let mut found = OwnTools::default();
    let account = account_folder(launch.driver).and_then(|(variable, _)| {
        let named = launch.env.get(variable).map(PathBuf::from);
        let named = named.or_else(|| std::env::var_os(variable).map(PathBuf::from));
        named.filter(|path| path.is_absolute())
    });
    match launch.driver {
        Driver::Claude => {
            // Beside the folder of the account, but inside one that was chosen.
            let file = account.as_deref().unwrap_or(home).join(".claude.json");
            let personal = found.json(&file);
            if let Some(folder) = folder {
                // Those that the user keeps for the project win, under the name of the main folder
                // of its repository. Then those of each folder around this one, the nearest first.
                let folder = real(folder);
                let main = repository_of(&folder).map(|(_, main)| main);
                for name in names_of(main.as_deref().unwrap_or(&folder)) {
                    let own = &personal["projects"][&name]["mcpServers"];
                    found.add(own, ToolOrigin::Project);
                }
                for folder in folder.ancestors() {
                    let shared = found.json(&folder.join(".mcp.json"));
                    found.add(&shared["mcpServers"], ToolOrigin::Project);
                }
            }
            found.add(&personal["mcpServers"], ToolOrigin::Personal);
        }
        Driver::Codex => {
            let account = account.unwrap_or_else(|| home.join(".codex"));
            let personal = found.toml(&account.join("config.toml"));
            // First, as Codex reads these everywhere and may leave out those of a project.
            found.add(&personal["mcp_servers"], ToolOrigin::Personal);
            if let Some(folder) = folder {
                let (folder, account) = (real(folder), real(&account.join("config.toml")));
                let repository = repository_of(&folder);
                let root = repository.as_ref().map_or(&folder, |(root, _)| root);
                for at in folder.ancestors().take_while(|at| at.starts_with(root)) {
                    // The account is no project, even when the home is a repository.
                    let file = at.join(".codex/config.toml");
                    if real(&file) != account {
                        let shared = found.toml(&file);
                        found.add(&shared["mcp_servers"], ToolOrigin::Project);
                    }
                }
                if let Some((_, main)) = repository.as_ref().filter(|(root, main)| root != main) {
                    let shared = found.toml(&main.join(".codex/config.toml"));
                    found.elsewhere = servers_in(&shared["mcp_servers"], ToolOrigin::Project);
                }
            }
            let rules = personal["skills"]["config"].as_array();
            found.skill_rules = rules.cloned().unwrap_or_default();
        }
        Driver::Acp | Driver::Unknown => {}
    }
    found
}

fn real(folder: &Path) -> PathBuf {
    canonicalize(folder).unwrap_or_else(|_| folder.to_owned())
}

/// How Claude Code may have written down a folder.
fn names_of(folder: &Path) -> HashSet<String> {
    let path = folder.to_string_lossy().into_owned();
    [path.replace('\\', "/"), path].into()
}

fn servers_in(servers: &Value, origin: ToolOrigin) -> Vec<Own> {
    let servers = servers.as_object().into_iter().flatten();
    servers
        .map(|(name, server)| Own {
            name: name.clone(),
            origin,
            remote: server["url"].is_string(),
        })
        .collect()
}

impl OwnTools {
    fn add(&mut self, servers: &Value, origin: ToolOrigin) {
        for server in servers_in(servers, origin) {
            if !self.servers.iter().any(|known| known.name == server.name) {
                self.servers.push(server);
            }
        }
    }

    fn json(&mut self, path: &Path) -> Value {
        self.parse(path, |text| {
            serde_json::from_str(text).map_err(|error| place(error.line()))
        })
    }

    fn toml(&mut self, path: &Path) -> Value {
        self.parse(path, |text| {
            toml::from_str(text).map_err(|error: toml::de::Error| {
                let start = error.span().map_or(0, |span| span.start);
                place(
                    1 + text
                        .bytes()
                        .take(start)
                        .filter(|byte| *byte == b'\n')
                        .count(),
                )
            })
        })
    }

    /// An error says where and never what: such a file holds keys.
    fn parse(&mut self, path: &Path, parse: impl Fn(&str) -> Result<Value, String>) -> Value {
        match read_text(path) {
            Ok(None) => return Value::Null,
            Ok(Some(text)) => match parse(text.trim_start_matches('\u{feff}')) {
                Ok(value) => return value,
                Err(problem) => self.problem(path, &problem),
            },
            Err(problem) => self.problem(path, &problem),
        }
        Value::Null
    }

    fn problem(&mut self, path: &Path, problem: &str) {
        self.problems.push(format!("{}: {problem}", path.display()));
    }
}

fn place(line: usize) -> String {
    format!("line {line} cannot be read.")
}

/// `None` when there is no such file. Anything but a file, such as a pipe that a project put there,
/// is not opened.
fn read_text(path: &Path) -> Result<Option<String>, String> {
    let explain = |error: std::io::Error| error.to_string();
    let about = match std::fs::metadata(path) {
        Ok(about) => about,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        Err(error) => return Err(explain(error)),
    };
    if !about.is_file() {
        return Err("This is not a file.".into());
    }
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(explain)?;
    let read = file.take(MAX_FILE + 1).read_to_end(&mut bytes);
    if read.map_err(explain)? as u64 > MAX_FILE {
        return Err("The file is too large.".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "The file is not text in UTF-8.".to_owned())?;
    // Claude Code makes the file before it has something to write.
    Ok(Some(text).filter(|text| !text.trim().is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    struct Place {
        dir: tempfile::TempDir,
    }

    impl Place {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("project")).unwrap();
            Self { dir }
        }
        fn project(&self) -> PathBuf {
            self.dir.path().join("project")
        }
        fn put(&self, file: &str, text: &str) {
            let path = self.dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        /// An account in the folder `account`, whatever the variables of the test run say.
        fn launch(&self, driver: Driver) -> Launch {
            let folder = self.dir.path().join("account");
            let folder = folder.to_string_lossy().into_owned();
            let variable = account_folder(driver).map(|(variable, _)| variable);
            let env = variable.map(|variable| (variable.to_owned(), folder));
            Launch {
                driver,
                command: "x".into(),
                args: Vec::new(),
                env: env.into_iter().collect(),
            }
        }
        fn read(&self, driver: Driver) -> OwnTools {
            read(&self.launch(driver), self.dir.path(), Some(&self.project()))
        }
    }

    fn list(found: &OwnTools) -> Vec<(&str, ToolOrigin, bool)> {
        let servers = found.servers.iter();
        servers
            .map(|one| (one.name.as_str(), one.origin, one.remote))
            .collect()
    }

    #[test]
    fn claude_code_has_servers_in_three_places() {
        use ToolOrigin::{Personal, Project};
        let place = Place::new();
        assert_eq!(place.read(Driver::Claude), OwnTools::default());
        let project = real(&place.project()).to_string_lossy().into_owned();
        let personal = json!({
            "mcpServers": { "a": { "command": "x", "env": { "K": "s3cret" } }, "both": { "url": "https://x" } },
            "projects": {
                project: { "mcpServers": { "kept": { "command": "y" } } },
                "/other": { "mcpServers": { "elsewhere": {} } },
            },
        });
        place.put("account/.claude.json", &personal.to_string());
        place.put(
            "project/.mcp.json",
            r#"{"mcpServers":{"both":{"command":"z"}}}"#,
        );
        let found = place.read(Driver::Claude);
        assert_eq!(
            list(&found),
            [
                ("kept", Project, false),
                ("both", Project, false),
                ("a", Personal, false)
            ]
        );
        assert!(!format!("{found:?}").contains("s3cret"));
        let everywhere = read(&place.launch(Driver::Claude), place.dir.path(), None);
        assert_eq!(
            list(&everywhere),
            [("a", Personal, false), ("both", Personal, true)]
        );
    }

    #[test]
    fn codex_has_servers_and_rules_in_toml() {
        use ToolOrigin::{Personal, Project};
        let place = Place::new();
        place.put(
            "account/config.toml",
            "model = \"x\"\n[mcp_servers.docs]\ncommand = \"npx\"\n[mcp_servers.\"with.dot\"]\nurl = \"https://x\"\n\n[[skills.config]]\npath = \"/s/SKILL.md\"\nenabled = false\n",
        );
        place.put(
            "project/.codex/config.toml",
            "[mcp_servers.near]\ncommand = \"y\"\n",
        );
        let found = place.read(Driver::Codex);
        assert_eq!(
            list(&found),
            [
                ("docs", Personal, false),
                ("with.dot", Personal, true),
                ("near", Project, false)
            ]
        );
        assert_eq!(
            found.skill_rules,
            [json!({ "path": "/s/SKILL.md", "enabled": false })]
        );
        assert!(found.problems.is_empty());
    }

    #[test]
    fn a_broken_file_is_named_without_its_content() {
        let place = Place::new();
        place.put("account/.claude.json", "{\n \"key\": s3cret }");
        place.put("account/config.toml", "a = 1\nkey = s3cret\n");
        place.put("project/.mcp.json", r#"{"mcpServers":{"ok":{}}}"#);
        for (driver, servers) in [(Driver::Claude, 1), (Driver::Codex, 0)] {
            let found = place.read(driver);
            assert_eq!(found.servers.len(), servers);
            let [problem] = &found.problems[..] else {
                panic!("{:?}", found.problems);
            };
            assert!(
                problem.contains("line 2") && !problem.contains("s3cret"),
                "{problem}"
            );
        }
        // Empty, not text, not an object, not a file.
        for (content, problems) in [
            (&b""[..], 0),
            (b" \n", 0),
            (b"\xff\xfe", 1),
            (b"[]", 0),
            (b"3", 0),
        ] {
            std::fs::write(place.dir.path().join("account/.claude.json"), content).unwrap();
            assert_eq!(
                place.read(Driver::Claude).problems.len(),
                problems,
                "{content:?}"
            );
        }
        std::fs::remove_file(place.dir.path().join("account/.claude.json")).unwrap();
        std::fs::create_dir(place.dir.path().join("account/.claude.json")).unwrap();
        assert!(place.read(Driver::Claude).problems[0].contains("not a file"));
    }

    #[test]
    fn the_agents_own_servers_win_and_what_is_off_stays_out() {
        let program = |enabled| McpServer {
            enabled,
            command: "npx".into(),
            ..McpServer::default()
        };
        let servers = BTreeMap::from([
            ("docs".to_owned(), program(true)),
            ("idle".to_owned(), program(false)),
            ("not-here".to_owned(), program(true)),
            ("twice".to_owned(), program(true)),
            (
                "web".to_owned(),
                McpServer {
                    url: "https://x".into(),
                    ..program(true)
                },
            ),
        ]);
        let settings = Settings {
            mcp_servers: servers,
            ..Settings::default()
        };
        let own = |name: &str| Own {
            name: name.into(),
            origin: ToolOrigin::Personal,
            remote: false,
        };
        let own = OwnTools {
            servers: vec![own("twice"), own("old"), own("with.dot")],
            skill_rules: vec![json!(1)],
            ..OwnTools::default()
        };
        let mut entry = AgentSettings {
            mcp_off: ["not-here", "old", "with.dot", "gone"]
                .map(str::to_owned)
                .into(),
            ..AgentSettings::default()
        };
        let chosen = choose(&settings, &entry, Driver::Codex, own.clone());
        let names: Vec<&str> = chosen.servers.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(names, ["docs", "web"]);
        assert!(matches!(&chosen.servers[1].how, Reach::Http { url, .. } if url == "https://x"));
        assert_eq!(chosen.servers_off, ["old"], "Codex refuses the others");
        assert!(chosen.project_servers_off.is_empty() && chosen.warnings.is_empty());
        assert!(chosen.skill_rules.is_empty(), "nothing to replace them");
        entry.skills_off = vec!["review".into()];
        let chosen = choose(&settings, &entry, Driver::Codex, own.clone());
        assert_eq!((chosen.skills_off.len(), chosen.skill_rules.len()), (1, 1));
        // Claude Code is told every name, found or not.
        let chosen = choose(&settings, &entry, Driver::Claude, own);
        assert_eq!(chosen.servers_off, ["not-here", "old", "gone"]);
    }

    fn off(names: &[&str]) -> AgentSettings {
        AgentSettings {
            mcp_off: names.iter().map(|name| (*name).to_owned()).collect(),
            ..AgentSettings::default()
        }
    }

    #[test]
    fn a_server_that_is_off_stays_off_when_a_file_cannot_be_read() {
        let place = Place::new();
        place.put("account/.claude.json", "{\"key\": s3cret }");
        place.put("account/config.toml", "key = s3cret\n");
        let choose = |driver, entry: &AgentSettings| {
            choose(&Settings::default(), entry, driver, place.read(driver))
        };
        let claude = choose(Driver::Claude, &off(&["old"]));
        assert_eq!(claude.servers_off, ["old"]);
        assert!(claude.warnings.is_empty());

        // Codex cannot be told, so the user is.
        let codex = choose(Driver::Codex, &off(&["old"]));
        assert!(codex.servers_off.is_empty());
        let [warning] = &codex.warnings[..] else {
            panic!("{:?}", codex.warnings);
        };
        assert!(warning.contains("config.toml: line 1") && !warning.contains("s3cret"));
        assert!(choose(Driver::Codex, &off(&[])).warnings.is_empty());
    }

    /// `repo` with a worktree at `trees/one`, as git lays them out.
    fn worktree(place: &Place) -> PathBuf {
        let entry = place.dir.path().join("repo/.git/worktrees/one");
        place.put("repo/.git/worktrees/one/commondir", "../..\n");
        place.put("trees/one/.git", &format!("gitdir: {}\n", entry.display()));
        place.put("trees/one/sub/file", "");
        place.dir.path().join("trees/one")
    }

    #[test]
    fn claude_code_looks_around_the_folder_and_in_the_main_repository() {
        let place = Place::new();
        let tree = worktree(&place);
        let names = |folder: &Path| {
            let found = read(
                &place.launch(Driver::Claude),
                place.dir.path(),
                Some(folder),
            );
            assert!(found.problems.is_empty(), "{:?}", found.problems);
            let names = found.servers.into_iter().map(|one| one.name);
            names.collect::<Vec<_>>()
        };
        let key = |path: &str| {
            let path = real(&place.dir.path().join(path));
            path.to_string_lossy().into_owned()
        };
        let personal = json!({ "projects": {
            key("repo"): { "mcpServers": { "main": {} } },
            key("trees/one"): { "mcpServers": { "tree": {} } },
            key("trees"): { "mcpServers": { "above": {} } },
        } });
        place.put("account/.claude.json", &personal.to_string());
        for (file, name) in [
            (".mcp.json", "top"),
            ("repo/.mcp.json", "not-read"),
            ("trees/one/.mcp.json", "near"),
        ] {
            place.put(file, &json!({ "mcpServers": { name: {} } }).to_string());
        }
        assert_eq!(names(&tree), ["main", "near", "top"]);
        assert_eq!(names(&tree.join("sub")), ["main", "near", "top"]);
        assert_eq!(names(&place.dir.path().join("trees")), ["above", "top"]);
    }

    #[test]
    fn codex_looks_up_to_the_repository_and_in_the_main_one() {
        let place = Place::new();
        let tree = worktree(&place);
        for (file, name, how) in [
            (".codex/config.toml", "outside", "command = \"x\""),
            (
                "repo/.codex/config.toml",
                "main",
                "url = \"https://s3cret\"",
            ),
            (
                "trees/one/.codex/config.toml",
                "near",
                "url = \"https://s3cret\"",
            ),
            (
                "trees/one/sub/.codex/config.toml",
                "sub",
                "command = \"s3cret\"",
            ),
            ("account/config.toml", "mine", "command = \"x\""),
        ] {
            place.put(file, &format!("[mcp_servers.{name}]\n{how}\n"));
        }
        let own = read(
            &place.launch(Driver::Codex),
            place.dir.path(),
            Some(&tree.join("sub")),
        );
        let names: Vec<&str> = own.servers.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(names, ["mine", "sub", "near"]);
        let server = McpServer {
            enabled: true,
            command: "npx".into(),
            ..McpServer::default()
        };
        let settings = Settings {
            mcp_servers: [("main".to_owned(), server)].into(),
            ..Settings::default()
        };
        let all = off(&["mine", "sub", "near", "main", "outside"]);
        let chosen = choose(&settings, &all, Driver::Codex, own.clone());
        assert_eq!(chosen.servers_off, ["mine", "sub", "near", "main"]);
        let kinds = [("main", true), ("near", true), ("sub", false)];
        let kinds = kinds.map(|(name, remote)| (name.to_owned(), remote));
        assert_eq!(chosen.project_servers_off, kinds.into());
        // A name that Codex may not know hides no server of the settings.
        let chosen = choose(&settings, &off(&[]), Driver::Codex, own);
        assert_eq!(chosen.servers.len(), 1);
    }

    #[test]
    fn a_repository_is_found_from_any_of_its_folders() {
        let place = Place::new();
        let root = real(place.dir.path());
        let tree = real(&worktree(&place));
        let main = root.join("repo");
        let both = |a: &Path, b: &Path| Some((a.to_owned(), b.to_owned()));
        assert_eq!(repository_of(&tree.join("sub")), both(&tree, &main));
        assert_eq!(repository_of(&main), both(&main, &main));
        // A submodule, and files that lead nowhere.
        place.put("repo/.git/modules/part/HEAD", "");
        for text in [
            format!("gitdir: {}\n", main.join(".git/modules/part").display()),
            "gitdir: /missing\n".to_owned(),
            "nonsense".to_owned(),
            String::new(),
        ] {
            place.put("repo/part/.git", &text);
            let part = main.join("part");
            assert_eq!(repository_of(&part), both(&part, &part), "{text:?}");
        }
    }
}
