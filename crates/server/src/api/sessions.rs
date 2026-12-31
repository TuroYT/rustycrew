//! Conversations that Claude Code and Codex keep on this machine: listing them, and making
//! threads of them.
//!
//! What a file holds is kept in the store by its size and date, so that listing thousands of
//! sessions only looks at their files. Counting messages reads whole files, which is done in
//! the background.

mod places;

use super::{Reply, conflict, drafts, invalid, not_found, paths, projects, trust::is_worktree_of};
use crate::api::NO_PROJECT;
use crate::util::lock;
use crate::{
    Shared,
    engine::import::{Past, is_behind},
    util::{internal, new_id, now},
};
use places::Places;
use rustycrew_agents::history::{Glance, SessionFile, Source, Tally};
use rustycrew_git::Repo;
use rustycrew_platform::path::is_same;
use rustycrew_proto::{rpc::*, *};
use rustycrew_store::{Import, KnownFile};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Mutex as SyncMutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};
use tokio::{sync::Mutex, task::spawn_blocking};

/// Sessions listed at most, for one agent.
const MAX_SESSIONS: usize = 5_000;
/// Files looked at together. Most of the time goes to waiting for the disk.
const READERS: usize = 8;
/// Whole files are read by fewer: nobody waits for that, and the machine has other work.
const COUNTERS: usize = 2;
/// Counted files saved at once.
const BATCH: usize = 16;
/// A session used this lately comes in as a thread to go on with, not a settled one, up to so
/// many that nobody went on with yet.
const FRESH: Millis = 3 * 24 * 60 * 60 * 1000;
const MAX_FRESH: usize = 10;
/// Where sessions are listed whose folder is gone.
const NOWHERE: &str = "Folders that no longer exist";

/// Two imports of the same session must see each other. One at a time also bounds memory.
static IMPORTING: Mutex<()> = Mutex::const_new(());
static LISTING: Mutex<()> = Mutex::const_new(());
static COUNTING: AtomicBool = AtomicBool::new(false);

/// Holds a flag that only one can have, until it is dropped: also when its task ends early.
struct Only(&'static AtomicBool);

impl Only {
    fn take(flag: &'static AtomicBool) -> Option<Self> {
        (!flag.swap(true, Ordering::AcqRel)).then_some(Self(flag))
    }
}

impl Drop for Only {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// What the store keeps of a file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    /// `None` when there is no conversation in it.
    glance: Option<Glance>,
    #[serde(default)]
    tally: Tally,
    /// Size of the file when its messages were counted.
    #[serde(default)]
    counted: u64,
}

struct Known {
    source: Source,
    file: SessionFile,
    entry: Entry,
    changed: bool,
}

impl Known {
    fn is_uncounted(&self) -> bool {
        self.entry.glance.is_some() && self.entry.counted != self.file.size
    }

    fn to_keep(&self) -> Option<KnownFile> {
        Some(KnownFile {
            path: self.file.path.to_str()?.to_owned(),
            size: i64::try_from(self.file.size).ok()?,
            modified: self.file.modified,
            data: serde_json::to_string(&self.entry).ok()?,
        })
    }
}

/// The agents that keep their sessions in the same files. The one to import them with comes
/// first.
struct Keeper {
    agents: Vec<AgentId>,
    source: Source,
}

impl Keeper {
    /// What `known` has for a session, whichever of the agents it is under.
    fn find<'a, T>(&self, known: &'a HashMap<(AgentId, String), T>, id: &str) -> Option<&'a T> {
        let mut agents = self.agents.iter();
        agents.find_map(|agent| known.get(&(agent.clone(), id.to_owned())))
    }
}

/// How well an agent can go on with a session: lower is better.
fn rank(id: &AgentId, status: &AgentStatus, settings: &Settings) -> (u8, bool) {
    let status = match status {
        AgentStatus::Ready => 0,
        AgentStatus::Missing { .. } => 2,
        _ => 1,
    };
    (status, *id != settings.default_config.agent)
}

fn keepers(app: &Shared, settings: &Settings) -> Vec<Keeper> {
    let mut agents = app.catalog.startable(settings);
    agents.sort_by_key(|(id, _, status)| rank(id, status, settings));
    let mut keepers: Vec<Keeper> = Vec::new();
    for (id, launch, _) in agents {
        let Some(source) = Source::of(&launch) else {
            continue;
        };
        match keepers.iter_mut().find(|keeper| keeper.source == source) {
            Some(keeper) => keeper.agents.push(id),
            None => keepers.push(Keeper {
                agents: vec![id],
                source,
            }),
        }
    }
    keepers
}

