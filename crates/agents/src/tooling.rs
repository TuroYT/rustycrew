//! MCP servers and skills that the settings give to an agent or keep from it, in the words of
//! each agent. None of this is written to the agent's own files.

use rustycrew_platform::{private, program};
use rustycrew_proto::plain_mcp_name;
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    io::{self, Write},
    path::PathBuf,
};
use tempfile::TempDir;

/// Claude Code puts the value of a variable where `${NAME}` stands, once. This one holds a dollar
/// sign, so that such a text in a setting stays as it was written.
const DOLLAR: &str = "RUSTYCREW_DOLLAR";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tooling {
    pub servers: Vec<ServerSpec>,
    /// Servers of the agent's own files to start without.
    pub servers_off: Vec<String>,
    /// Those among them that only the files of a project name, and whether they are reached over
    /// the network. Codex may leave such a file out, and then wants to know what a server is.
    pub project_servers_off: BTreeMap<String, bool>,
    pub skills_off: Vec<String>,
    /// What the user wrote about skills in the configuration of Codex. Rules of a session may
    /// replace those, so they are sent along.
    pub skill_rules: Vec<Value>,
    /// What the user should know when the agent starts.
    pub warnings: Vec<String>,
}

/// An MCP server to give to the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerSpec {
    pub name: String,
    pub how: Reach,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    Program {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
    },
    Http {
        url: String,
        headers: BTreeMap<String, String>,
    },
}

impl Tooling {
    /// The servers for `--mcp-config`.
    pub(crate) fn claude_servers(&self) -> Map<String, Value> {
        let all = |pairs: &BTreeMap<String, String>| -> Map<String, Value> {
            let pairs = pairs.iter();
            pairs
                .map(|(name, value)| (name.clone(), literal(value).into()))
                .collect()
        };
        let servers = self.servers.iter().map(|ServerSpec { name, how }| {
            let config = match how {
                Reach::Program { command, args, env } => json!({
                    "type": "stdio",
                    "command": literal(command),
                    "args": args.iter().map(|arg| literal(arg)).collect::<Vec<_>>(),
                    "env": all(env),
                }),
                Reach::Http { url, headers } => json!({
                    "type": "http", "url": literal(url), "headers": all(headers),
                }),
            };
            (name.clone(), config)
        });
        servers.collect()
    }

    /// What `--settings` of Claude Code says about the rest.
    pub(crate) fn claude_settings(&self) -> Map<String, Value> {
        let mut settings = Map::new();
        if !self.servers_off.is_empty() {
            let denied = self.servers_off.iter();
            let denied = denied.map(|name| json!({ "serverName": name }));
            settings.insert("deniedMcpServers".into(), denied.collect());
        }
        if !self.skills_off.is_empty() {
            let off = self
                .skills_off
                .iter()
                .map(|name| (name.clone(), "off".into()));
            settings.insert("skillOverrides".into(), Value::Object(off.collect()));
        }
        settings
    }

    /// Entries of the `config` that opens a conversation of Codex. It goes through the standard
    /// input of the program, which nobody else reads.
    pub(crate) fn codex_config(&self) -> Map<String, Value> {
        let mut config = Map::new();
        for ServerSpec { name, how } in &self.servers {
            let mut set = |key: &str, value: Value| {
                config.insert(format!("mcp_servers.{name}.{key}"), value);
            };
            match how {
                Reach::Program { command, args, env } => {
                    set("command", json!(command));
                    set("args", json!(args));
                    set("env", json!(env));
                }
                Reach::Http { url, headers } => {
                    set("url", json!(url));
                    set("http_headers", json!(headers));
                }
            }
        }
        for name in self.servers_off.iter().filter(|name| plain_mcp_name(name)) {
            config.insert(format!("mcp_servers.{name}.enabled"), false.into());
            // Never used, as the server is off.
            let (key, value) = match self.project_servers_off.get(name) {
                Some(true) => ("url", "http://127.0.0.1"),
                Some(false) => ("command", "off"),
                None => continue,
            };
            config.insert(format!("mcp_servers.{name}.{key}"), value.into());
        }
        if !self.skills_off.is_empty() {
            let off = self.skills_off.iter();
            let off = off.map(|name| json!({ "name": name, "enabled": false }));
            let rules = self.skill_rules.iter().cloned().chain(off).collect();
            config.insert("skills.config".into(), rules);
        }
        config
    }

