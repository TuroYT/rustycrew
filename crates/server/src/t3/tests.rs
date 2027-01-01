//! The whole way, from files as T3 Code writes them to what RustyCrew saves. Everything in
//! them is invented, and nothing here looks for the real ones.

use super::*;
use crate::{
    api::{
        dispatch,
        harness::{World, device},
    },
    auth::local_device,
    hub::ClientId,
};
use rustycrew_proto::rpc::*;
use serde_json::json;
use std::{fs, path::Path};

/// The home of the person. An account folder has to be absolute, which takes a drive on Windows.
const HOME: &str = if cfg!(windows) {
    r"C:\Users\ada"
} else {
    "/home/ada"
};

/// A folder of T3 Code. Projects are `(id, title, folder, others)`.
struct Theirs {
    dir: tempfile::TempDir,
}

const COLUMNS: &str = "project_id TEXT PRIMARY KEY, title TEXT, workspace_root TEXT, scripts_json TEXT, created_at TEXT, updated_at TEXT, deleted_at TEXT, default_model_selection_json TEXT, default_thread_env_mode TEXT, favicon_path TEXT, project_icon_json TEXT, pinned_at TEXT, archived_at TEXT, has_custom_title INTEGER NOT NULL DEFAULT 0";

impl Theirs {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("userdata")).unwrap();
        Self { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn put(&self, name: &str, text: impl ToString) -> &Self {
        fs::write(self.path().join("userdata").join(name), text.to_string()).unwrap();
        self
    }

    fn folder(&self, name: &str) -> String {
        let folder = self.path().join("code").join(name);
        fs::create_dir_all(&folder).unwrap();
        let folder = crate::api::paths::canonical(&folder).unwrap();
        folder.to_str().unwrap().to_owned()
    }

    fn table(&self, columns: &str) -> rusqlite::Connection {
        let path = self.path().join("userdata/statev2.sqlite");
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(&format!("CREATE TABLE projection_projects ({columns})"))
            .unwrap();
        conn
    }

    /// Rows as objects of the columns that matter.
    fn projects(&self, rows: &[Value]) -> &Self {
        let conn = self.table(COLUMNS);
        for row in rows {
            let row = row.as_object().unwrap();
            let names: Vec<&str> = row.keys().map(String::as_str).collect();
            let marks = vec!["?"; names.len()].join(", ");
            let sql = format!(
                "INSERT INTO projection_projects ({}) VALUES ({marks})",
                names.join(", ")
            );
            let values = row.values().map(|value| match value {
                Value::String(text) => rusqlite::types::Value::Text(text.clone()),
                Value::Number(n) => rusqlite::types::Value::Integer(n.as_i64().unwrap()),
                Value::Null => rusqlite::types::Value::Null,
                other => rusqlite::types::Value::Text(other.to_string()),
            });
            conn.execute(&sql, rusqlite::params_from_iter(values))
                .unwrap();
        }
        self
    }

    fn read(&self) -> Profile {
        read(self.path(), Path::new(HOME)).unwrap()
    }
}

fn find_line<'a>(plan: &'a ImportPlan, id: &str) -> &'a ImportLine {
    let mut lines = plan.lines();
    lines
        .find(|line| line.id == id)
        .unwrap_or_else(|| panic!("no line {id} in {plan:#?}"))
}

fn plan_of(theirs: &Theirs) -> ImportPlan {
    plan(&Settings::default(), &[], &theirs.read())
}

