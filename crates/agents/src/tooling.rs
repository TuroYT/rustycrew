//! MCP servers and skills that the settings give to an agent or keep from it, in the words of
//! each agent. None of this is written to the agent's own files.

use rustycrew_platform::program;
use rustycrew_proto::plain_mcp_name;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, ffi::OsStr};

/// Claude Code puts the value of a variable where `${NAME}` stands. Other users of the machine
/// can read command lines, so that is how everything about a server gets there.
const VARIABLE: &str = "RUSTYCREW_MCP_";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tooling {
    pub servers: Vec<ServerSpec>,
    /// Servers of the agent's own files to start without.
    pub servers_off: Vec<String>,
    pub skills_off: Vec<String>,
    /// What the user wrote about skills in the configuration of Codex. Rules of a session may
    /// replace those, so they are sent along.
    pub skill_rules: Vec<Value>,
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
    /// The servers for `--mcp-config`, and the variables that hold their values.
    pub(crate) fn claude_servers(&self) -> (Map<String, Value>, BTreeMap<String, String>) {
        let mut values = BTreeMap::new();
        let mut keep = |value: &String| {
            let name = format!("{VARIABLE}{}", values.len());
            let reference = format!("${{{name}}}");
            values.insert(name, value.clone());
            reference
        };
        let mut servers = Map::new();
        for server in &self.servers {
            let mut config = Map::new();
            let (kind, named, pairs) = match &server.how {
                Reach::Program { command, args, env } => {
                    config.insert("command".into(), keep(command).into());
                    let args: Vec<String> = args.iter().map(&mut keep).collect();
                    config.insert("args".into(), args.into());
                    ("stdio", "env", env)
                }
                Reach::Http { url, headers } => {
                    config.insert("url".into(), keep(url).into());
                    ("http", "headers", headers)
                }
            };
            let pairs = pairs.iter();
            let pairs = pairs.map(|(name, value)| (name.clone(), keep(value).into()));
            config.insert(named.into(), Value::Object(pairs.collect()));
            config.insert("type".into(), kind.into());
            servers.insert(server.name.clone(), config.into());
        }
        (servers, values)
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
            skills_off: vec![text("review")],
            skill_rules: vec![json!({ "path": "/x", "enabled": false })],
        }
    }

    #[test]
    fn claude_code_reads_every_value_from_a_variable() {
        let (servers, values) = tooling().claude_servers();
        let text = Value::Object(servers.clone()).to_string();
        assert!(!text.contains("s3cret") && !text.contains("npx"), "{text}");
        let real = |reference: &Value| {
            let name = reference.as_str().unwrap();
            let name = name.strip_prefix("${").unwrap().strip_suffix('}').unwrap();
            values[name].clone()
        };
        let docs = &servers["docs"];
        assert_eq!(docs["type"], "stdio");
        assert_eq!(real(&docs["command"]), "npx");
        assert_eq!(real(&docs["args"][0]), "-y");
        assert_eq!(real(&docs["args"][1]), "a b ${HOME}");
        assert_eq!(real(&docs["env"]["TOKEN"]), "s3cret");
        let web = &servers["web"];
        assert_eq!(real(&web["url"]), "https://example.com/?key=s3cret");
        assert_eq!(real(&web["headers"]["X-Key"]), "s3cret");
        assert_eq!(values.len(), 6, "each value has a variable of its own");
        assert_eq!(Tooling::default().claude_servers(), Default::default());
    }

    #[test]
    fn many_arguments_keep_their_order() {
        let args: Vec<String> = (0..64).map(|at| at.to_string()).collect();
        let tooling = Tooling {
            servers: vec![ServerSpec {
                name: "a".into(),
                how: Reach::Program {
                    command: "x".into(),
                    args: args.clone(),
                    env: BTreeMap::new(),
                },
            }],
            ..Tooling::default()
        };
        let (servers, values) = tooling.claude_servers();
        let sent = servers["a"]["args"].as_array().unwrap().iter();
        let sent: Vec<&String> = sent
            .map(|arg| &values[arg.as_str().unwrap().trim_matches(['$', '{', '}'])])
            .collect();
        assert_eq!(sent, args.iter().collect::<Vec<_>>());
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
