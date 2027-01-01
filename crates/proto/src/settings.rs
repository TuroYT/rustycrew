use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Stands for a stored value the server does not reveal.
pub const HIDDEN: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";

/// Settings stored on the server and shared by every client.
/// Per-device preferences (theme, panel sizes) live in the browser.
///
/// Agent environment variables often hold API keys, so they are write-only: clients
/// only ever receive [`Settings::for_client`], and saves are a [`SettingsPatch`] followed by [`Settings::keep_hidden`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub default_config: RunConfig,
    pub default_workspace: WorkspaceKind,
    /// Prefix of generated branch names, e.g. `crew/`.
    pub branch_prefix: String,
    /// Where worktrees go. Empty means the RustyCrew data folder.
    pub worktree_root: String,
    /// Look for Claude Code's rate limit resets and use them when asked, which reads its
    /// sign-in on this machine and calls `api.anthropic.com`.
    pub claude_resets: bool,
    /// Go on by itself with a thread that the usage limit stopped, once the limit is over.
    pub auto_resume: bool,
    /// Go on by itself with the threads that were at work when RustyCrew closed.
    pub resume_after_restart: bool,
    /// Name new threads and draft commit messages with this agent. `None` uses plain heuristics.
    pub writer: Option<WriterConfig>,
    /// Extra instructions for commit messages and pull requests.
    pub commit_instructions: String,
    /// Settle threads idle for this many days. 0 disables it.
    pub settle_after_days: u32,
    /// Settle a thread once its pull request is merged or closed.
    pub settle_on_merge: bool,
    /// Wake the agent of every thread whose pull request needs work. A thread can say otherwise.
    pub watch_pull_requests: bool,
    /// What wakes it: a failed check, and a review or a comment.
    pub wake_on_checks: bool,
    pub wake_on_reviews: bool,
    /// Logins of the bots whose reviews wake it. Others are not heard.
    pub wake_bots: Vec<String>,
    /// The choices of the snooze menu. It may be empty: a date of one's own stays.
    pub snooze_presets: Vec<SnoozePreset>,
    /// Models the user starred, in the order they were added.
    pub favorite_models: Vec<FavoriteModel>,
    /// Give agents the RustyCrew tools (list threads, delegate work, schedule).
    pub agent_tools: bool,
    /// The browser that threads share with their agents.
    pub browser: BrowserSettings,
    pub dictation: DictationSettings,
    /// Keep the machine from sleeping while an agent works.
    pub keep_awake: bool,
    /// Ask GitHub once a day whether there is a newer RustyCrew.
    pub check_updates: bool,
    /// Shell for terminals. Empty uses the login shell.
    pub shell: String,
    /// Agents besides the built-in ones, and overrides of the built-in ones.
    pub agents: BTreeMap<AgentId, AgentSettings>,
    /// MCP servers given to every agent, by name. Those of the agents' own files are not here.
    pub mcp_servers: BTreeMap<String, McpServer>,
    /// The old form of the shortcuts: command name to shortcut, e.g. `palette.open` to
    /// `mod+k`, empty string unbinds. Clients receive it empty, with its content moved to
    /// `keybinding_rules`; a save that still carries one is moved there too.
    pub keybindings: BTreeMap<String, String>,
    /// The user's shortcuts as an ordered list, several per command, each with its own
    /// condition. A command starting with `-` removes earlier rules, see [`Keybinding`].
    /// Clients save the whole list.
    pub keybinding_rules: Vec<Keybinding>,
}

/// Most names in [`Settings::wake_bots`].
pub const MAX_BOTS: usize = 20;

/// The login of an account on GitHub, as the API writes it: a bot has no `[bot]` at its end.
pub fn is_login(text: &str) -> bool {
    (1..=100).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_config: RunConfig {
                agent: AgentId::new("claude"),
                model: None,
                effort: None,
                mode: PermissionMode::Supervised,
                plan: false,
                options: BTreeMap::new(),
            },
            default_workspace: WorkspaceKind::Local,
            branch_prefix: "crew/".into(),
            worktree_root: String::new(),
            claude_resets: false,
            auto_resume: true,
            resume_after_restart: true,
            writer: None,
            commit_instructions: String::new(),
            settle_after_days: 7,
            settle_on_merge: true,
            watch_pull_requests: false,
            wake_on_checks: true,
            wake_on_reviews: true,
            wake_bots: Vec::new(),
            snooze_presets: SnoozePreset::defaults(),
            favorite_models: Vec::new(),
            agent_tools: true,
            browser: BrowserSettings::default(),
            dictation: DictationSettings::default(),
            keep_awake: true,
            check_updates: true,
            shell: String::new(),
            agents: BTreeMap::new(),
            mcp_servers: BTreeMap::new(),
            keybindings: BTreeMap::new(),
            keybinding_rules: Vec::new(),
        }
    }
}