/// Someone's whole setup.
fn full() -> Theirs {
    let theirs = Theirs::new();
    let app = theirs.folder("mon café");
    let library = theirs.folder("library");
    theirs.put(
        "settings.json",
        r#"{
            // written by hand
            "defaultModelSelection": {"instanceId": "claude_Work", "model": "some-model-9", "options": [
                {"id": "effort", "value": "high"}, {"id": "fastMode", "value": true}, {"id": "contextWindow", "value": "1m"}]},
            "defaultRuntimeMode": "auto-accept-edits",
            "defaultThreadEnvMode": "worktree",
            "branchNamePrefix": "ada",
            "worktreesDirectory": "~/trees",
            "sidebarAutoSettleAfterDays": null,
            "textGenerationModelSelection": {"provider": "codex", "model": "small"},
            "sourceControlWritingStyle": {"mode": "custom", "customInstructions": "Écris court."},
            "favorites": [{"provider": "codex", "model": "a"}, {"provider": "cursor", "model": "b"}],
            "mcpServers": {"x": {}},
            "somethingNew": {"deep": [1, 2, 3]},
            "providerInstances": {
                "claudeAgent": {"driver": "claudeAgent", "displayName": "Claude", "config": {"launchArgs": "--chrome --name 'a b'"}},
                "claude_Work": {"driver": "claudeAgent", "displayName": "Claude work",
                    "environment": [
                        {"name": "PLAIN", "value": "visible-value", "sensitive": false},
                        {"name": "ANTHROPIC_KEY", "value": "plain-secret", "sensitive": true},
                        {"name": "OTHER_KEY", "value": "", "sensitive": false, "secret": "op://x"}],
                    "config": {"homePath": "~/.claude-work", "customModels": ["m1", {"slug": "m2"}, "m1"]}},
                "codex": {"driver": "codex", "enabled": true, "config": {"binaryPath": "/opt/codex é", "homePath": "", "shadowHomePath": "~/.codex-two"}},
                "tool": {"driver": "acpRegistry", "config": {"source": "local", "commandPath": "/opt/tool", "commandArgs": ["--acp", "a b"]}},
                "loaded": {"driver": "acpRegistry", "config": {"agentId": "devin"}},
                "cursor": {"driver": "cursor"},
            },
        }"#,
    );
    theirs.put(
        "client-settings.json",
        json!({"settings": {"chatWidth": "wide", "fontSizePrompt": 14, "contrast": 1, "appearanceContrast": 999, "fontFamilyCode": "Été Mono"}}),
    );
    theirs.put(
        "keybindings.json",
        json!([
            {"key": "mod+b", "command": "sidebar.toggle"},
            {"key": "mod+shift+y", "command": "diff.toggle", "when": "!terminalFocus"},
            {"key": "mod+shift+j", "command": "preview.toggle"}
        ]),
    );
    theirs.projects(&[
        json!({"project_id": "p1", "title": "Café ☕", "workspace_root": app, "created_at": "2", "has_custom_title": 1,
            "scripts_json": [{"id": "t", "name": "Test", "command": "npm test", "icon": "test", "runOnWorktreeCreate": true},
                             {"id": "u", "name": "", "command": "x"}],
            "default_model_selection_json": {"instanceId": "codex", "model": "big"}, "default_thread_env_mode": "local",
            "project_icon_json": {"type": "emoji"}}),
        json!({"project_id": "p2", "title": "library", "workspace_root": library, "created_at": "1"}),
        json!({"project_id": "p3", "title": "twice", "workspace_root": library, "created_at": "3"}),
        json!({"project_id": "p4", "title": "gone", "workspace_root": format!("{library}-gone"), "created_at": "4"}),
        json!({"project_id": "p5", "title": "deleted", "workspace_root": library, "created_at": "5", "deleted_at": "6"}),
        json!({"project_id": "p6", "title": "archived", "workspace_root": library, "created_at": "5", "archived_at": "6"}),
    ]);
    theirs
}