fn keeper_of(app: &Shared, settings: &Settings, agent: &AgentId) -> Option<Keeper> {
    let mut keepers = keepers(app, settings).into_iter();
    keepers.find(|keeper| keeper.agents.contains(agent))
}

/// The agent to go on with a session that `wanted` was listed under. The list may have been
/// made before it was known which of the agents with the same sessions are there at all.
async fn able(app: &Shared, settings: &Settings, keeper: &Keeper, wanted: AgentId) -> AgentId {
    if keeper.agents.len() == 1 {
        return wanted;
    }
    let catalog = &app.catalog;
    catalog
        .answers(settings, std::slice::from_ref(&wanted))
        .await;
    let is_ready = |id: &AgentId| {
        let mut all = catalog.startable(settings).into_iter();
        all.any(|(one, _, status)| one == *id && status == AgentStatus::Ready)
    };
    if is_ready(&wanted) {
        return wanted;
    }
    catalog.answers(settings, &keeper.agents).await;
    let best = keeper_of(app, settings, &wanted).map(|keeper| keeper.agents[0].clone());
    best.unwrap_or(wanted)
}

/// Applies `work` to every element, on a few threads.
fn on_threads<T: Send>(threads: usize, all: &mut [T], work: impl Fn(&mut T) + Sync) {
    let next = AtomicUsize::new(0);
    let slots: Vec<_> = all
        .iter_mut()
        .map(|one| SyncMutex::new(Some(one)))
        .collect();
    thread::scope(|scope| {
        for _ in 0..threads.min(slots.len()) {
            scope.spawn(|| {
                while let Some(slot) = slots.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let one = lock(slot).take();
                    if let Some(one) = one {
                        work(one);
                    }
                }
            });
        }
    });
}

/// Everything on disk, with what the store knows of it. New and changed files are read.
fn look(
    sources: Vec<Source>,
    stored: Vec<KnownFile>,
) -> (Vec<Known>, Vec<KnownFile>, Vec<String>, bool) {
    let mut stored: HashMap<String, KnownFile> = stored
        .into_iter()
        .map(|file| (file.path.clone(), file))
        .collect();
    let mut all = Vec::new();
    let mut truncated = false;
    for source in sources {
        let mut files = source.files();
        truncated |= files.len() > MAX_SESSIONS;
        // The older ones are not listed, but still known.
        for file in files.drain(MAX_SESSIONS.min(files.len())..) {
            stored.remove(file.path.to_str().unwrap_or_default());
        }
        for file in files {
            let known = stored.remove(file.path.to_str().unwrap_or_default());
            let same = known.as_ref().is_some_and(|known| {
                known.size.unsigned_abs() == file.size && known.modified == file.modified
            });
            let entry: Option<Entry> =
                known.and_then(|known| serde_json::from_str(&known.data).ok());
            let changed = !same || entry.is_none();
            let mut entry = entry.unwrap_or(Entry {
                glance: None,
                tally: Tally::default(),
                counted: 0,
            });
            if entry.tally.bytes > file.size {
                // Written anew: nothing counted before is in it.
                (entry.tally, entry.counted) = (Tally::default(), 0);
            }
            all.push(Known {
                source: source.clone(),
                file,
                entry,
                changed,
            });
        }
    }
    let mut changed: Vec<&mut Known> = all.iter_mut().filter(|known| known.changed).collect();
    on_threads(READERS, &mut changed, |known| {
        match known.source.glance(&known.file) {
            Ok(glance) => known.entry.glance = glance,
            // Tried again next time.
            Err(error) => {
                tracing::warn!("cannot read {}: {error}", known.file.path.display());
                known.entry.glance = None;
                known.changed = false;
            }
        }
    });
    let changed = all.iter().filter(|known| known.changed);
    let changed = changed.filter_map(Known::to_keep).collect();
    (all, changed, stored.into_keys().collect(), truncated)
}

