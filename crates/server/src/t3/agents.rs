//! Provider instances of T3 Code as agents of RustyCrew.

use super::{Pick, Profile, blocked, change, line, read::expand, text};
use crate::{
    api::{accounts, settings::check_agent},
    catalog,
};
use rustycrew_proto::*;
use serde_json::{Map, Value};
use std::{collections::BTreeMap, path::Path};

const SQLITE_HOME: &str = "CODEX_SQLITE_HOME";

/// An instance that RustyCrew can run.
#[derive(Clone, Debug, Default)]
struct Setup {
    driver: Option<Driver>,
    /// What it runs when T3 Code names no program.
    program: &'static str,
    /// What it is called when it comes with RustyCrew.
    title: &'static str,
    /// Comes with RustyCrew.
    built_in: bool,
    name: Option<String>,
    enabled: Option<bool>,
    command: Option<String>,
    args: Vec<String>,
    /// Its arguments asked for the browser, which is a switch of its own here.
    chrome: bool,
    env: BTreeMap<String, String>,
    /// Variables whose value was not read.
    secrets: Vec<String>,
    models: Vec<String>,
    notes: Vec<String>,
}

/// One instance, by its name in T3 Code.
#[derive(Debug)]
pub struct Found {
    instance: String,
    /// What RustyCrew calls it.
    pub id: AgentId,
    title: String,
    /// Whether the settings of T3 Code have an entry for it.
    listed: bool,
    setup: Result<Setup, String>,
}

/// What RustyCrew calls an instance, if it can have it.
pub fn id_of<'a>(found: &'a [Found], instance: &str) -> Option<&'a AgentId> {
    let one = found.iter().find(|found| found.instance == instance)?;
    one.setup.is_ok().then_some(&one.id)
}

/// The kinds that both programs know: the driver in T3 Code, the agent here, its program, its name.
const KINDS: [(&str, &str, Driver, &str, &str); 4] = [
    (
        "claudeAgent",
        "claude",
        Driver::Claude,
        "claude",
        "Claude Code",
    ),
    ("codex", "codex", Driver::Codex, "codex", "Codex"),
    ("opencode", "opencode", Driver::Acp, "opencode", "OpenCode"),
    (
        "githubCopilot",
        "copilot",
        Driver::Acp,
        "copilot",
        "GitHub Copilot",
    ),
];

/// Every instance of T3 Code. Those that exist without being set up are listed too, so that
/// models can name them.
pub fn found(profile: &Profile) -> Vec<Found> {
    let object = |key: &str| profile.settings.get(key).and_then(Value::as_object);
    let instances = object("providerInstances");
    // From before instances: one entry for each driver.
    let older = object("providers");
    let mut all: Vec<Found> = KINDS
        .iter()
        .map(|(driver, id, ..)| {
            let entry = instances.and_then(|all| all.get(*driver)).cloned();
            let older = older.and_then(|all| all.get(*driver)).cloned();
            let listed = entry.is_some() || older.is_some();
            let entry =
                entry.unwrap_or_else(|| serde_json::json!({ "driver": driver, "config": older }));
            Found {
                listed,
                ..one(driver, &entry, AgentId::new(*id), &profile.home)
            }
        })
        .collect();
    for (instance, entry) in instances.into_iter().flatten() {
        if all.iter().any(|found| found.instance == *instance) {
            continue;
        }
        let id = free_id(instance, &all);
        all.push(one(instance, entry, id, &profile.home));
    }
    all
}

/// `Claude_Work` as `claude_work`: what the settings accept as an id, and nobody else's.
fn free_id(instance: &str, taken: &[Found]) -> AgentId {
    let mut id: String = instance
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            c if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_') => c,
            _ => '-',
        })
        .take(40)
        .collect();
    if !id.starts_with(|c: char| c.is_ascii_lowercase()) {
        id.insert_str(0, "t3-");
    }
    let is_free =
        |id: &str| !catalog::is_built_in(id) && taken.iter().all(|found| found.id.as_str() != id);
    if is_free(&id) {
        return AgentId::new(&id);
    }
    let mut names = (1..).map(|n| match n {
        1 => format!("{id}-t3"),
        n => format!("{id}-t3-{n}"),
    });
    AgentId::new(names.find(|name| is_free(name)).unwrap_or(id))
}

