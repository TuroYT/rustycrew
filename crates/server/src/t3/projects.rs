//! The projects of T3 Code.

use super::{Profile, agents, blocked, change, line, rows, text};
use crate::api::{paths, projects::clean_actions, trust::describe};
use rustycrew_proto::*;
use rustycrew_store::foreign::Row;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub const TABLE: &str = "projection_projects";
/// Older versions do not have the last ones.
pub const COLUMNS: &[&str] = &[
    "project_id",
    "title",
    "workspace_root",
    "scripts_json",
    "created_at",
    "deleted_at",
    "default_model_selection_json",
    "default_thread_env_mode",
    "project_icon_json",
    "favicon_path",
    "pinned_at",
    "archived_at",
    "has_custom_title",
];

/// A project of T3 Code that was not deleted, and what its folder is.
#[derive(Debug)]
pub struct Known {
    id: String,
    title: String,
    /// The user wrote the title. Otherwise it is the name of the folder.
    named: bool,
    /// As T3 Code writes it.
    folder: String,
    /// The real folder, or why it cannot be a project.
    place: Result<String, String>,
    scripts: Vec<Value>,
    model: Option<Value>,
    mode: Option<Value>,
    workspace: Option<Value>,
    created: String,
    pinned: bool,
    archived: bool,
    icon: bool,
}

/// Reads the rows and looks at the folders they name.
pub fn known(rows: Vec<Row>, settings: &Map<String, Value>, worktrees: &[PathBuf]) -> Vec<Known> {
    let overrides = |id: &str, key: &str| {
        let own = settings.get("projectSettingsOverrides")?.get(id)?;
        own.get(key).filter(|value| !value.is_null()).cloned()
    };
    let mut all: Vec<Known> = rows
        .into_iter()
        .filter(|row| !row.contains_key("deleted_at"))
        .filter_map(|mut row| {
            let id = row.remove("project_id")?;
            let folder = row.remove("workspace_root")?;
            let json = |row: &Row, key: &str| {
                serde_json::from_str::<Value>(row.get(key)?)
                    .ok()
                    .filter(|v| !v.is_null())
            };
            let scripts = overrides(&id, "defaultProjectScripts").or_else(|| {
                settings
                    .get("projectScriptOverrides")?
                    .get(&id)
                    .filter(|v| v.is_array())
                    .cloned()
            });
            let scripts = json(&row, "scripts_json")
                .filter(|list| list.as_array().is_some_and(|list| !list.is_empty()))
                .or(scripts);
            Some(Known {
                place: place(&folder, worktrees),
                title: row.remove("title").unwrap_or_default().trim().to_owned(),
                named: row.get("has_custom_title").is_none_or(|flag| flag != "0"),
                scripts: match scripts {
                    Some(Value::Array(list)) => list,
                    _ => Vec::new(),
                },
                model: overrides(&id, "defaultModelSelection")
                    .or_else(|| json(&row, "default_model_selection_json")),
                mode: overrides(&id, "defaultRuntimeMode"),
                workspace: overrides(&id, "defaultThreadEnvMode").or_else(|| {
                    row.get("default_thread_env_mode")
                        .map(|kind| kind.as_str().into())
                }),
                created: row.remove("created_at").unwrap_or_default(),
                pinned: row.contains_key("pinned_at"),
                archived: row.contains_key("archived_at"),
                icon: row.contains_key("project_icon_json") || row.contains_key("favicon_path"),
                id,
                folder,
            })
        })
        .collect();
    // The order they get here: pinned ones first, then the oldest.
    all.sort_by(|a, b| (!a.pinned, &a.created, &a.id).cmp(&(!b.pinned, &b.created, &b.id)));
    all
}

fn place(folder: &str, worktrees: &[PathBuf]) -> Result<String, String> {
    let path = Path::new(folder);
    if !path.is_absolute() {
        return Err("Its folder is not a full path.".into());
    }
    let real = paths::canonical(path).map_err(|error| match error.code {
        ErrorCode::NotFound => "This folder no longer exists.".to_owned(),
        _ => error.message,
    })?;
    if !real.is_dir() {
        return Err("This is not a folder.".into());
    }
    if worktrees.iter().any(|root| real.starts_with(root)) || is_worktree(&real) {
        return Err("This is a worktree of another project.".into());
    }
    paths::text(&real).map_err(|error| error.message)
}