impl Settings {
    /// Whether the server follows this plan by itself.
    pub fn resumes(&self, plan: &AutoResume) -> bool {
        match plan.restart {
            true => self.resume_after_restart,
            false => self.auto_resume,
        }
    }

    /// The user's shortcuts in force: the old map first, then the rules, removals applied.
    pub fn shortcuts(&self) -> Vec<Keybinding> {
        let mut rules = keys::from_map(&self.keybindings);
        rules.extend(self.keybinding_rules.iter().cloned());
        keys::resolve(&rules)
    }

    /// Moves what the old map says into the rules, in front of them: what a client wrote
    /// as a rule comes later and wins. Does nothing once the map is empty, and keeps
    /// [`Settings::shortcuts`] as it was.
    pub fn migrate_keybindings(&mut self) {
        if self.keybindings.is_empty() {
            return;
        }
        let mut rules = keys::from_map(&std::mem::take(&mut self.keybindings));
        rules.append(&mut self.keybinding_rules);
        self.keybinding_rules = rules;
    }

    /// The copy to send to a client. Read-only devices do not see launch arguments either.
    pub fn for_client(&self, access: Access) -> Self {
        let mut shown = self.clone();
        shown.migrate_keybindings();
        for agent in shown.agents.values_mut() {
            agent.env.values_mut().for_each(|v| *v = HIDDEN.into());
            if access == Access::ReadOnly {
                agent.args.iter_mut().for_each(|v| *v = HIDDEN.into());
            }
        }
        for server in shown.mcp_servers.values_mut() {
            let secrets = server.env.values_mut().chain(server.headers.values_mut());
            secrets.for_each(|v| *v = HIDDEN.into());
            if access == Access::ReadOnly {
                server.args.iter_mut().for_each(|v| *v = HIDDEN.into());
                if !server.url.is_empty() {
                    server.url = HIDDEN.into();
                }
            }
        }
        shown
    }

    /// Puts back the stored values a client sent unchanged as [`HIDDEN`].
    /// A hidden variable that is not stored is dropped.
    pub fn keep_hidden(mut self, stored: &Self) -> Self {
        for (id, agent) in &mut self.agents {
            put_back(
                &mut agent.env,
                stored.agents.get(id).map(|known| &known.env),
            );
        }
        for (name, server) in &mut self.mcp_servers {
            let known = stored.mcp_servers.get(name);
            put_back(&mut server.env, known.map(|known| &known.env));
            put_back(&mut server.headers, known.map(|known| &known.headers));
        }
        self
    }
}