#[test]
fn a_whole_setup_is_previewed() {
    let theirs = full();
    let plan = plan_of(&theirs);
    let line = |id: &str| find_line(&plan, id);

    let work = line("agent:claude_Work");
    assert_eq!((work.state, work.wanted), (ImportState::New, true));
    let told = |line: &ImportLine, label: &str| {
        let change = line.changes.iter().find(|change| change.label == label);
        change.map(|change| change.to.clone())
    };
    assert_eq!(told(work, "Program").as_deref(), Some("claude"));
    let config = told(work, "CLAUDE_CONFIG_DIR").unwrap();
    assert_eq!(Path::new(&config), Path::new(HOME).join(".claude-work"));
    assert_eq!(told(work, "PLAIN").as_deref(), Some("value not shown"));
    assert_eq!(told(work, "Models added").as_deref(), Some("m1, m2"));
    assert!(work.notes[0].contains("ANTHROPIC_KEY, OTHER_KEY"));
    assert_eq!(
        told(line("agent:claudeAgent"), "Arguments").as_deref(),
        Some("--name \"a b\"")
    );
    assert_eq!(
        told(line("agent:claudeAgent"), "Claude in Chrome").as_deref(),
        Some("On")
    );
    let codex = line("agent:codex");
    assert_eq!(told(codex, "Program").as_deref(), Some("/opt/codex é"));
    assert!(codex.notes.is_empty());
    assert_eq!(
        told(line("agent:tool"), "Arguments").as_deref(),
        Some("--acp \"a b\"")
    );
    for other in ["agent:loaded", "agent:cursor"] {
        assert_eq!(line(other).state, ImportState::Blocked);
    }

    assert_eq!(
        line("setting:model").changes[0].to,
        "claude_work, some-model-9, high effort, fast on"
    );
    assert_eq!(line("setting:settle-after").changes[0].to, "Never");
    assert_eq!(
        line("setting:branch-prefix").changes[0].from.as_deref(),
        Some("crew/")
    );
    assert_eq!(
        line("pref:chat_width").pref.as_ref().unwrap().value,
        json!("wide")
    );
    assert!(!line("pref:prompt_size").wanted, "nobody chose it");
    assert_eq!(line("pref:contrast").state, ImportState::Blocked);

    assert_eq!(line("key:mod+b:sidebar.toggle:").state, ImportState::Same);
    assert_eq!(
        line("key:mod+shift+y:diff.toggle:!terminalFocus").state,
        ImportState::New
    );

    let projects = &plan.groups[0];
    assert_eq!(projects.area, ImportArea::Projects);
    let ids: Vec<&str> = projects.lines.iter().map(|line| line.id.as_str()).collect();
    assert_eq!(
        ids,
        ["project:p2", "project:p1", "project:p3", "project:p4"]
    );
    let cafe = line("project:p1");
    assert_eq!(
        told(cafe, "Action “Test”").as_deref(),
        Some("npm test (runs in each new worktree) [test]")
    );
    assert_eq!(
        cafe.notes.len(),
        1,
        "the script without a name: {:?}",
        cafe.notes
    );
    assert!(line("project:p3").notes[0].contains("same folder"));
    assert!(line("project:p4").notes[0].contains("no longer exists"));
    assert!(
        plan.notes
            .iter()
            .any(|note| note.contains("1 archived project"))
    );
    assert_eq!(plan.left_out, ["MCP servers", "Project icons"]);
    // What is secret, and what is only private, is nowhere.
    let sent = serde_json::to_string(&plan).unwrap();
    for value in ["plain-secret", "visible-value", "op://x"] {
        assert!(!sent.contains(value), "{value}");
    }
}

#[tokio::test]
async fn two_accounts_in_one_folder_do_not_stop_the_rest() {
    let world = World::new().await;
    let theirs = Theirs::new();
    let folder = theirs.folder("account");
    let claude = |home: &str| json!({ "driver": "claudeAgent", "config": { "homePath": home } });
    theirs.put(
        "settings.json",
        json!({
            "branchNamePrefix": "ada",
            "defaultModelSelection": { "instanceId": "two", "model": "m" },
            "providerInstances": { "one": claude(&folder), "two": claude(&folder) },
        }),
    );
    let plan = plan_of(&theirs);
    assert_eq!(find_line(&plan, "agent:one").state, ImportState::New);
    let two = find_line(&plan, "agent:two");
    assert_eq!(two.state, ImportState::Blocked);
    assert!(two.notes[0].contains("already belongs to"), "{two:?}");

    let stored = world.app.store.settings().await.unwrap();
    let (next, _) = settings(&stored, &theirs.read(), Pick::All);
    assert!(!next.agents.contains_key(&AgentId::new("two")));
    assert_ne!(next.default_config.agent.as_str(), "two");
    let saved = world.save(next).await.unwrap();
    assert!(saved.agents.contains_key(&AgentId::new("one")));
    assert!(saved.branch_prefix.starts_with("ada"));
}