/// Git writes a file there, with the path of the repository's `worktrees` folder.
fn is_worktree(folder: &Path) -> bool {
    let file = folder.join(".git");
    let is_small = file
        .metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() < 10_000);
    is_small
        && std::fs::read_to_string(&file)
            .is_ok_and(|text| text.replace('\\', "/").contains("/.git/worktrees/"))
}

/// What to know about the projects as a whole.
pub fn notes(profile: &Profile) -> Option<String> {
    match profile
        .projects
        .iter()
        .filter(|project| project.archived)
        .count()
    {
        0 => None,
        1 => Some("1 archived project is left out.".into()),
        n => Some(format!("{n} archived projects are left out.")),
    }
}

pub fn has_icons(profile: &Profile) -> bool {
    profile.projects.iter().any(|project| project.icon)
}

/// A line of the preview, and the project it makes.
pub struct Wanted {
    pub line: ImportLine,
    /// The folder to register. `None` when there is nothing to do.
    pub folder: Option<String>,
    /// Everything but what registering finds out: its id, its repository, its position.
    pub project: Project,
}

impl Wanted {
    /// Puts what is imported over a project that was just registered.
    pub fn over(&self, registered: &Project) -> Project {
        Project {
            name: self.project.name.clone(),
            pinned: self.project.pinned,
            default_config: self.project.default_config.clone(),
            default_workspace: self.project.default_workspace,
            actions: self.project.actions.clone(),
            ..registered.clone()
        }
    }
}

/// Every project, next to the one of the same folder here. `settings` are those after the
/// import of the settings.
pub fn projects(settings: &Settings, here: &[Project], profile: &Profile) -> Vec<Wanted> {
    let found = agents::found(profile);
    let mut seen: Vec<&str> = Vec::new();
    let listed = profile.projects.iter().filter(|project| !project.archived);
    listed
        .map(|theirs| {
            let id = format!("project:{}", theirs.id);
            let title = theirs.name();
            let nothing = |why: &str| Wanted {
                line: ImportLine {
                    changes: vec![change("Folder", None, theirs.folder.clone())],
                    ..blocked(id.clone(), title.clone(), why)
                },
                folder: None,
                project: blank(&theirs.folder),
            };
            let folder = match &theirs.place {
                Ok(folder) => folder.as_str(),
                Err(why) => return nothing(why),
            };
            if seen.contains(&folder) {
                return nothing("T3 Code has another project in the same folder.");
            }
            seen.push(folder);
            let ours = here.iter().find(|project| project.path == folder);
            wanted(id, theirs, folder, ours, settings, &found)
        })
        .collect()
}

fn blank(folder: &str) -> Project {
    Project {
        id: "".into(),
        name: String::new(),
        path: folder.into(),
        is_git: false,
        default_branch: None,
        missing: false,
        position: 0,
        pinned: false,
        created_at: 0,
        default_config: None,
        default_workspace: None,
        actions: Vec::new(),
        scratch: false,
        agent_browser: None,
    }
}

impl Known {
    fn name(&self) -> String {
        let last = || {
            let parts = self.folder.trim_end_matches(['/', '\\']);
            parts.rsplit(['/', '\\']).next().unwrap_or(parts).to_owned()
        };
        let name = if self.title.is_empty() {
            last()
        } else {
            self.title.clone()
        };
        name.chars().take(120).collect()
    }
}

fn wanted(
    id: String,
    theirs: &Known,
    folder: &str,
    ours: Option<&Project>,
    settings: &Settings,
    found: &[agents::Found],
) -> Wanted {
    let mut notes = Vec::new();
    let mut project = ours.cloned().unwrap_or_else(|| Project {
        name: theirs.name(),
        ..blank(folder)
    });
    if theirs.named {
        project.name = theirs.name();
    }
    project.pinned |= theirs.pinned;
    if let Some(kind) = &theirs.workspace {
        project.default_workspace = rows::workspace(kind).ok().or(project.default_workspace);
    }
    let base = settings.default_config.mode;
    let mode = theirs.mode.as_ref().and_then(|mode| rows::mode(mode).ok());
    if let Some(model) = &theirs.model {
        let config = rows::chosen_model(model, mode.unwrap_or(base), found)
            .and_then(|config| rows::can_run(settings, &config.agent).map(|()| config));
        match config {
            Ok(config) => project.default_config = Some(config.for_another_thread()),
            Err(why) => notes.push(format!("Its default model is left out. {why}")),
        }
    } else if let Some(mode) = mode {
        let config = project
            .default_config
            .get_or_insert_with(|| settings.default_config.clone());
        config.mode = mode;
    }
    for script in &theirs.scripts {
        if let Err(why) = add_action(&mut project.actions, script) {
            notes.push(why);
        }
    }
    let changes = changes(ours, &project);
    let state = match (ours, changes.is_empty()) {
        (None, _) => ImportState::New,
        (Some(_), true) => ImportState::Same,
        (Some(_), false) => ImportState::Change,
    };
    Wanted {
        line: ImportLine {
            state,
            changes,
            notes,
            wanted: state.is_open(),
            untrusted: ours
                .is_none()
                .then(|| describe(Path::new(folder)).ok())
                .flatten(),
            ..line(id, theirs.name())
        },
        folder: state.is_open().then(|| folder.to_owned()),
        project,
    }
}