pub async fn list(app: &Shared) -> Reply<SessionList> {
    let _alone = LISTING.lock().await;
    let store = &app.store;
    let settings = store.settings().await.map_err(internal)?;
    let keepers = keepers(app, &settings);
    let stored = store.session_files().await.map_err(internal)?;
    let sources: Vec<Source> = keepers.iter().map(|keeper| keeper.source.clone()).collect();
    let (mut all, changed, gone, truncated) = spawn_blocking(move || look(sources, stored))
        .await
        .map_err(internal)?;
    if !changed.is_empty() || !gone.is_empty() {
        let saved = store.session_files_save(changed, gone).await;
        saved.map_err(internal)?;
    }
    let here = Here::load(app).await?;
    let projects = store.projects().await.map_err(internal)?;
    let own = app.config.home.clone();
    // Newest first over all agents. Folders then come out in that order too.
    all.retain(|known| known.entry.glance.is_some());
    all.sort_by_key(|known| std::cmp::Reverse(known.entry.glance.as_ref().map(|g| g.last_active)));
    let (list, uncounted) = spawn_blocking(move || {
        let folders = arrange(&all, &keepers, &here, &projects, &own);
        let uncounted: Vec<Known> = all.into_iter().filter(Known::is_uncounted).collect();
        let list = SessionList {
            folders,
            counting: !uncounted.is_empty(),
            truncated,
        };
        (list, uncounted)
    })
    .await
    .map_err(internal)?;
    count(app, uncounted);
    Ok(list)
}

/// What became of sessions here.
struct Here {
    imports: HashMap<(AgentId, String), Import>,
    /// Native conversations of all threads.
    native: HashMap<(AgentId, String), ThreadId>,
    threads: HashMap<ThreadId, Thread>,
    /// Ids of all that began here, also those that their thread left.
    own: HashSet<String>,
}

impl Here {
    async fn load(app: &Shared) -> Reply<Self> {
        let store = &app.store;
        let imports = store.imports().await.map_err(internal)?.into_iter();
        let native = store.sessions().await.map_err(internal)?.into_iter();
        let mut threads = store.threads(false).await.map_err(internal)?;
        threads.extend(store.threads(true).await.map_err(internal)?);
        Ok(Self {
            imports: imports
                .map(|import| ((import.agent.clone(), import.native_id.clone()), import))
                .collect(),
            native: native
                .map(|(thread, session)| ((session.agent, session.native_id), thread))
                .collect(),
            threads: threads
                .into_iter()
                .map(|thread| (thread.id.clone(), thread))
                .collect(),
            own: store.own_sessions().await.map_err(internal)?,
        })
    }

    /// Imported threads among the active ones that nobody went on with.
    fn fresh(&self) -> usize {
        let threads = self.imports.values().filter(|import| {
            let thread = self.threads.get(&import.thread_id);
            thread.is_some_and(|thread| {
                thread.settled_at.is_none() && thread.last_activity_at <= import.seen_at
            })
        });
        threads.count()
    }

    /// Whether the thread of an import still follows the same conversation. It does not once it
    /// went on with a copy or was taken back to an earlier message.
    fn follows(&self, import: &Import) -> bool {
        let key = (import.agent.clone(), import.native_id.clone());
        self.native.get(&key) == Some(&import.thread_id)
    }
}

/// `all` is sorted, newest first.
fn arrange(
    all: &[Known],
    keepers: &[Keeper],
    here: &Here,
    projects: &[Project],
    own: &Path,
) -> Vec<SessionFolder> {
    let mut places = Places::new(projects, own);
    let glances = all.iter().filter_map(|known| known.entry.glance.as_ref());
    places.learn(glances.map(|glance| glance.folder.as_path()));
    let mut folders: Vec<SessionFolder> = Vec::new();
    let mut index: HashMap<PathBuf, usize> = HashMap::new();
    let open: Vec<_> = keepers.iter().map(|keeper| keeper.source.open()).collect();
    let names: Vec<_> = keepers.iter().map(|keeper| keeper.source.names()).collect();
    for known in all {
        let Some(glance) = &known.entry.glance else {
            continue;
        };
        let Some(at) = keepers
            .iter()
            .position(|keeper| keeper.source == known.source)
        else {
            continue;
        };
        let (keeper, id) = (&keepers[at], known.file.id.clone());
        let import = keeper.find(&here.imports, &id);
        let started_here = import.is_none()
            && (here.own.contains(&id) || keeper.find(&here.native, &id).is_some());
        if started_here || drafts::is_prompt(&glance.title) {
            continue;
        }
        let Some(place) = places.find(&glance.folder) else {
            continue;
        };
        // They are all listed together.
        let folder = if place.missing {
            PathBuf::new()
        } else {
            place.folder
        };
        let (Some(path), Some(ran_in)) = (folder.to_str(), glance.folder.to_str()) else {
            continue;
        };
        let session = PastSession {
            title: names[at].get(&id).unwrap_or(&glance.title).clone(),
            started_at: glance.started_at,
            last_active: glance.last_active,
            messages: (known.entry.counted > 0).then_some(known.entry.tally.messages),
            branch: glance.branch.clone(),
            ran_in: (!is_same(&glance.folder, &folder)).then(|| ran_in.to_owned()),
            open_in: open[at].get(&id).copied(),
            thread_id: import.map(|import| import.thread_id.clone()),
            behind: import.is_some_and(|import| {
                let thread = here.threads.get(&import.thread_id);
                here.follows(import)
                    && thread.is_some_and(|thread| is_behind(import, thread, glance.last_active))
            }),
            agent: import.map_or_else(|| keeper.agents[0].clone(), |import| import.agent.clone()),
            id,
        };
        let at = *index.entry(folder.clone()).or_insert_with(|| {
            let project = projects
                .iter()
                .find(|project| Some(&project.id) == place.project.as_ref());
            let own_name = folder.file_name();
            folders.push(SessionFolder {
                path: path.to_owned(),
                name: match (project, own_name) {
                    (Some(project), _) => project.name.clone(),
                    _ if place.missing => NOWHERE.to_owned(),
                    (None, Some(name)) => name.to_string_lossy().into_owned(),
                    (None, None) => path.to_owned(),
                },
                project_id: place.project.clone(),
                missing: place.missing,
                sessions: Vec::new(),
            });
            folders.len() - 1
        });
        folders[at].sessions.push(session);
    }
    folders.sort_by_key(|folder| folder.missing);
    folders
}