#[test]
fn what_is_absent_is_never_filled_in() {
    let theirs = Theirs::new();
    theirs.put("settings.json", "{}");
    let plan = plan_of(&theirs);
    assert!(plan.groups.is_empty(), "{plan:#?}");
    assert!(plan.notes[0].contains("browser"));
    let (settings, _) = settings(&Settings::default(), &theirs.read(), Pick::All);
    assert_eq!(settings, Settings::default());
}

#[test]
fn a_folder_without_data_and_files_that_are_broken() {
    let theirs = Theirs::new();
    let error = read(theirs.path(), Path::new(HOME)).unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
    assert!(read(&theirs.path().join("none"), Path::new("/")).is_err());

    theirs
        .put("settings.json", "{ \"defaultRuntimeMode\": secret-word }")
        .put("client-settings.json", "[]")
        .put("keybindings.json", "{}")
        .put(
            "statev2.sqlite",
            "this is not a database at all, and it is long enough to be looked at",
        );
    let plan = plan_of(&theirs);
    assert!(plan.groups.is_empty());
    let notes = plan.notes.join("\n");
    for name in [
        "settings.json",
        "client-settings.json",
        "keybindings.json",
        "The projects",
    ] {
        assert!(notes.contains(name), "{name}: {notes}");
    }
    assert!(!notes.contains("secret-word"));
}

#[test]
fn half_of_a_file_still_counts() {
    let theirs = Theirs::new();
    theirs.put(
        "settings.json",
        json!({"defaultRuntimeMode": "yolo", "branchNamePrefix": "a b", "defaultThreadEnvMode": 3,
            "sidebarAutoSettleOnMerge": false, "defaultModelSelection": {"instanceId": "nobody", "model": "x"},
            "providerInstances": {"a": 1, "codex": {"driver": "codex", "config": {"customModels": "x"},
                "environment": [{"name": "NOT A NAME", "value": "v"}]}}}),
    );
    let plan = plan_of(&theirs);
    for id in ["mode", "branch-prefix", "workspace", "model"] {
        let line = find_line(&plan, &format!("setting:{id}"));
        assert_eq!(line.state, ImportState::Blocked, "{id}");
    }
    assert_eq!(
        find_line(&plan, "setting:settle-merged").state,
        ImportState::Change
    );
    assert_eq!(find_line(&plan, "agent:a").state, ImportState::Blocked);
    assert_eq!(find_line(&plan, "agent:codex").state, ImportState::Blocked);
}

#[test]
fn settings_and_projects_of_older_versions_are_read() {
    let theirs = Theirs::new();
    let folder = theirs.folder("old");
    theirs
        .put(
            "settings.json",
            json!({"providers": {"claudeAgent": {"binaryPath": "/opt/claude"}, "cursor": {"enabled": true}},
                "sourceControlWritingStyle": "Short.",
                "defaultModelSelection": {"provider": "claudeAgent", "model": "m", "options": {"effort": "low"}}}),
        )
        .put("client-settings.json", json!({"diffLayout": "split"}));
    let conn = theirs.table("project_id TEXT, title TEXT, workspace_root TEXT, scripts_json TEXT, created_at TEXT, deleted_at TEXT");
    conn.execute(
        "INSERT INTO projection_projects VALUES ('p', 'Old', ?1, 'not json', '1', NULL)",
        [&folder],
    )
    .unwrap();
    drop(conn);
    let plan = plan_of(&theirs);
    assert_eq!(
        find_line(&plan, "agent:claudeAgent").changes[0].to,
        "/opt/claude"
    );
    assert_eq!(
        find_line(&plan, "setting:model").changes[0].to,
        "claude, m, low effort"
    );
    assert_eq!(
        find_line(&plan, "setting:commit-instructions").changes[0].to,
        "Short."
    );
    assert!(find_line(&plan, "pref:diff_layout").wanted);
    assert_eq!(find_line(&plan, "project:p").state, ImportState::New);
}