/// Adds a script as an action, or gives the action of that name its command.
fn add_action(actions: &mut Vec<ProjectAction>, script: &Value) -> Result<(), String> {
    let part = |key: &str| {
        script
            .get(key)
            .and_then(text)
            .unwrap_or_default()
            .to_owned()
    };
    let action = ProjectAction {
        name: part("name"),
        command: part("command"),
        on_worktree: script.get("runOnWorktreeCreate").and_then(Value::as_bool) == Some(true),
        // Its names are ours. One that it adds later shows as the usual picture.
        icon: script
            .get("icon")
            .and_then(|icon| ActionIcon::deserialize(icon).ok()),
        shortcut: None,
    };
    let name = action.name.to_lowercase();
    let mut all = actions.clone();
    match all
        .iter_mut()
        .find(|known| known.name.to_lowercase() == name)
    {
        Some(known) => {
            known.command = action.command.clone();
            known.on_worktree = action.on_worktree;
            known.icon = action.icon.or(known.icon);
        }
        None => all.push(action),
    }
    *actions = clean_actions(all).map_err(|error| {
        let short: String = part("name").chars().take(40).collect();
        format!("The action “{short}” is left out. {}", error.message)
    })?;
    Ok(())
}

fn changes(before: Option<&Project>, after: &Project) -> Vec<ImportChange> {
    let mut out = Vec::new();
    if before.is_none() {
        out.push(change("Folder", None, after.path.clone()));
    }
    let mut add = |label: &str, from: Option<String>, to: Option<String>| {
        if from != to
            && let Some(to) = to
        {
            out.push(change(label, from, to));
        }
    };
    if let Some(before) = before {
        add("Name", Some(before.name.clone()), Some(after.name.clone()));
    }
    let pinned = |project: &Project| project.pinned.then(|| "Yes".to_owned());
    add("Pinned", before.and_then(pinned), pinned(after));
    let model = |project: &Project| {
        let config = project.default_config.as_ref()?;
        Some(format!(
            "{}, {}",
            rows::model_words(config),
            config.mode.name().en
        ))
    };
    add("Default model", before.and_then(model), model(after));
    let place = |project: &Project| {
        project
            .default_workspace
            .map(|kind| rows::workspace_words(kind).to_owned())
    };
    add("Threads work", before.and_then(place), place(after));
    let shown = |action: &ProjectAction| {
        let when = if action.on_worktree {
            " (runs in each new worktree)"
        } else {
            ""
        };
        let icon = action
            .icon
            .map(|icon| format!(" [{}]", format!("{icon:?}").to_lowercase()));
        format!("{}{when}{}", action.command, icon.unwrap_or_default())
    };
    for action in &after.actions {
        let known = before.and_then(|before| {
            before
                .actions
                .iter()
                .find(|known| known.name == action.name)
        });
        add(
            &format!("Action “{}”", action.name),
            known.map(shown),
            Some(shown(action)),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_picture_comes_over_and_the_keys_stay() {
        let mut actions = Vec::new();
        add_action(
            &mut actions,
            &json!({"name": "A", "command": "x", "icon": "rocket"}),
        )
        .unwrap();
        assert_eq!(actions[0].icon, None);
        actions[0].shortcut = Some("mod+shift+u".into());
        add_action(
            &mut actions,
            &json!({"name": "a", "command": "y", "icon": "build"}),
        )
        .unwrap();
        assert_eq!(actions[0].icon, Some(ActionIcon::Build));
        assert_eq!(actions[0].shortcut.as_deref(), Some("mod+shift+u"));
    }
}