    /// The servers as the Agent Client Protocol wants them, and the names of those that the
    /// agent cannot reach.
    pub(crate) fn acp_servers(&self, http: bool) -> (Vec<Value>, Vec<&str>) {
        let pairs = |all: &BTreeMap<String, String>| -> Value {
            let pairs = all.iter();
            pairs
                .map(|(name, value)| json!({ "name": name, "value": value }))
                .collect()
        };
        let (mut servers, mut left_out) = (Vec::new(), Vec::new());
        for ServerSpec { name, how } in &self.servers {
            match how {
                Reach::Program { command, args, env } => {
                    // The protocol asks for a full path. Without one the agent says what is wrong.
                    let found = program::find(OsStr::new(command), &program::search_path());
                    let command = found.map_or_else(
                        || command.clone(),
                        |path| path.to_string_lossy().into_owned(),
                    );
                    servers.push(
                        json!({ "name": name, "command": command, "args": args, "env": pairs(env) }),
                    );
                }
                Reach::Http { url, headers } if http => servers.push(json!({
                    "type": "http", "name": name, "url": url, "headers": pairs(headers),
                })),
                Reach::Http { .. } => left_out.push(name.as_str()),
            }
        }
        (servers, left_out)
    }
}

fn literal(text: &str) -> String {
    text.replace("${", &format!("${{{DOLLAR}}}{{"))
}

/// A file for `--mcp-config`, in a folder that goes away with this. Claude Code reads it when it
/// starts. The values are in no command line and in no variable, which the programs that an agent
/// starts would inherit.
#[derive(Debug)]
pub(crate) struct ServersFile {
    _folder: TempDir,
    pub path: PathBuf,
}

impl ServersFile {
    pub fn write(config: &Value) -> io::Result<Self> {
        let mut folder = tempfile::Builder::new();
        folder.prefix("rustycrew-");
        #[cfg(unix)]
        folder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
        let folder = folder.tempdir()?;
        // For Windows, where a new folder has the rules of the one around it.
        private::create_dir(folder.path())?;
        let path = folder.path().join("mcp.json");
        private::create_new(&path)?.write_all(config.to_string().as_bytes())?;
        Ok(Self {
            _folder: folder,
            path,
        })
    }

    /// The variable that the texts in the file refer to.
    pub fn variable() -> (String, String) {
        (DOLLAR.to_owned(), "$".to_owned())
    }
}