#[test]
fn the_default_agent_stays_on() {
    let theirs = Theirs::new();
    theirs.put(
        "settings.json",
        json!({"providerInstances": {"claudeAgent": {"driver": "claudeAgent", "enabled": false},
            "codex": {"driver": "codex", "enabled": false}}}),
    );
    let (next, _) = settings(&Settings::default(), &theirs.read(), Pick::All);
    let is_on = |id: &str| crate::catalog::can_start(&id.into(), &next);
    assert!(is_on("claude") && !is_on("codex"));
    let plan = plan_of(&theirs);
    let claude = find_line(&plan, "agent:claudeAgent");
    assert_eq!(claude.state, ImportState::Same);
    assert!(claude.notes[0].contains("stays on"));
}

#[test]
fn the_browser_of_claude_code_is_a_switch_and_not_an_argument() {
    let theirs = Theirs::new();
    let claude = |args: &str| json!({"driver": "claudeAgent", "config": {"launchArgs": args}});
    theirs.put(
        "settings.json",
        json!({"providerInstances": {"claudeAgent": claude("--chrome"),
            "both": claude("--chrome --no-chrome"),
            "codex": {"driver": "codex", "config": {"launchArgs": "--chrome"}}}}),
    );
    // What an earlier import left behind.
    let mut stored = Settings::default();
    let old = AgentSettings {
        args: vec!["--chrome".into()],
        ..AgentSettings::default()
    };
    stored.agents.insert("claude".into(), old);
    let (next, _) = settings(&stored, &theirs.read(), Pick::All);
    let agent = |id: &str| &next.agents[&AgentId::new(id)];
    assert!(agent("claude").chrome && agent("claude").args.is_empty());
    assert!(!agent("both").chrome);
    assert_eq!(agent("both").args, ["--chrome", "--no-chrome"]);
    assert!(!agent("codex").chrome);
    assert_eq!(agent("codex").args, ["--chrome"]);
    let again = plan(&next, &[], &theirs.read());
    for id in ["claudeAgent", "both", "codex"] {
        let line = find_line(&again, &format!("agent:{id}"));
        assert_eq!(line.state, ImportState::Same, "{id}: {:?}", line.changes);
    }
}

#[test]
fn what_an_agent_has_anyway_is_no_change() {
    let theirs = Theirs::new();
    theirs.put(
        "settings.json",
        json!({"providerInstances": {
            "claudeAgent": {"driver": "claudeAgent", "displayName": "Claude Code", "config": {"binaryPath": "claude"}},
            "codex": {"driver": "codex", "config": {"binaryPath": "codex"}},
            "opencode": {"driver": "opencode", "enabled": true, "displayName": "OpenCode",
                "config": {"binaryPath": "opencode", "serverUrl": "", "serverPassword": "", "customModels": []}}}}),
    );
    let ids = ["claudeAgent", "codex", "opencode"];
    let plan = plan_of(&theirs);
    for id in ids {
        let line = find_line(&plan, &format!("agent:{id}"));
        assert_eq!(line.state, ImportState::Same, "{id}: {:?}", line.changes);
    }
    let (next, _) = settings(&Settings::default(), &theirs.read(), Pick::All);
    assert_eq!(next, Settings::default());

    // Against another choice made here, the same words are a change.
    let mut stored = Settings::default();
    let other = AgentSettings {
        name: "Mine".into(),
        command: "/opt/mine".into(),
        ..AgentSettings::default()
    };
    stored.agents.insert("opencode".into(), other);
    let (next, _) = settings(&stored, &theirs.read(), Pick::All);
    let agent = &next.agents[&AgentId::new("opencode")];
    assert_eq!(
        (agent.name.as_str(), agent.command.as_str()),
        ("OpenCode", "opencode")
    );
}

