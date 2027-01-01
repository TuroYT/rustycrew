//! Adding, editing and removing projects.

use super::{
    Reply, conflict, git_error, invalid, paths,
    trust::{self, Word},
};
use crate::api::{existing_project, existing_thread};
use crate::{
    Shared,
    config::create_private_dir,
    util::{first_chars, internal, new_id, now},
};
use rustycrew_git::Repo;
use rustycrew_platform::path::{Identity, is_plain_name, is_same_disk, strip_prefix};
use rustycrew_proto::shortcuts::action_chord;
use rustycrew_proto::{rpc::*, *};
use rustycrew_store::StoreError;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use tokio::sync::Mutex;

const MAX_NAME_CHARS: usize = 120;
const MAX_ACTIONS: usize = 50;
const MAX_ACTION_NAME_CHARS: usize = 80;
const MAX_COMMAND_CHARS: usize = 4_000;
const MAX_URL_CHARS: usize = 2_000;

/// Registering, editing and ordering read the list and write it back: one at a time.
static EDITING: Mutex<()> = Mutex::const_new(());
/// Held from the look at the place of a clone until the clone has ended.
static CLONING: Mutex<()> = Mutex::const_new(());

pub async fn add(app: &Shared, call: ProjectAdd) -> Reply<Project> {
    let folder = folder(&call.path).await?;
    let _alone = EDITING.lock().await;
    register(app, &folder, Word::Person(call.trust.as_ref())).await
}

pub async fn untrusted(
    app: &Shared,
    call: FoldersUntrusted,
) -> Reply<Vec<Option<UntrustedFolder>>> {
    if call.paths.len() > TRUST_LIMIT {
        return Err(invalid(format!(
            "At most {TRUST_LIMIT} folders can be looked up at once."
        )));
    }
    let projects = app.store.projects().await.map_err(internal)?;
    let mut all = Vec::with_capacity(call.paths.len());
    for path in &call.paths {
        // Adding one that cannot be read says why.
        let asked = match folder(path).await {
            Ok(folder) if !is_project(&folder, &projects) => {
                trust::question(&folder, &projects).ok().flatten()
            }
            _ => None,
        };
        all.push(asked);
    }
    Ok(all)
}

fn is_project(folder: &Path, projects: &[Project]) -> bool {
    projects
        .iter()
        .any(|project| Path::new(&project.path) == folder)
}

pub async fn create(app: &Shared, call: ProjectCreate) -> Reply<Project> {
    let name = folder_name(&call.name)?;
    let parent = folder(&call.parent).await?;
    let _alone = EDITING.lock().await;
    let repo = Repo::create(&parent.join(name)).await.map_err(git_error)?;
    register(app, repo.root(), Word::Ours).await
}

/// The copy holds the files of somebody else: the person is asked about it once it is there,
/// whatever was at its place before.
pub async fn clone(app: &Shared, call: ProjectClone) -> Reply<Project> {
    let url = call.url.trim();
    if url.is_empty() {
        return Err(invalid("Enter the address of the repository."));
    }
    if url.starts_with('-') || url.contains('\0') || url.chars().count() > MAX_URL_CHARS {
        return Err(invalid("This is not the address of a repository."));
    }
    let parent = folder(&call.parent).await?;
    let (app, url) = (app.clone(), url.to_owned());
    // A clone goes on when the caller goes away, and has to keep the others waiting.
    let cloned = tokio::spawn(async move {
        let _alone = CLONING.lock().await;
        clone_into(&app, &url, &parent).await
    });
    let repo = cloned.await.map_err(internal)??;
    Err(trust::refusal(trust::describe(&paths::canonical(
        repo.root(),
    )?)?))
}

fn unread(error: &StoreError, why: &str) -> RpcError {
    tracing::error!("not everything can be read: {error}");
    conflict(why)
}