/// Adds `more` to settings of the same kind: lists and blocks grow, anything else is replaced.
pub(crate) fn merge(settings: &mut Map<String, Value>, more: Map<String, Value>) {
    for (key, value) in more {
        match (settings.get_mut(&key), value) {
            (Some(Value::Array(known)), Value::Array(new)) => known.extend(new),
            (Some(Value::Object(known)), Value::Object(new)) => known.extend(new),
            (_, value) => {
                settings.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tooling() -> Tooling {
        let text = |text: &str| text.to_owned();
        Tooling {
            servers: vec![
                ServerSpec {
                    name: text("docs"),
                    how: Reach::Program {
                        command: text("npx"),
                        args: vec![text("-y"), text("a b ${HOME}")],
                        env: [(text("TOKEN"), text("s3cret"))].into(),
                    },
                },
                ServerSpec {
                    name: text("web"),
                    how: Reach::Http {
                        url: text("https://example.com/?key=s3cret"),
                        headers: [(text("X-Key"), text("s3cret"))].into(),
                    },
                },
            ],
            servers_off: vec![text("old"), text("with.dot")],
            project_servers_off: BTreeMap::new(),
            skills_off: vec![text("review")],
            skill_rules: vec![json!({ "path": "/x", "enabled": false })],
            warnings: Vec::new(),
        }
    }

    #[test]
    fn claude_code_gets_servers_word_for_word() {
        let servers = tooling().claude_servers();
        assert_eq!(
            Value::Object(servers),
            json!({
                "docs": {
                    "type": "stdio", "command": "npx",
                    "args": ["-y", "a b ${RUSTYCREW_DOLLAR}{HOME}"], "env": { "TOKEN": "s3cret" },
                },
                "web": {
                    "type": "http", "url": "https://example.com/?key=s3cret",
                    "headers": { "X-Key": "s3cret" },
                },
            })
        );
        assert!(Tooling::default().claude_servers().is_empty());
    }

    #[test]
    fn a_text_that_looks_like_a_variable_stays_as_it_is() {
        let (name, dollar) = ServersFile::variable();
        for text in [
            "${HOME}",
            "$${HOME}",
            "${A:-b}",
            "${${A}}",
            "${",
            "$",
            "$HOME",
            "${RUSTYCREW_DOLLAR}",
            "",
        ] {
            let sent = literal(text);
            // Claude Code goes through the text once and leaves alone what it put there.
            assert_eq!(
                sent.replace(&format!("${{{name}}}"), &dollar),
                text,
                "{sent}"
            );
            assert_eq!(sent.matches("${").count(), text.matches("${").count());
        }
    }

    #[test]
    fn the_file_with_the_servers_is_private_and_goes_away() {
        let file = ServersFile::write(&json!({ "mcpServers": { "a": 1 } })).unwrap();
        let path = file.path.clone();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, r#"{"mcpServers":{"a":1}}"#);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                |path: &std::path::Path| path.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(path.parent().unwrap()), 0o700);
        }
        let other = ServersFile::write(&json!({})).unwrap();
        assert_ne!(other.path, path, "each session has its own");
        drop(file);
        assert!(!path.parent().unwrap().exists());
        assert!(other.path.exists());
    }

    #[test]
    fn claude_code_is_told_what_to_leave_out() {
        assert_eq!(
            Value::Object(tooling().claude_settings()),
            json!({
                "deniedMcpServers": [{ "serverName": "old" }, { "serverName": "with.dot" }],
                "skillOverrides": { "review": "off" },
            })
        );
        assert!(Tooling::default().claude_settings().is_empty());
    }

    #[test]
    fn codex_gets_entries_of_its_configuration() {
        assert_eq!(
            Value::Object(tooling().codex_config()),
            json!({
                "mcp_servers.docs.command": "npx",
                "mcp_servers.docs.args": ["-y", "a b ${HOME}"],
                "mcp_servers.docs.env": { "TOKEN": "s3cret" },
                "mcp_servers.web.url": "https://example.com/?key=s3cret",
                "mcp_servers.web.http_headers": { "X-Key": "s3cret" },
                "mcp_servers.old.enabled": false,
                "skills.config": [
                    { "path": "/x", "enabled": false },
                    { "name": "review", "enabled": false },
                ],
            })
        );
        assert!(Tooling::default().codex_config().is_empty());
    }

    #[test]
    fn codex_is_told_what_a_server_of_a_project_is() {
        let names = ["a", "b", "c"].map(str::to_owned);
        let tooling = Tooling {
            servers_off: names.into(),
            project_servers_off: [("a".to_owned(), true), ("b".to_owned(), false)].into(),
            ..Tooling::default()
        };
        assert_eq!(
            Value::Object(tooling.codex_config()),
            json!({
                "mcp_servers.a.enabled": false, "mcp_servers.a.url": "http://127.0.0.1",
                "mcp_servers.b.enabled": false, "mcp_servers.b.command": "off",
                "mcp_servers.c.enabled": false,
            })
        );
    }

    #[test]
    fn the_protocol_gets_pairs_and_leaves_out_what_the_agent_cannot_reach() {
        let tooling = tooling();
        let (servers, left_out) = tooling.acp_servers(true);
        assert!(left_out.is_empty());
        assert_eq!(
            servers[0]["env"][0],
            json!({ "name": "TOKEN", "value": "s3cret" })
        );
        assert!(servers[0].get("type").is_none());
        assert_eq!(servers[1]["type"], "http");
        let (servers, left_out) = tooling.acp_servers(false);
        assert_eq!((servers.len(), left_out), (1, vec!["web"]));
    }

    #[test]
    fn settings_grow_and_lose_nothing() {
        let Value::Object(mut own) = json!({
            "deniedMcpServers": [{ "serverName": "a" }], "skillOverrides": { "x": "off" }, "b": 1,
        }) else {
            unreachable!()
        };
        merge(&mut own, tooling().claude_settings());
        assert_eq!(own["deniedMcpServers"].as_array().unwrap().len(), 3);
        assert_eq!(
            own["skillOverrides"],
            json!({ "x": "off", "review": "off" })
        );
        assert_eq!(own["b"], 1);
    }
}
