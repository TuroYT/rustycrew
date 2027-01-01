//! What an MCP server of the settings must look like.

use super::{Reply, invalid};
use rustycrew_proto::{AgentSettings, McpServer, Settings, valid_mcp_name};
use std::collections::BTreeMap;
use url::Url;

const MAX_SERVERS: usize = 64;
const MAX_ARGS: usize = 64;
const MAX_PAIRS: usize = 64;
const MAX_CHARS: usize = 4_000;
/// Names that one agent starts without.
const MAX_OFF: usize = 500;

pub(super) fn check(settings: &Settings) -> Reply<()> {
    if settings.mcp_servers.len() > MAX_SERVERS {
        return Err(invalid(format!(
            "At most {MAX_SERVERS} MCP servers can be set up."
        )));
    }
    for (name, server) in &settings.mcp_servers {
        if !valid_mcp_name(name) {
            return Err(invalid(format!(
                "“{name}” cannot name an MCP server: use up to 48 lowercase letters, digits, - and _, starting with a letter. Names that start with rustycrew are taken."
            )));
        }
        let problem = if server.url.is_empty() {
            of_program(server)
        } else {
            of_address(server)
        };
        if let Some(problem) = problem {
            return Err(invalid(format!("The MCP server {name}: {problem}")));
        }
    }
    Ok(())
}

pub(super) fn check_off(name: &str, agent: &AgentSettings) -> Reply<()> {
    let mut names = agent.mcp_off.iter().chain(&agent.skills_off);
    if agent.mcp_off.len() > MAX_OFF
        || agent.skills_off.len() > MAX_OFF
        || names.any(|name| name.is_empty() || name.chars().count() > 200 || has_control(name))
    {
        return Err(invalid(format!(
            "The list of what the agent {name} starts without is not valid."
        )));
    }
    Ok(())
}

fn has_control(text: &str) -> bool {
    text.contains(|c: char| c.is_control())
}

fn is_long(text: &str) -> bool {
    text.chars().count() > MAX_CHARS
}

fn of_program(server: &McpServer) -> Option<&'static str> {
    if server.command.trim().is_empty() {
        return Some("give the command that starts it, or its address.");
    }
    if has_control(&server.command)
        || is_long(&server.command)
        || server.args.len() > MAX_ARGS
        || server
            .args
            .iter()
            .any(|arg| arg.contains('\0') || is_long(arg))
    {
        return Some("its command or its arguments are not valid.");
    }
    if !server.headers.is_empty() {
        return Some("a program has no headers.");
    }
    let is_variable = |name: &str| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    of_pairs(&server.env, is_variable, |value| value.contains('\0'))
        .then_some("its variables are NAME=value, with letters, digits and _ in the name.")
}

fn of_address(server: &McpServer) -> Option<&'static str> {
    if !server.command.is_empty() || !server.args.is_empty() || !server.env.is_empty() {
        return Some("it has a command or an address, not both.");
    }
    let address = Url::parse(&server.url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some());
    let Some(address) = address.filter(|_| !has_control(&server.url) && !is_long(&server.url))
    else {
        return Some("its address starts with http:// or https://.");
    };
    if !address.username().is_empty() || address.password().is_some() {
        return Some("put the password in a header, not in the address.");
    }
    let is_header = |name: &str| {
        let mark = |c| "!#$%&'*+-.^_`|~".contains(c);
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || mark(c))
    };
    of_pairs(&server.headers, is_header, has_control)
        .then_some("a header has a name without spaces and a value on one line.")
}

fn of_pairs(
    pairs: &BTreeMap<String, String>,
    is_name: impl Fn(&str) -> bool,
    is_bad: impl Fn(&str) -> bool,
) -> bool {
    pairs.len() > MAX_PAIRS
        || pairs
            .iter()
            .any(|(name, value)| !is_name(name) || is_bad(value) || is_long(value) || is_long(name))
}