async fn clone_into(app: &Shared, url: &str, parent: &Path) -> Reply<Repo> {
    let copy = Repo::clone_target(url, parent).map_err(git_error)?;
    const UNREAD: &str = "A project or a thread could not be read, and it may have worked in this folder. The log of the server names it. Clone with git yourself, then add the folder.";
    let projects = app.store.projects_strict().await;
    let projects = projects.map_err(|error| unread(&error, UNREAD))?;
    // Archived ones can come back.
    let threads = app.store.threads_strict().await;
    let threads = threads.map_err(|error| unread(&error, UNREAD))?;
    // They would take the new files for their own, even after a no.
    let gone = projects.into_iter().map(|project| {
        let words = format!(
            "The project {} was at {} and its folder is gone. Remove the project first, or clone into another folder.",
            project.name, project.path
        );
        (project.path, words)
    });
    let gone = gone.chain(threads.into_iter().map(|thread| {
        let words = format!(
            "The thread “{}” worked in {} and this folder is gone. Delete the thread first, or clone into another folder.",
            thread.title, thread.workspace.path
        );
        (thread.workspace.path, words)
    }));
    let gone: Vec<_> = gone.collect();
    let looked = tokio::task::spawn_blocking(move || check_place(&copy, &gone));
    looked.await.map_err(internal)??;
    // Clients follow a clone by its address: one that holds a password is never sent back.
    let target = GitTarget::Clone {
        url: rustycrew_git::redact_url(url),
    };
    let running = app
        .hub
        .operations
        .begin(&app.hub, target, GitOperation::Clone)?;
    let cloned = Repo::clone_watched(url, parent, running.watch()).await;
    running.end(cloned).map_err(git_error)
}

/// Refuses a clone to `copy` when one of the paths in `gone` leads there or into it, with what is
/// said of that path. An empty folder is made there for a moment: the disk then tells which of the
/// paths it takes for the same, whatever their case, accents or links.
fn check_place(copy: &Path, gone: &[(String, String)]) -> Reply<()> {
    std::fs::create_dir(copy).map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => invalid(format!("{} already exists.", copy.display())),
        _ => paths::explain(copy, &error),
    })?;
    let checked = refuse_same(copy, gone);
    let removed = std::fs::remove_dir(copy).map_err(|error| paths::explain(copy, &error));
    checked.and(removed)
}

fn refuse_same(copy: &Path, gone: &[(String, String)]) -> Reply<()> {
    let made = Identity::of(copy).map_err(|error| paths::explain(copy, &error))?;
    let made = made.ok_or_else(|| conflict(format!("{} was removed.", copy.display())))?;
    let mut seen = HashSet::new();
    for (path, words) in gone {
        let path = Path::new(path);
        // By its text too: Windows can spell the path of one folder in two ways.
        if strip_prefix(path, copy).is_some() {
            return Err(conflict(words.as_str()));
        }
        for folder in path.ancestors().take_while(|folder| seen.insert(*folder)) {
            match Identity::of(folder) {
                Ok(found) if found.as_ref() == Some(&made) => {
                    return Err(conflict(words.as_str()));
                }
                Ok(_) => {}
                // A disk that is not plugged in does not hold the new folder.
                Err(_) if !is_same_disk(folder, copy) => {}
                Err(error) => return Err(paths::explain(folder, &error)),
            }
        }
    }
    Ok(())
}

/// The project of the threads that have none. Its folder follows the data folder of the
/// server, which may have moved since.
pub async fn scratch(app: &Shared) -> Reply<Project> {
    let _alone = EDITING.lock().await;
    let folder = app.config.scratch();
    create_private_dir(&folder).map_err(|error| paths::explain(&folder, &error))?;
    let folder = paths::canonical(&folder)?;
    let path = paths::text(&folder)?;
    let projects = app.store.projects().await.map_err(internal)?;
    let project = match projects.iter().find(|project| project.scratch) {
        Some(known) if known.path == path && !known.missing => return Ok(known.clone()),
        Some(known) => Project {
            path,
            missing: false,
            ..known.clone()
        },
        None => Project {
            scratch: true,
            ..new_project("No project".into(), path, next_position(&projects))
        },
    };
    save(app, project).await
}

/// Makes a project of the folder that a thread without a project works in, named like it.
pub async fn from_thread(app: &Shared, id: &ThreadId) -> Reply<Project> {
    let _alone = EDITING.lock().await;
    let thread = existing_thread(app, id).await?;
    let of = app.store.project(&thread.project_id).await;
    if !of.map_err(internal)?.is_some_and(|project| project.scratch) {
        return Err(conflict("This thread already has a project."));
    }
    app.engine.may_move(app, id).await?;
    let folder = Path::new(&thread.workspace.path);
    let path = paths::text(&paths::canonical(folder)?)?;
    let is_new = app
        .store
        .project_by_path(&path)
        .await
        .map_err(internal)?
        .is_none();
    // RustyCrew made the folder of the thread, not one that a link in its place leads to.
    let word = if path == thread.workspace.path {
        Word::Ours
    } else {
        Word::Person(None)
    };
    let mut project = register(app, folder, word).await?;
    if is_new && let Ok(name) = clean_name(&thread.title) {
        project.name = name;
        project = save(app, project).await?;
    }
    app.engine.adopt(app, id, project.id.clone()).await?;
    Ok(project)
}