fn one(instance: &str, entry: &Value, id: AgentId, home: &Path) -> Found {
    let name = entry.get("displayName").and_then(text);
    let driver = entry.get("driver").and_then(text).unwrap_or_default();
    let kind = KINDS.iter().find(|kind| kind.0 == driver);
    let title = match (name, kind) {
        (Some(name), _) => name.to_owned(),
        (None, Some((built_in, .., title))) if *built_in == instance => (*title).into(),
        _ => instance.to_owned(),
    };
    Found {
        setup: setup(instance, entry, driver, home),
        instance: instance.to_owned(),
        id,
        title,
        listed: true,
    }
}

fn setup(instance: &str, entry: &Value, driver: &str, home: &Path) -> Result<Setup, String> {
    let empty = Map::new();
    let config = entry
        .get("config")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let of = |key: &str| config.get(key).and_then(text);
    let mut setup = Setup {
        name: entry.get("displayName").and_then(text).map(str::to_owned),
        enabled: entry
            .get("enabled")
            .or_else(|| config.get("enabled"))
            .and_then(Value::as_bool),
        models: models(config.get("customModels")),
        ..Setup::default()
    };
    match KINDS.iter().find(|kind| kind.0 == driver) {
        Some(&(built_in, _, driver, program, title)) => {
            setup.driver = Some(driver);
            setup.program = program;
            setup.title = title;
            setup.built_in = built_in == instance;
            let command = of("binaryPath").or_else(|| entry.get("binaryPath").and_then(text));
            setup.command = command.map(|command| expand(command, home));
            setup.args = of("launchArgs").map(split).unwrap_or_default();
            // With `--no-chrome` beside it, both stay: which one wins is for Claude Code to say.
            if driver == Driver::Claude && !setup.args.iter().any(|arg| arg == "--no-chrome") {
                let all = setup.args.len();
                setup.args.retain(|arg| arg != "--chrome");
                setup.chrome = setup.args.len() < all;
            }
        }
        None if driver == "acpRegistry" => {
            if of("source") != Some("local") {
                return Err("T3 Code downloads this agent by itself. Add it in Settings > Agents with the command that starts it.".into());
            }
            let command = of("commandPath").ok_or("It has no command in T3 Code.")?;
            setup.driver = Some(Driver::Acp);
            setup.command = Some(expand(command, home));
            let args = config.get("commandArgs").and_then(Value::as_array);
            let args = args.into_iter().flatten().filter_map(Value::as_str);
            setup.args = args.map(str::to_owned).collect();
        }
        None if driver.is_empty() => return Err("Its entry has no driver.".into()),
        None => return Err(format!("RustyCrew has no agent of the kind {driver}.")),
    }
    // A new agent of one of these kinds gets nothing from RustyCrew but what is written here.
    let acp = match driver {
        "opencode" => Some("acp"),
        "githubCopilot" => Some("--acp"),
        _ => None,
    };
    if let Some(argument) = acp.filter(|_| !setup.built_in) {
        setup.args.insert(0, argument.into());
    }
    if of("serverUrl").is_some() {
        setup
            .notes
            .push("It uses a server of its own in T3 Code. RustyCrew starts the program.".into());
    }
    if config
        .get("serverPassword")
        .is_some_and(|value| value.as_str() != Some(""))
    {
        setup
            .notes
            .push("The server password is a secret and was not read.".into());
    }
    environment(&mut setup, entry.get("environment"));
    homes(
        &mut setup,
        driver,
        of("homePath"),
        of("shadowHomePath"),
        home,
    );
    Ok(setup)
}