#[test]
fn copilot_keeps_its_name_and_a_second_one_speaks_acp() {
    let theirs = Theirs::new();
    let copilot =
        |binary: &str| json!({"driver": "githubCopilot", "config": {"binaryPath": binary}});
    theirs.put(
        "settings.json",
        json!({"providerInstances": {"githubCopilot": copilot("copilot"),
            "copilot": copilot("/opt/copilot")}}),
    );
    let (next, _) = settings(&Settings::default(), &theirs.read(), Pick::All);
    assert!(
        !next.agents.contains_key(&AgentId::new("copilot")),
        "the built-in one"
    );
    let second = &next.agents[&AgentId::new("copilot-t3")];
    assert_eq!(second.driver, Some(Driver::Acp));
    assert_eq!(second.command, "/opt/copilot");
    assert_eq!(second.args, ["--acp"]);
}

#[test]
fn worktrees_are_not_projects() {
    let theirs = Theirs::new();
    let own = theirs.path().join("worktrees/app/one");
    fs::create_dir_all(&own).unwrap();
    let linked = theirs.folder("linked");
    fs::write(
        Path::new(&linked).join(".git"),
        "gitdir: /x/app/.git/worktrees/linked\n",
    )
    .unwrap();
    let submodule = theirs.folder("submodule");
    fs::write(
        Path::new(&submodule).join(".git"),
        "gitdir: ../.git/modules/submodule\n",
    )
    .unwrap();
    theirs.projects(&[
        json!({"project_id": "own", "title": "a", "workspace_root": own.to_str().unwrap(), "created_at": "1"}),
        json!({"project_id": "linked", "title": "b", "workspace_root": linked, "created_at": "2"}),
        json!({"project_id": "submodule", "title": "c", "workspace_root": submodule, "created_at": "3"}),
        json!({"project_id": "windows", "title": "", "workspace_root": r"Q:\Ada\Été", "created_at": "4"}),
    ]);
    let plan = plan_of(&theirs);
    for id in ["own", "linked"] {
        assert!(find_line(&plan, &format!("project:{id}")).notes[0].contains("worktree"));
    }
    assert_eq!(
        find_line(&plan, "project:submodule").state,
        ImportState::New
    );
    let windows = find_line(&plan, "project:windows");
    assert_eq!(
        (windows.title.as_str(), windows.state),
        ("Été", ImportState::Blocked)
    );
}

/// Calls as the command line of this machine does.
async fn call<R: Rpc>(world: &World, call: R) -> Result<R::Output, RpcError> {
    let reply = dispatch(&world.app, ClientId(0), &local_device(), call.into_call()).await?;
    Ok(serde_json::from_value(reply).unwrap())
}

fn listing(folder: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let entries = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path());
    let mut all: Vec<_> = entries
        .map(|path| (path.clone(), fs::read(path).unwrap()))
        .collect();
    all.sort();
    all
}