/// The folder a person typed, resolved. It must exist and be a folder.
async fn folder(input: &str) -> Reply<PathBuf> {
    let path = paths::expand(input)?;
    super::workspace::canonical_folder(&paths::text(&path)?).await
}

/// A name for a new folder: one path component.
fn folder_name(input: &str) -> Reply<&str> {
    let name = input.trim();
    let forbidden = |c: char| matches!(c, '/' | '\\' | '\0') || c.is_control();
    if name.is_empty() {
        return Err(invalid("Give the project a name."));
    }
    if name == "." || name == ".." || name.contains(forbidden) {
        return Err(invalid(
            "A folder name cannot be . or .. or contain / or \\ or control characters.",
        ));
    }
    if cfg!(windows) && !is_plain_name(name) {
        return Err(invalid(format!(
            "Windows cannot call a folder {name}. Leave out < > : \" | ? * and a dot at the end, and names such as NUL."
        )));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(invalid(format!(
            "A folder name can have {MAX_NAME_CHARS} characters at most."
        )));
    }
    Ok(name)
}

/// Whether git would find a repository here, without asking it.
pub(crate) fn has_repository(folder: &Path) -> bool {
    folder
        .ancestors()
        .any(|folder| folder.join(".git").exists())
}

/// The project of this folder, made if it does not exist and somebody vouches for it. The caller
/// holds [`EDITING`].
async fn register(app: &Shared, folder: &Path, word: Word<'_>) -> Reply<Project> {
    let canonical = paths::canonical(folder)?;
    let path = paths::text(&canonical)?;
    let known = app.store.project_by_path(&path).await.map_err(internal)?;
    let projects = app.store.projects().await.map_err(internal)?;
    if known.is_none() {
        // Before git: what the folder holds decides what git runs.
        trust::check(&canonical, word, &projects)?;
    }
    let repo = match Repo::discover(&canonical).await {
        Ok(repo) => repo,
        // Taken for a plain folder, it would stay one: say what is wrong instead.
        Err(error) if known.is_none() && has_repository(&canonical) => {
            return Err(git_error(error));
        }
        Err(error) => {
            tracing::warn!("cannot read the repository of {path}: {error}");
            None
        }
    };
    let default_branch = match &repo {
        Some(repo) => repo.default_branch().await.unwrap_or_default(),
        None => None,
    };
    if let Some(mut known) = known {
        if known.is_git || repo.is_none() {
            return Ok(known);
        }
        // It became a repository since it was added.
        known.is_git = true;
        known.default_branch = default_branch;
        return save(app, known).await;
    }
    let position = next_position(&projects);
    let name = canonical
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(|| path.clone(), str::to_owned);
    let project = Project {
        is_git: repo.is_some(),
        default_branch,
        ..new_project(name, path, position)
    };
    save(app, project).await
}

fn new_project(name: String, path: String, position: i64) -> Project {
    Project {
        id: new_id("prj").into(),
        name,
        path,
        is_git: false,
        default_branch: None,
        missing: false,
        position,
        pinned: false,
        created_at: now(),
        default_config: None,
        default_workspace: None,
        actions: Vec::new(),
        scratch: false,
        agent_browser: Some(AgentBrowser::General),
    }
}

fn next_position(projects: &[Project]) -> i64 {
    let last = projects.iter().map(|project| project.position).max();
    last.map_or(0, |last| last + 1)
}

async fn save(app: &Shared, project: Project) -> Reply<Project> {
    app.store.project_save(&project).await.map_err(internal)?;
    app.hub.shell(ShellChange::Project {
        project: project.clone(),
    });
    Ok(project)
}