/// The configuration folder of the agent. With a sign-in of its own, Codex runs in a second
/// folder that T3 Code links to the first one, where the databases stay.
fn homes(setup: &mut Setup, driver: &str, own: Option<&str>, second: Option<&str>, home: &Path) {
    let mut set = |name: &str, folder: String| setup.env.insert(name.to_owned(), folder);
    match (driver, own, second) {
        ("claudeAgent", Some(own), _) => {
            set("CLAUDE_CONFIG_DIR", expand(own, home));
        }
        ("codex", own, Some(second)) => {
            set("CODEX_HOME", expand(second, home));
            set(SQLITE_HOME, expand(own.unwrap_or("~/.codex"), home));
        }
        ("codex", Some(own), None) => {
            set("CODEX_HOME", expand(own, home));
        }
        _ => {}
    }
}

fn environment(setup: &mut Setup, list: Option<&Value>) {
    for variable in list.and_then(Value::as_array).into_iter().flatten() {
        let Some(name) = variable.get("name").and_then(text) else {
            continue;
        };
        let is = |key: &str| variable.get(key).and_then(Value::as_bool) == Some(true);
        let has_secret = variable.get("secret").is_some_and(|value| !value.is_null());
        if is("sensitive") || is("valueRedacted") || has_secret {
            setup.secrets.push(name.to_owned());
        } else if let Some(value) = variable.get("value").and_then(Value::as_str) {
            setup.env.insert(name.to_owned(), value.to_owned());
        }
    }
}

fn models(list: Option<&Value>) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for model in list.and_then(Value::as_array).into_iter().flatten() {
        let id = text(model).or_else(|| model.get("slug").and_then(text));
        if let Some(id) = id.filter(|id| !ids.iter().any(|known| known == id)) {
            ids.push(id.to_owned());
        }
    }
    ids
}

/// Arguments written on one line, split the way T3 Code does it.
fn split(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    // Tells `""` from nothing.
    let mut quoted = false;
    let mut quote = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let escapes = |next: &char| match quote {
            None => next.is_whitespace() || matches!(next, '\'' | '"'),
            Some('"') => matches!(next, '"' | '\\' | '$' | '`'),
            Some(_) => false,
        };
        if c == '\\' && chars.peek().is_some_and(escapes) {
            current.extend(chars.next());
        } else if quote == Some(c) {
            quote = None;
            quoted = true;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
            quoted = true;
        } else if quote.is_none() && c.is_whitespace() {
            if quoted || !current.is_empty() {
                args.push(std::mem::take(&mut current));
            }
            quoted = false;
        } else {
            current.push(c);
        }
    }
    if quoted || !current.is_empty() {
        args.push(current);
    }
    args
}

/// Arguments as a person would type them.
fn joined(args: &[String]) -> String {
    let shown = args.iter().map(|arg| {
        let plain =
            !arg.is_empty() && !arg.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'');
        if plain {
            arg.clone()
        } else {
            format!("{arg:?}")
        }
    });
    shown.collect::<Vec<_>>().join(" ")
}

impl Setup {
    /// The settings of the agent with what T3 Code says put over what is there.
    fn over(&self, stored: Option<&AgentSettings>) -> AgentSettings {
        let mut agent = stored.cloned().unwrap_or_default();
        if !self.built_in {
            agent.driver = self.driver;
            if agent.command.is_empty() {
                agent.command = self.program.into();
            }
        }
        // T3 Code writes down the name and the program that an agent has anyway. Where nothing
        // else was chosen here, that changes nothing.
        let built_in = |value: &str, default: &str| self.built_in && value == default;
        if let Some(name) = &self.name
            && !(agent.name.is_empty() && built_in(name, self.title))
        {
            agent.name.clone_from(name);
        }
        if let Some(enabled) = self.enabled {
            agent.enabled = enabled;
        }
        if let Some(command) = &self.command
            && !(agent.command.is_empty() && built_in(command, self.program))
        {
            agent.command.clone_from(command);
        }
        if !self.args.is_empty() || self.chrome {
            agent.args.clone_from(&self.args);
        }
        agent.chrome |= self.chrome;
        agent.env.extend(self.env.clone());
        for model in &self.models {
            if !agent.extra_models.contains(model) {
                agent.extra_models.push(model.clone());
            }
        }
        agent
    }
}