/// Counts messages in the background, unless that is being done already.
fn count(app: &Shared, mut uncounted: Vec<Known>) {
    if uncounted.is_empty() {
        return;
    }
    let Some(only) = Only::take(&COUNTING) else {
        return;
    };
    let store = app.store.clone();
    tokio::spawn(async move {
        let _only = only;
        while !uncounted.is_empty() {
            let rest = uncounted.split_off(BATCH.min(uncounted.len()));
            let mut batch = std::mem::replace(&mut uncounted, rest);
            let counted = spawn_blocking(move || {
                on_threads(COUNTERS, &mut batch, count_one);
                batch.iter().filter_map(Known::to_keep).collect()
            });
            let Ok(counted) = counted.await else { break };
            if let Err(error) = store.session_files_save(counted, Vec::new()).await {
                tracing::warn!("cannot keep how many messages sessions have: {error}");
                break;
            }
        }
    });
}

fn count_one(known: &mut Known) {
    match known.source.count(&known.file, known.entry.tally) {
        Ok(tally) => known.entry.tally = tally,
        Err(error) => tracing::warn!("cannot read {}: {error}", known.file.path.display()),
    }
    // Also after an error, or it would be tried for ever.
    known.entry.counted = known.file.size;
}

pub async fn import(app: &Shared, call: SessionImport) -> Reply<Thread> {
    let _alone = IMPORTING.lock().await;
    let store = &app.store;
    let settings = store.settings().await.map_err(internal)?;
    let Some(keeper) = keeper_of(app, &settings, &call.agent) else {
        return Err(invalid(format!(
            "The agent {} is turned off or not set up. Check it in the settings.",
            call.agent
        )));
    };
    let (source, id) = (keeper.source.clone(), call.id);
    let found = spawn_blocking(move || {
        let file = source.file(&id)?;
        let glance = source.glance(&file);
        let name = source.names().remove(&id);
        Some((source, file, glance, name))
    });
    let Some((source, file, glance, name)) = found.await.map_err(internal)? else {
        return Err(not_found(
            "This session is no longer on the disk. Look for sessions again.",
        ));
    };
    let glance = glance.map_err(|error| paths::explain(&file.path, &error))?;
    let Some(glance) = glance else {
        return Err(invalid("Nothing was said in this session."));
    };

    let here = Here::load(app).await?;
    let past = Past {
        source,
        file,
        glance: glance.clone(),
    };
    let import = keeper.find(&here.imports, &past.file.id).cloned();
    if let Some(import) = import {
        let Some(thread) = here.threads.get(&import.thread_id) else {
            return Err(internal("an import without a thread"));
        };
        if !here.follows(&import) || !is_behind(&import, thread, glance.last_active) {
            return Ok(thread.clone());
        }
        return app.engine.catch_up(app, import, past).await;
    }
    if let Some(thread) = keeper
        .find(&here.native, &past.file.id)
        .and_then(|id| here.threads.get(id))
    {
        return Ok(thread.clone());
    }

    let native_id = past.file.id.clone();
    if here.own.contains(&native_id) {
        return Err(conflict(
            "This session began in RustyCrew, in a thread that has left it since.",
        ));
    }
    let title = name.unwrap_or_else(|| glance.title.clone());
    let history = past.read(Millis::MIN).await?;
    if history.turns.is_empty() {
        return Err(invalid("Nothing was said in this session."));
    }
    let agent = able(app, &settings, &keeper, call.agent).await;
    let (project, workspace) =
        destination(app, call.project_id, call.trust, &glance, &title).await?;
    let default = project.default_config.clone();
    let default = default.unwrap_or_else(|| settings.default_config.clone());
    let model = history.model.or(glance.model.clone());
    let config = config(app, &agent, model.as_deref(), default);
    let id: ThreadId = new_id("thr").into();
    let import = Import {
        thread_id: id.clone(),
        agent,
        native_id,
        last_turn: 0,
        seen_at: glance.last_active,
    };
    let mut thread = Thread::new(id, project.id, title, config, workspace, glance.started_at);
    thread.last_activity_at = glance.last_active;
    let is_fresh = now().saturating_sub(glance.last_active) <= FRESH;
    if !is_fresh || here.fresh() >= MAX_FRESH {
        thread.settled_at = Some(glance.last_active);
    }
    app.engine.import(app, thread, import, history.turns).await
}