/// Only what a person edits changes: name, pin, defaults and actions. The folder never moves.
pub async fn update(app: &Shared, call: ProjectUpdate) -> Reply<Project> {
    let sent = call.project;
    let _alone = EDITING.lock().await;
    let mut project = existing_project(app, &sent.id).await?;
    project.name = clean_name(&sent.name)?;
    project.pinned = sent.pinned;
    match sent.agent_browser {
        None | Some(AgentBrowser::Unknown) => {}
        known => project.agent_browser = known,
    }
    let mut actions = sent.actions;
    keep_unsaid(&mut actions, &project.actions);
    project.actions = clean_actions(actions)?;
    if let Some(config) = &sent.default_config
        && !agent_exists(app, &config.agent).await?
    {
        return Err(invalid(format!(
            "There is no agent called {}. Choose another one.",
            config.agent
        )));
    }
    project.default_config = sent.default_config;
    project.default_workspace = sent.default_workspace;
    project.missing = !Path::new(&project.path).is_dir();
    save(app, project).await
}

/// Known to the catalog, or defined in the settings and not probed yet.
async fn agent_exists(app: &Shared, id: &AgentId) -> Reply<bool> {
    if app.catalog.get(id).is_some() {
        return Ok(true);
    }
    let settings = app.store.settings().await.map_err(internal)?;
    Ok(app.catalog.launch(id, &settings).is_some())
}

fn clean_name(name: &str) -> Reply<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid("Give the project a name."));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(invalid(format!(
            "The name can have {MAX_NAME_CHARS} characters at most."
        )));
    }
    Ok(name.to_owned())
}

/// An older client says nothing of the picture and the keys: those of the action of the same
/// name stay.
fn keep_unsaid(sent: &mut [ProjectAction], stored: &[ProjectAction]) {
    for action in sent {
        let name = action.name.trim().to_lowercase();
        if let Some(known) = stored
            .iter()
            .find(|known| known.name.to_lowercase() == name)
        {
            action.icon = action.icon.or(known.icon);
            if action.shortcut.is_none() {
                action.shortcut.clone_from(&known.shortcut);
            }
        }
    }
}

pub(crate) fn clean_actions(actions: Vec<ProjectAction>) -> Reply<Vec<ProjectAction>> {
    if actions.len() > MAX_ACTIONS {
        return Err(invalid(format!(
            "A project can have {MAX_ACTIONS} actions at most."
        )));
    }
    let mut seen = HashSet::new();
    let mut keys_seen = HashSet::new();
    let mut clean = Vec::with_capacity(actions.len());
    for action in actions {
        let name = action.name.trim();
        let command = action.command.trim();
        if name.is_empty() || command.is_empty() {
            return Err(invalid("Every action needs a name and a command."));
        }
        if name.chars().count() > MAX_ACTION_NAME_CHARS {
            return Err(invalid(format!(
                "The name of “{}” is longer than {MAX_ACTION_NAME_CHARS} characters.",
                first_chars(name, 20)
            )));
        }
        if command.chars().count() > MAX_COMMAND_CHARS {
            return Err(invalid(format!(
                "The command of “{name}” is longer than {MAX_COMMAND_CHARS} characters."
            )));
        }
        if !seen.insert(name.to_lowercase()) {
            return Err(invalid(format!("Two actions are called “{name}”.")));
        }
        let shortcut = match action.shortcut.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(keys) => {
                let chord = action_chord(keys).map_err(|_| {
                    invalid(format!(
                        "The shortcut of “{name}” needs Ctrl, Alt or Cmd, or a function key."
                    ))
                })?;
                if !keys_seen.insert(chord.to_string()) {
                    return Err(invalid(format!(
                        "The shortcut of “{name}” is already that of another action."
                    )));
                }
                Some(chord.to_string())
            }
        };
        clean.push(ProjectAction {
            name: name.to_owned(),
            command: command.to_owned(),
            on_worktree: action.on_worktree,
            icon: action.icon.filter(|icon| *icon != ActionIcon::Play),
            shortcut,
        });
    }
    Ok(clean)
}

/// Forgets the project and its threads. The folder, its worktrees and branches stay.
pub async fn remove(app: &Shared, call: ProjectRemove) -> Reply<()> {
    let _alone = EDITING.lock().await;
    let project = existing_project(app, &call.id).await?;
    // One that is left out would go without its agent and its tokens being ended.
    let threads = app.store.threads_strict().await.map_err(|error| {
        unread(
            &error,
            "A thread could not be read, and it may belong to this project. The log of the server names it.",
        )
    })?;
    let mut threads: Vec<Thread> = threads
        .into_iter()
        .filter(|thread| thread.project_id == project.id)
        .collect();
    // Side conversations first: they go with their thread, and would be missing after it.
    threads.sort_by_key(|thread| !thread.is_side());
    let ids: Vec<ThreadId> = threads.into_iter().map(|thread| thread.id).collect();
    // Through the engine, so that agents stop and tokens and terminals go with their thread.
    for id in &ids {
        app.engine.delete(app, id, false).await?;
    }
    app.terminals.close_for(app, None, Some(&project.id));
    app.store
        .project_delete(&project.id)
        .await
        .map_err(internal)?;
    crate::scheduler::target_gone(app, Some(&project.id), None).await;
    app.hub
        .shell(ShellChange::ProjectRemoved { id: project.id });
    Ok(())
}