/// Takes over the chosen agents. Returns why the others of them cannot be.
pub fn apply(
    stored: &Settings,
    next: &mut Settings,
    found: &mut [Found],
    pick: Pick<'_>,
) -> Vec<Option<String>> {
    let mut problems = Vec::new();
    // With every agent that can be taken, chosen or not, so that the preview tells the same.
    let mut all = stored.clone();
    for one in found {
        let setup = match &one.setup {
            Ok(setup) => setup,
            Err(why) => {
                problems.push(Some(why.clone()));
                continue;
            }
        };
        let before = stored.agents.get(&one.id);
        let agent = setup.over(before);
        if let Err(error) = check_agent(one.id.as_str(), &agent) {
            problems.push(Some(error.message));
            continue;
        }
        // Settings are saved all at once: an account folder that is refused would take the rest
        // of the import with it.
        let mut with = all.clone();
        with.agents.insert(one.id.clone(), agent.clone());
        if let Err(error) = accounts::settle(&mut with, &all) {
            problems.push(Some(error.message.clone()));
            // Nothing else of the import may name it.
            one.setup = Err(error.message);
            continue;
        }
        all = with;
        problems.push(None);
        let changes = agent != before.cloned().unwrap_or_default();
        if changes && pick.has(&line_id(one)) {
            next.agents.insert(one.id.clone(), agent);
        }
    }
    problems
}

fn line_id(found: &Found) -> String {
    format!("agent:{}", found.instance)
}

/// The lines, once everything else was taken over. An agent that is still the default one, or
/// the one that writes texts, stays on: the settings would be refused without it.
pub fn finish(
    stored: &Settings,
    next: &mut Settings,
    found: &[Found],
    problems: Vec<Option<String>>,
) -> Vec<ImportLine> {
    let writer = next.writer.as_ref().map(|writer| writer.agent.clone());
    let needed: Vec<AgentId> = [Some(next.default_config.agent.clone()), writer]
        .into_iter()
        .flatten()
        .filter(|id| catalog::can_start(id, stored) && !catalog::can_start(id, next))
        .collect();
    for id in &needed {
        if let Some(agent) = next.agents.get_mut(id) {
            agent.enabled = true;
        }
    }
    let listed = found.iter().zip(problems).filter(|(one, _)| one.listed);
    let lines = listed.map(|(one, problem)| {
        let id = line_id(one);
        let setup = match (&one.setup, problem) {
            (Ok(setup), None) => setup,
            (Err(why), None) => return blocked(id, &one.title, why),
            (_, why) => return blocked(id, &one.title, why.unwrap_or_default()),
        };
        let before = stored.agents.get(&one.id);
        let mut after = setup.over(before);
        let mut notes = setup.notes.clone();
        if needed.contains(&one.id) {
            after.enabled = true;
            notes.push("It stays on, because RustyCrew uses it by default.".into());
        }
        let missing = setup.secrets.iter().filter(|name| {
            before.is_none_or(|agent| !agent.env.contains_key(*name))
        });
        let missing: Vec<&str> = missing.map(String::as_str).collect();
        match missing.as_slice() {
            [] => {}
            [one] => notes.push(format!(
                "{one} is a secret in T3 Code, so its value was not read. Type it again in Settings > Agents."
            )),
            all => notes.push(format!(
                "{} are secrets in T3 Code, so their values were not read. Type them again in Settings > Agents.",
                all.join(", ")
            )),
        }
        let is_new = before.is_none() && !setup.built_in;
        let changes = changes(before, &after, is_new);
        let state = match (changes.is_empty(), is_new) {
            (true, _) => ImportState::Same,
            (_, true) => ImportState::New,
            _ => ImportState::Change,
        };
        ImportLine {
            state,
            changes,
            notes,
            wanted: state.is_open(),
            ..line(id, &one.title)
        }
    });
    lines.collect()
}

