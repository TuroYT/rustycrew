//! What Ada set up in T3 Code before.

use super::{Answer, Demo, asks_for, data, ok};
use rustycrew_proto::*;
use serde_json::{Value, json};

const FOLDER: &str = "/home/ada/.t3";

pub(super) fn source() -> ImportSource {
    let here = !asks_for("t3-away");
    ImportSource {
        here,
        folder: (here && !asks_for("no-t3")).then(|| FOLDER.into()),
    }
}

/// Any folder has the same setup, but for one whose name says that it has none.
pub(super) fn preview(folder: Option<&str>) -> Answer {
    if folder.is_some_and(|folder| folder.contains("nothing")) {
        return Err(RpcError::new(
            ErrorCode::NotFound,
            "There is no data of T3 Code in this folder. It holds a folder named userdata.",
        ));
    }
    ok(plan(folder.unwrap_or(FOLDER)))
}

/// Label, what is there now and what comes.
type Told<'a> = (&'a str, Option<&'a str>, &'a str);

fn line(id: &str, title: &str, state: ImportState, changes: &[Told]) -> ImportLine {
    let folder = changes.iter().find(|(label, ..)| *label == "Folder");
    ImportLine {
        id: id.into(),
        title: title.into(),
        state,
        changes: changes
            .iter()
            .map(|(label, from, to)| ImportChange {
                label: (*label).into(),
                from: from.map(str::to_owned),
                to: (*to).into(),
            })
            .collect(),
        notes: Vec::new(),
        wanted: state.is_open(),
        pref: None,
        untrusted: folder
            .filter(|_| state == ImportState::New)
            .map(|(_, _, path)| super::untrusted_folder(path)),
    }
}

fn noted(line: ImportLine, note: &str) -> ImportLine {
    ImportLine {
        notes: vec![note.into()],
        ..line
    }
}

fn pref(key: &str, title: &str, value: Value) -> ImportLine {
    let words = pref_words(key, &value);
    ImportLine {
        pref: Some(ImportPref {
            key: key.into(),
            value,
        }),
        ..line(
            &format!("pref:{key}"),
            title,
            ImportState::Change,
            &[("", None, &words)],
        )
    }
}

fn projects() -> Vec<ImportLine> {
    use ImportState::*;
    vec![
        line(
            "project:tidepool",
            "tidepool",
            New,
            &[
                ("Folder", None, "/home/ada/code/tidepool"),
                ("Action “Test”", None, "pnpm test --run"),
                (
                    "Action “Install”",
                    None,
                    "pnpm install --frozen-lockfile (runs in each new worktree)",
                ),
            ],
        ),
        line(
            "project:météo",
            "météo",
            New,
            &[("Folder", None, "/home/ada/code/météo")],
        ),
        line("project:ledger", "ledger", Same, &[]),
        noted(
            line(
                "project:old-site",
                "old-site",
                Blocked,
                &[("Folder", None, "/home/ada/code/old-site")],
            ),
            "This folder no longer exists.",
        ),
    ]
}

fn agents() -> Vec<ImportLine> {
    use ImportState::*;
    vec![
        noted(
            line(
                "agent:claude_work",
                "Claude work",
                New,
                &[
                    ("Program", None, "claude"),
                    (
                        "Arguments",
                        None,
                        "--chrome --add-dir /home/ada/code/shared --append-system-prompt \"Answer in plain words\"",
                    ),
                    ("CLAUDE_CONFIG_DIR", None, "/home/ada/.claude-work"),
                    ("HTTPS_PROXY", None, "value not shown"),
                ],
            ),
            "ANTHROPIC_API_KEY is a secret and was not read. Type it again in Settings > Agents.",
        ),
        line(
            "agent:codex",
            "Codex",
            Change,
            &[("Program", Some("codex"), "/opt/codex/bin/codex")],
        ),
        noted(
            line("agent:cursor", "Cursor", Blocked, &[]),
            "RustyCrew has no agent of the kind cursor.",
        ),
    ]
}

fn settings() -> Vec<ImportLine> {
    use ImportState::*;
    vec![
        line(
            "setting:workspace",
            "Where new threads work",
            Change,
            &[("", Some("In the project folder"), "In a new worktree")],
        ),
        line(
            "setting:branch-prefix",
            "Branch prefix",
            Change,
            &[("", Some("crew/"), "ada/")],
        ),
        line("setting:mode", "Default permissions", Same, &[]),
        pref("chat_width", "Chat width", json!("wide")),
        pref("contrast", "Contrast", json!(120)),
        pref("code_font", "Code font", json!("JetBrains Mono")),
        ImportLine {
            wanted: false,
            ..noted(
                pref("prompt_size", "Message text size", json!(14)),
                "Nobody changed it in T3 Code.",
            )
        },
        pref("wrap_code", "Word wrap", json!(true)),
    ]
}

fn shortcuts() -> Vec<ImportLine> {
    use ImportState::*;
    let rule =
        |id: &str, title: &str, state, keys: &str| line(id, title, state, &[("", None, keys)]);
    let theirs = [
        ("Close the tab of the panel", "Ctrl+W"),
        ("Reopen a closed tab", "Ctrl+Shift+T"),
        ("Next terminal", "Ctrl+Alt+]"),
        ("Previous terminal", "Ctrl+Alt+["),
    ];
    let mut lines = vec![
        noted(
            rule(
                "key:1",
                "Show changes",
                New,
                "Ctrl+Shift+Y when !terminalFocus",
            ),
            "Ctrl+Shift+Y also starts Copy the last answer. This one wins.",
        ),
        rule("key:2", "New thread", New, "Ctrl+Alt+N"),
        noted(
            rule("key:3", "preview.toggle", Blocked, "Ctrl+Shift+J"),
            "RustyCrew has no such command.",
        ),
    ];
    lines.extend(theirs.iter().map(|(title, keys)| ImportLine {
        wanted: false,
        ..noted(
            rule(&format!("key:{keys}"), title, New, keys),
            "T3 Code comes with it.",
        )
    }));
    lines
}

fn plan(folder: &str) -> ImportPlan {
    let group = |area, lines| ImportGroup { area, lines };
    ImportPlan {
        folder: folder.into(),
        groups: vec![
            group(ImportArea::Projects, projects()),
            group(ImportArea::Agents, agents()),
            group(ImportArea::Settings, settings()),
            group(ImportArea::Shortcuts, shortcuts()),
        ],
        notes: vec![
            "1 archived project is left out.".into(),
            "T3 Code keeps its theme and your own order of projects in its window, so they are not here.".into(),
        ],
        left_out: vec!["MCP servers".into(), "Project icons".into(), "Sounds".into()],
    }
}

impl Demo {
    /// Adds the projects. The rest is only told.
    pub(super) fn import_setup(&self, chosen: Vec<String>) -> ImportResult {
        let mut result = ImportResult::default();
        let plan = plan(FOLDER);
        for line in plan.lines().filter(|line| chosen.contains(&line.id)) {
            if let Some(name) = line.id.strip_prefix("project:") {
                self.shell(ShellChange::Project {
                    project: data::project(name, name, 9),
                });
            }
            result.done.push(line.clone());
        }
        result
    }
}