/// Puts the listed projects first, in that order. Projects the list does not name keep
/// their order after them, and names that are not projects any more are skipped.
pub async fn reorder(app: &Shared, call: ProjectReorder) -> Reply<()> {
    let _alone = EDITING.lock().await;
    let mut projects = app.store.projects().await.map_err(internal)?;
    let mut order: Vec<usize> = Vec::with_capacity(projects.len());
    for id in &call.ids {
        let found = projects.iter().position(|project| project.id == *id);
        if let Some(at) = found.filter(|at| !order.contains(at)) {
            order.push(at);
        }
    }
    let rest: Vec<usize> = (0..projects.len())
        .filter(|at| !order.contains(at))
        .collect();
    order.extend(rest);
    for (position, at) in order.into_iter().enumerate() {
        let project = &mut projects[at];
        let position = position as i64;
        if project.position != position {
            project.position = position;
            app.store.project_save(project).await.map_err(internal)?;
            app.hub.shell(ShellChange::Project {
                project: project.clone(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_platform::testing::link_folder;
    use std::fs;

    #[test]
    fn folder_names_are_one_component() {
        assert_eq!(folder_name("  app  ").unwrap(), "app");
        assert_eq!(folder_name("mon projet é").unwrap(), "mon projet é");
        for bad in ["", "   ", ".", "..", "a/b", "a\\b", "a\0b", "a\nb"] {
            assert!(folder_name(bad).is_err(), "{bad:?}");
        }
        assert!(folder_name(&"x".repeat(MAX_NAME_CHARS)).is_ok());
        assert!(folder_name(&"x".repeat(MAX_NAME_CHARS + 1)).is_err());
    }

    fn action(name: &str, command: &str) -> ProjectAction {
        ProjectAction {
            name: name.into(),
            command: command.into(),
            ..ProjectAction::default()
        }
    }

    #[test]
    fn what_an_older_client_does_not_say_stays() {
        let stored = [ProjectAction {
            icon: Some(ActionIcon::Test),
            shortcut: Some("mod+shift+u".into()),
            ..action("Dev", "run")
        }];
        let mut sent = [action(" dev ", "run all"), action("New", "x")];
        keep_unsaid(&mut sent, &stored);
        assert_eq!(sent[0].icon, Some(ActionIcon::Test));
        assert_eq!(sent[0].shortcut.as_deref(), Some("mod+shift+u"));
        assert_eq!((sent[1].icon, &sent[1].shortcut), (None, &None));
        // Saying so does change them.
        let mut said = [ProjectAction {
            icon: Some(ActionIcon::Play),
            shortcut: Some(String::new()),
            ..action("Dev", "run")
        }];
        keep_unsaid(&mut said, &stored);
        let clean = clean_actions(said.to_vec()).unwrap();
        assert_eq!((clean[0].icon, &clean[0].shortcut), (None, &None));
    }

    #[test]
    fn a_picture_of_a_newer_peer_is_not_an_error() {
        let read = |json: &str| serde_json::from_str::<ProjectAction>(json).unwrap().icon;
        let with = r#"{"name":"a","command":"b","icon":"test"}"#;
        assert_eq!(read(with), Some(ActionIcon::Test));
        assert_eq!(read(r#"{"name":"a","command":"b","icon":"rocket"}"#), None);
        assert_eq!(read(r#"{"name":"a","command":"b"}"#), None);
    }

    #[test]
    fn the_shortcut_of_an_action_is_tidied_and_unique() {
        let with = |name: &str, keys: &str| ProjectAction {
            shortcut: Some(keys.into()),
            ..action(name, "true")
        };
        let clean = clean_actions(vec![with("a", " Mod+Shift+T "), with("b", " ")]).unwrap();
        assert_eq!(clean[0].shortcut.as_deref(), Some("mod+shift+t"));
        assert_eq!(clean[1].shortcut, None);
        assert!(clean_actions(vec![with("a", "t")]).is_err());
        assert!(clean_actions(vec![with("a", "mod+t"), with("b", "Mod+T")]).is_err());
    }

    #[test]
    fn actions_are_trimmed_and_unique() {
        let clean = clean_actions(vec![
            action(" Test ", " cargo test "),
            action("Run", "cargo run"),
        ])
        .unwrap();
        assert_eq!(
            (clean[0].name.as_str(), clean[0].command.as_str()),
            ("Test", "cargo test")
        );
        for bad in [
            vec![action("", "x")],
            vec![action("x", "  ")],
            vec![action("Test", "a"), action("test", "b")],
            vec![action(&"n".repeat(MAX_ACTION_NAME_CHARS + 1), "a")],
            vec![action("n", &"c".repeat(MAX_COMMAND_CHARS + 1))],
        ] {
            assert!(clean_actions(bad).is_err());
        }
        let many = (0..=MAX_ACTIONS)
            .map(|n| action(&n.to_string(), "x"))
            .collect();
        assert!(clean_actions(many).is_err());
        assert!(clean_actions(Vec::new()).unwrap().is_empty());
    }

    #[test]
    fn a_place_is_known_however_its_path_is_spelled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("code/other")).unwrap();
        link_folder(&root.join("code"), &root.join("link"));
        let whose = |copy: &str, gone: &str| {
            let copy = root.join(copy);
            let gone = root.join(gone).to_str().unwrap().to_owned();
            let checked = check_place(&copy, &[(gone, "it".into())]);
            assert!(!copy.exists(), "nothing stays behind");
            checked.is_err_and(|error| error.message == "it")
        };
        assert!(whose("code/shop", "code/shop"));
        assert!(whose("code/shop", "code/shop/web/api"));
        assert!(whose("code/shop", "link/shop"));
        assert!(whose("link/shop", "code/shop/web"));
        for other in ["code", "code/other", "code/sho", "code/shop2", "shop"] {
            assert!(!whose("code/shop", other), "{other}");
        }
        // The disk decides, and not all of them agree.
        for (copy, gone) in [
            ("code/shop", "code/SHOP"),
            ("code/caf\u{e9}", "code/cafe\u{301}"),
            ("code/stra\u{df}e", "code/STRASSE"),
        ] {
            fs::create_dir(root.join(copy)).unwrap();
            let same = root.join(gone).exists();
            fs::remove_dir(root.join(copy)).unwrap();
            assert_eq!(whose(copy, gone), same, "{copy} {gone}");
            // Else the line above would prove nothing there.
            let is_sure = cfg!(target_os = "macos") && !gone.contains("STRASSE");
            assert!(same || !is_sure, "{copy} {gone}");
        }
    }

    #[test]
    fn a_place_that_cannot_be_looked_at_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("shop");
        fs::create_dir(&copy).unwrap();
        let there = check_place(&copy, &[]).unwrap_err();
        assert!(there.message.ends_with("already exists."), "{there:?}");
        assert!(copy.is_dir(), "it is left alone");
        assert!(check_place(&copy.join("no/parent"), &[]).is_err());
        // A path that leads in circles could lead anywhere.
        #[cfg(unix)]
        {
            let circle = dir.path().join("circle");
            std::os::unix::fs::symlink(&circle, &circle).unwrap();
            let gone = [(circle.to_str().unwrap().to_owned(), "it".to_owned())];
            let new = dir.path().join("new");
            assert!(check_place(&new, &gone).is_err() && !new.exists());
        }
    }

    #[tokio::test]
    async fn clones_wait_for_each_other_even_when_the_caller_is_gone() {
        let world = crate::api::harness::World::new().await;
        let parent = tempfile::tempdir().unwrap();
        let call = || ProjectClone {
            url: world.project.path.clone(),
            parent: parent.path().to_str().unwrap().into(),
        };
        let copy = parent.path().join("project");
        let running = CLONING.lock().await;
        let wait = std::time::Duration::from_millis(300);
        let dropped = tokio::time::timeout(wait, clone(&world.app, call())).await;
        assert!(dropped.is_err() && !copy.exists(), "it did not wait");
        drop(running);
        // The first one goes on, and this one comes after it.
        let second = clone(&world.app, call()).await.unwrap_err();
        assert!(second.message.ends_with("already exists."), "{second:?}");
        assert!(copy.join(".git").is_dir());
    }
}