/// Every difference, with commands in full and variables by name only.
fn changes(
    before: Option<&AgentSettings>,
    after: &AgentSettings,
    is_new: bool,
) -> Vec<ImportChange> {
    let default = AgentSettings::default();
    let before = before.unwrap_or(&default);
    let mut out = Vec::new();
    let mut add = |label: &str, from: String, to: String| {
        if from != to {
            let from = Some(from).filter(|text| !text.is_empty() && !is_new);
            out.push(change(
                label,
                from,
                if to.is_empty() { "None".into() } else { to },
            ));
        }
    };
    add("Name", before.name.clone(), after.name.clone());
    let state = |on: bool| if on { "On" } else { "Off" }.to_owned();
    if before.enabled != after.enabled {
        add("Turned on", state(before.enabled), state(after.enabled));
    }
    add("Program", before.command.clone(), after.command.clone());
    if before.chrome != after.chrome {
        add(
            "Claude in Chrome",
            state(before.chrome),
            state(after.chrome),
        );
    }
    add("Arguments", joined(&before.args), joined(&after.args));
    add(
        "Models added",
        before.extra_models.join(", "),
        after.extra_models.join(", "),
    );
    for (name, value) in &after.env {
        let old = before.env.get(name);
        if old == Some(value) {
            continue;
        }
        let from = old.map(|_| "another value".to_owned());
        // These are folders, and which one it is decides whether the agent is signed in.
        let shown = matches!(
            name.as_str(),
            "CLAUDE_CONFIG_DIR" | "CODEX_HOME" | SQLITE_HOME
        );
        let to = if shown {
            value.as_str()
        } else {
            "value not shown"
        };
        out.push(change(name, from, to));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_split_like_in_t3_code() {
        for (line, args) in [
            ("", &[][..]),
            ("   ", &[]),
            ("--chrome", &["--chrome"]),
            ("  -a\t'b c'  \"d \\\" e\" ", &["-a", "b c", "d \" e"]),
            (r"C:\dir\x a\ b", &[r"C:\dir\x", "a b"]),
            (r"'\' é", &[r"\", "é"]),
            ("a'b'\"c\"", &["abc"]),
            ("--empty '' x", &["--empty", "", "x"]),
            ("'open end", &["open end"]),
            ("end\\", &["end\\"]),
        ] {
            assert_eq!(split(line), args, "{line}");
        }
        let args = ["-a", "b c", ""].map(str::to_owned);
        assert_eq!(joined(&args), "-a \"b c\" \"\"");
    }

    #[test]
    fn ids_are_valid_and_nobody_elses() {
        let mut taken = Vec::new();
        for (instance, id) in [
            ("Claude_Work", "claude_work"),
            ("claude", "claude-t3"),
            ("gemini", "gemini-t3"),
            ("CLAUDE_WORK", "claude_work-t3"),
            ("claude_WORK", "claude_work-t3-2"),
            ("été", "t3--t-"),
        ] {
            let found = one(
                instance,
                &Value::Null,
                free_id(instance, &taken),
                Path::new("/"),
            );
            assert_eq!(found.id.as_str(), id);
            assert!(check_id(&found.id));
            taken.push(found);
        }
        assert!(check_id(&free_id(&"X".repeat(200), &taken)));
        assert!(check_id(&free_id("", &taken)));
    }

    fn check_id(id: &AgentId) -> bool {
        crate::api::settings::is_agent_id(id.as_str())
    }
}