/// The project a thread goes to, and the folder it works in.
async fn destination(
    app: &Shared,
    chosen: Option<ProjectId>,
    trust: Option<UntrustedFolder>,
    glance: &Glance,
    title: &str,
) -> Reply<(Project, Workspace)> {
    let projects = app.store.projects().await.map_err(internal)?;
    let (own, folder) = (app.config.home.clone(), glance.folder.clone());
    let known = projects.clone();
    let files = app.store.session_files().await.map_err(internal)?;
    let place = spawn_blocking(move || {
        let mut places = Places::new(&known, &own);
        let place = places.find(&folder)?;
        if !place.missing {
            return Some(place);
        }
        let entries = files
            .iter()
            .filter_map(|file| serde_json::from_str::<Entry>(&file.data).ok());
        let folders: Vec<PathBuf> = entries
            .filter_map(|entry| Some(entry.glance?.folder))
            .collect();
        places.learn(folders.iter().map(PathBuf::as_path));
        places.find(&folder)
    });
    let place = place.await.map_err(internal)?;
    let id = chosen.or_else(|| place.as_ref()?.project.clone());
    let project = match (id, &place) {
        (Some(id), _) => {
            let found = projects.into_iter().find(|project| project.id == id);
            found.ok_or_else(|| not_found(NO_PROJECT))?
        }
        (None, Some(place)) if !place.missing => {
            let path = paths::text(&place.folder)?;
            projects::add(app, ProjectAdd { path, trust }).await?
        }
        _ => {
            return Err(conflict(format!(
                "The folder {} no longer exists. Choose the project to import this session into.",
                glance.folder.display()
            )));
        }
    };
    if project.scratch {
        let workspace = app.engine.scratch_folder(app, &project, title).await?;
        return Ok((project, workspace));
    }
    let worktree = place
        .filter(|place| place.project.as_ref().is_none_or(|id| *id == project.id))
        .filter(|place| Path::new(&project.path) == place.folder)
        .and_then(|place| place.worktree)
        .filter(|folder| is_worktree_of(folder, Path::new(&project.path)));
    let workspace = match worktree {
        Some(folder) => Workspace {
            kind: WorkspaceKind::Worktree,
            path: paths::text(&folder)?,
            branch: branch_of(&folder).await.or_else(|| glance.branch.clone()),
            base_branch: project.default_branch.clone(),
            borrowed: true,
        },
        None => Workspace {
            kind: WorkspaceKind::Local,
            path: project.path.clone(),
            branch: branch_of(Path::new(&project.path)).await,
            base_branch: None,
            borrowed: false,
        },
    };
    Ok((project, workspace))
}

async fn branch_of(folder: &Path) -> Option<String> {
    let repo = Repo::discover(folder).await.ok()??;
    repo.current_branch().await.ok()?
}

/// The settings of a thread. The model is the one used last, also when the agent does not list it.
fn config(app: &Shared, agent: &AgentId, model: Option<&str>, default: RunConfig) -> RunConfig {
    let info = app.catalog.get(agent);
    let model = model.map(|model| {
        let known = info.as_ref().and_then(|agent| agent.model(model));
        known.map_or(model, |known| &known.id).to_owned()
    });
    let same_agent = default.agent == *agent;
    let same_model = same_agent && (model.is_none() || default.model == model);
    if same_model {
        return RunConfig {
            plan: false,
            ..default
        };
    }
    RunConfig {
        agent: agent.clone(),
        model,
        effort: None,
        mode: default.mode,
        plan: false,
        options: Default::default(),
    }
}

#[cfg(test)]
mod tests;