#[tokio::test]
async fn importing_does_what_the_preview_says_and_nothing_the_second_time() {
    let world = World::new().await;
    let theirs = full();
    let before = listing(&theirs.path().join("userdata"));
    let folder = Some(theirs.path().to_str().unwrap().to_owned());
    let preview = || ImportPreview {
        folder: folder.clone(),
    };
    let first = call(&world, preview()).await.unwrap();
    let lines: Vec<String> = first
        .lines()
        .filter(|line| line.wanted && line.pref.is_none())
        .map(|line| line.id.clone())
        .collect();
    let apply = ImportApply {
        folder: folder.clone(),
        lines: lines.clone(),
        trust: first
            .lines()
            .filter_map(|line| line.untrusted.clone())
            .collect(),
    };
    let unasked = ImportApply {
        lines: lines
            .iter()
            .filter(|id| id.starts_with("project:"))
            .cloned()
            .collect(),
        trust: Vec::new(),
        ..apply.clone()
    };
    let refused = call(&world, unasked).await.unwrap();
    assert_eq!((refused.done.len(), refused.failed.len()), (0, 2));
    assert_eq!(world.app.store.projects().await.unwrap().len(), 1);
    let result = call(&world, apply.clone()).await.unwrap();
    assert!(result.failed.is_empty(), "{:#?}", result.failed);
    assert_eq!(result.done.len(), lines.len());

    let settings = world.app.store.settings().await.unwrap();
    assert_eq!(settings.default_config.agent.as_str(), "claude_work");
    assert_eq!(settings.default_config.mode, PermissionMode::AcceptEdits);
    let work = &settings.agents[&"claude_work".into()];
    assert_eq!(work.env["PLAIN"], "visible-value");
    assert!(!work.env.contains_key("ANTHROPIC_KEY") && !work.env.contains_key("OTHER_KEY"));
    let projects = world.app.store.projects().await.unwrap();
    let cafe = projects
        .iter()
        .find(|project| project.name == "Café ☕")
        .unwrap();
    assert_eq!(cafe.actions.len(), 1);
    assert_eq!(cafe.actions[0].icon, Some(ActionIcon::Test));
    assert_eq!(
        cafe.default_config.as_ref().unwrap().agent.as_str(),
        "codex"
    );
    assert_eq!(projects.len(), 3, "the one of the test and two more");

    let second = call(&world, preview()).await.unwrap();
    for line in second.lines().filter(|line| line.pref.is_none()) {
        assert!(!line.wanted, "{line:#?}");
    }
    let again = call(&world, apply).await.unwrap();
    assert!(
        again.done.is_empty() && again.failed.is_empty(),
        "{again:#?}"
    );
    assert_eq!(world.app.store.settings().await.unwrap(), settings);
    assert_eq!(world.app.store.projects().await.unwrap(), projects);
    assert_eq!(listing(&theirs.path().join("userdata")), before);
}

#[tokio::test]
async fn only_the_chosen_lines_are_taken_and_a_missing_agent_says_so() {
    let world = World::new().await;
    let theirs = full();
    let before = world.app.store.settings().await.unwrap();
    let choose = |lines: &[&str]| ImportApply {
        folder: Some(theirs.path().to_str().unwrap().to_owned()),
        lines: lines.iter().map(|id| (*id).to_owned()).collect(),
        trust: Vec::new(),
    };
    let nothing = call(&world, choose(&[])).await.unwrap();
    assert_eq!(nothing, ImportResult::default());
    // Its agent was not chosen.
    let result = call(
        &world,
        choose(&["setting:model", "setting:workspace", "no such line"]),
    )
    .await
    .unwrap();
    assert_eq!(result.done.len(), 1);
    assert_eq!(result.failed[0].id, "setting:model");
    let after = world.app.store.settings().await.unwrap();
    let expected = Settings {
        default_workspace: WorkspaceKind::Worktree,
        ..before
    };
    assert_eq!(after, expected);
}

#[tokio::test]
async fn only_this_machine_may_import() {
    let world = World::new().await;
    let theirs = full();
    let folder = Some(theirs.path().to_str().unwrap().to_owned());
    let preview = ImportPreview {
        folder: folder.clone(),
    };
    let apply = ImportApply {
        folder,
        lines: vec!["setting:workspace".into()],
        trust: Vec::new(),
    };
    let (client, _frames) = world.app.hub.connect();
    for access in [Access::Full, Access::ReadOnly] {
        let device = device(access);
        for call in [preview.clone().into_call(), apply.clone().into_call()] {
            let error = dispatch(&world.app, client, &device, call)
                .await
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::Forbidden);
        }
        let found = dispatch(&world.app, client, &device, ImportFind {}.into_call())
            .await
            .unwrap();
        assert_eq!(found, json!({"here": false, "folder": null}));
    }
    world.app.hub.mark_local(client);
    let here = dispatch(
        &world.app,
        client,
        &device(Access::Full),
        preview.clone().into_call(),
    )
    .await;
    assert!(here.is_ok());
    // Watching only is not enough on this machine either.
    let watching = dispatch(
        &world.app,
        client,
        &device(Access::ReadOnly),
        preview.into_call(),
    )
    .await;
    assert!(watching.is_err());
    assert!(ImportFind {}.into_call().needs_full_access());
    for folder in ["relative", "~ada/x", "/a\0b", "/no/such/folder"] {
        let folder = Some(folder.to_owned());
        assert!(call(&world, ImportPreview { folder }).await.is_err());
    }
}