fn put_back(values: &mut BTreeMap<String, String>, known: Option<&BTreeMap<String, String>>) {
    values.retain(|name, value| {
        if value != HIDDEN {
            return true;
        }
        match known.and_then(|known| known.get(name)) {
            Some(real) => {
                value.clone_from(real);
                true
            }
            None => false,
        }
    });
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FavoriteModel {
    pub agent: AgentId,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriterConfig {
    pub agent: AgentId,
    pub model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    pub enabled: bool,
    /// Display name. Empty keeps the built-in one.
    pub name: String,
    /// Required for custom agents, ignored for built-in ones.
    pub driver: Option<Driver>,
    /// Executable name or path. Empty keeps the built-in one.
    pub command: String,
    /// Arguments added to the driver's own.
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Model ids offered besides those the agent lists.
    pub extra_models: Vec<String>,
    /// Connect Claude Code to the browser of this machine through its extension. Only for
    /// [`Driver::Claude`].
    pub chrome: bool,
    /// Have Claude Code write scripts that make several tool calls. Only for
    /// [`Driver::Claude`].
    pub code_mode: bool,
    /// MCP servers that the agent starts without, by name.
    pub mcp_off: Vec<String>,
    /// Skills that it starts without, by [`crate::ToolSkill::key`].
    pub skills_off: Vec<String>,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            name: String::new(),
            driver: None,
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            extra_models: Vec::new(),
            chrome: false,
            code_mode: false,
            mcp_off: Vec::new(),
            skills_off: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_env(value: &str) -> Settings {
        let agent = AgentSettings {
            args: vec!["--key=abc".into()],
            env: [("API_KEY".to_owned(), value.to_owned())].into(),
            ..Default::default()
        };
        Settings {
            agents: [(AgentId::new("claude"), agent)].into(),
            ..Default::default()
        }
    }

    fn rule(key: &str, command: &str) -> Keybinding {
        Keybinding {
            key: key.into(),
            command: command.into(),
            when: None,
        }
    }

    #[test]
    fn the_old_map_moves_into_the_rules_without_changing_what_is_in_force() {
        let old = Settings {
            keybindings: [
                ("a".to_owned(), "mod+a".to_owned()),
                ("b".to_owned(), String::new()),
            ]
            .into(),
            keybinding_rules: vec![rule("mod+x", "a"), rule("mod+a", "-a")],
            ..Default::default()
        };
        let mut moved = old.clone();
        moved.migrate_keybindings();
        assert!(moved.keybindings.is_empty());
        assert_eq!(
            moved.keybinding_rules,
            [
                rule("mod+a", "a"),
                rule("", "-b"),
                rule("mod+x", "a"),
                rule("mod+a", "-a")
            ]
        );
        assert_eq!(moved.shortcuts(), old.shortcuts());
        assert_eq!(moved.shortcuts(), [rule("mod+x", "a")]);
        // Doing it again changes nothing.
        let mut again = moved.clone();
        again.migrate_keybindings();
        assert_eq!(again, moved);
        // Clients are sent the moved form, whatever their access.
        for access in [Access::Full, Access::ReadOnly] {
            assert_eq!(
                old.for_client(access).keybinding_rules,
                moved.keybinding_rules
            );
            assert!(old.for_client(access).keybindings.is_empty());
        }
    }

    #[test]
    fn removing_the_last_rule_does_not_bring_the_old_map_back() {
        let stored = Settings {
            keybindings: [("a".to_owned(), "mod+a".to_owned())].into(),
            ..Default::default()
        };
        // A client took what it was sent, deleted the only rule and saved.
        let mut sent = stored.for_client(Access::Full);
        sent.keybinding_rules.clear();
        let mut saved = sent.keep_hidden(&stored);
        saved.migrate_keybindings();
        assert!(saved.shortcuts().is_empty());
    }

    #[test]
    fn a_setting_that_no_longer_exists_does_no_harm() {
        let mut stored = serde_json::to_value(with_env("x")).unwrap();
        stored["agent_updates"] = false.into();
        let read: Settings = serde_json::from_value(stored).unwrap();
        assert_eq!(read, with_env("x"));
    }

    #[test]
    fn the_modes_of_claude_code_are_off_in_older_settings() {
        // As 0.1.1 wrote them.
        let stored = r#"{"agents":{"claude":{"enabled":true,"name":"","driver":null,
            "command":"","args":["--verbose"],"env":{},"extra_models":["x"]}}}"#;
        let read: Settings = serde_json::from_str(stored).unwrap();
        let claude = &read.agents[&AgentId::new("claude")];
        assert_eq!(claude.args, ["--verbose"]);
        assert!(!claude.chrome && !claude.code_mode);
        assert_eq!(
            AgentSettings::default(),
            serde_json::from_str("{}").unwrap()
        );
    }

    #[test]
    fn clients_never_see_secrets() {
        for access in [Access::Full, Access::ReadOnly] {
            let json = serde_json::to_string(&with_env("s3cret").for_client(access)).unwrap();
            assert!(
                json.contains("API_KEY") && !json.contains("s3cret"),
                "{json}"
            );
            assert_eq!(json.contains("--key=abc"), access == Access::Full);
        }
    }

    #[test]
    fn secrets_of_mcp_servers_stay_on_the_server() {
        let server = McpServer {
            args: vec!["--key=abc".into()],
            env: [("TOKEN".to_owned(), "s3cret".to_owned())].into(),
            url: "https://example.com/?key=abc".into(),
            headers: [("X-Key".to_owned(), "s3cret".to_owned())].into(),
            ..McpServer::default()
        };
        let mut stored = Settings::default();
        stored.mcp_servers.insert("docs".into(), server);
        for access in [Access::Full, Access::ReadOnly] {
            let shown = serde_json::to_string(&stored.for_client(access)).unwrap();
            assert!(shown.contains("TOKEN") && !shown.contains("s3cret"));
            assert_eq!(shown.contains("abc"), access == Access::Full);
        }
        let mut sent = stored.for_client(Access::Full);
        assert_eq!(sent.clone().keep_hidden(&stored), stored);
        // Another name has no stored value to take over.
        let moved = sent.mcp_servers.remove("docs").unwrap();
        sent.mcp_servers.insert("other".into(), moved);
        let saved = sent.keep_hidden(&stored);
        let other = &saved.mcp_servers["other"];
        assert!(other.env.is_empty() && other.headers.is_empty());
    }

    #[test]
    fn saving_what_was_received_changes_nothing() {
        let stored = with_env("s3cret");
        let sent = stored.for_client(Access::Full);
        assert_eq!(sent.keep_hidden(&stored), stored);
    }

    #[test]
    fn new_values_win_and_unknown_hidden_ones_are_dropped() {
        let stored = with_env("old");
        assert_eq!(with_env("new").keep_hidden(&stored), with_env("new"));
        let orphan = with_env(HIDDEN).keep_hidden(&Settings::default());
        assert!(orphan.agents[&AgentId::new("claude")].env.is_empty());
    }
}
