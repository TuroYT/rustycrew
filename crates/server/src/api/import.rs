//! Importing the setup of T3 Code. See [`crate::t3`] for what is read and compared.

use super::{Reply, invalid, paths, projects, settings};
use crate::{
    Shared, auth,
    hub::ClientId,
    t3::{self, Pick, Profile, Wanted},
    util::internal,
};
use rustycrew_proto::{rpc::*, *};
use std::{collections::HashSet, path::PathBuf};
use tokio::sync::Mutex;

const MAX_LINES: usize = 10_000;

/// Reads, compares and saves in several steps: one import at a time.
static IMPORTING: Mutex<()> = Mutex::const_new(());

/// Whether the caller sits at this machine and may change its settings. The files of another
/// program are nobody else's business, and what is imported runs here.
fn is_here(app: &Shared, client: ClientId, device: &Device) -> bool {
    device.access == Access::Full && (app.hub.is_local(client) || auth::is_command_line(device))
}

fn check(app: &Shared, client: ClientId, device: &Device) -> Reply<()> {
    if is_here(app, client, device) {
        return Ok(());
    }
    Err(RpcError::new(
        ErrorCode::Forbidden,
        "Only the computer that RustyCrew runs on can import from T3 Code. Open RustyCrew there, or run `rustycrew import-t3-code` in its terminal.",
    ))
}

fn usual() -> Option<PathBuf> {
    let set = std::env::var_os("T3CODE_HOME").map(PathBuf::from);
    t3::find(set, std::env::home_dir().as_deref())
}

pub fn find(app: &Shared, client: ClientId, device: &Device) -> ImportSource {
    if !is_here(app, client, device) {
        return ImportSource::default();
    }
    ImportSource {
        here: true,
        folder: usual().map(|folder| folder.to_string_lossy().into_owned()),
    }
}

pub async fn preview(
    app: &Shared,
    client: ClientId,
    device: &Device,
    call: ImportPreview,
) -> Reply<ImportPlan> {
    check(app, client, device)?;
    let profile = read(call.folder).await?;
    let stored = app.store.settings().await.map_err(internal)?;
    let known = app.store.projects().await.map_err(internal)?;
    Ok(t3::plan(&stored, &known, &profile))
}

async fn read(folder: Option<String>) -> Reply<Profile> {
    let folder = match folder.filter(|folder| !folder.trim().is_empty()) {
        Some(folder) => paths::expand(&folder)?,
        None => usual().ok_or_else(|| {
            super::not_found("T3 Code was not found on this computer. Choose its folder.")
        })?,
    };
    let home = paths::home()?;
    let read = move || t3::read(&folder, &home);
    tokio::task::spawn_blocking(read).await.map_err(internal)?
}

pub async fn apply(
    app: &Shared,
    client: ClientId,
    device: &Device,
    call: ImportApply,
) -> Reply<ImportResult> {
    check(app, client, device)?;
    if call.lines.len() > MAX_LINES {
        return Err(invalid("These are too many lines for one import."));
    }
    let _alone = IMPORTING.lock().await;
    let profile = read(call.folder).await?;
    let chosen: HashSet<String> = call.lines.into_iter().collect();
    let mut result = ImportResult::default();
    save_settings(app, device, &profile, &chosen, &mut result).await?;
    save_projects(app, &profile, &chosen, &call.trust, &mut result).await?;
    Ok(result)
}

/// One save for all of them: either every chosen line is taken, or none.
async fn save_settings(
    app: &Shared,
    device: &Device,
    profile: &Profile,
    chosen: &HashSet<String>,
    result: &mut ImportResult,
) -> Reply<()> {
    let stored = app.store.settings().await.map_err(internal)?;
    let (next, groups) = t3::settings(&stored, profile, Pick::Only(chosen));
    let lines = groups.into_iter().flat_map(|group| group.lines);
    // The client writes those that have a preference.
    let lines = lines.filter(|line| chosen.contains(&line.id) && line.pref.is_none());
    let (mut open, blocked): (Vec<_>, Vec<_>) = lines
        .filter(|line| line.state != ImportState::Same)
        .partition(|line| line.state.is_open());
    result.failed.extend(blocked);
    let mut stored = stored;
    stored.migrate_keybindings();
    let changes = SettingsPatch::between(&stored, &next)?;
    if !changes.is_empty()
        && let Err(error) = settings::save(app, device, &changes).await
    {
        open.iter_mut().for_each(|line| fail(line, &error));
        result.failed.append(&mut open);
        return Ok(());
    }
    result.done.append(&mut open);
    Ok(())
}

async fn save_projects(
    app: &Shared,
    profile: &Profile,
    chosen: &HashSet<String>,
    trust: &[UntrustedFolder],
    result: &mut ImportResult,
) -> Reply<()> {
    // As they are now: an agent that was not taken cannot be the default of a project.
    let settings = app.store.settings().await.map_err(internal)?;
    let known = app.store.projects().await.map_err(internal)?;
    let wanted = t3::projects(&settings, &known, profile).into_iter();
    for wanted in wanted.filter(|wanted| chosen.contains(&wanted.line.id)) {
        let done = match &wanted.folder {
            Some(folder) => save_project(app, folder, trust, &wanted).await,
            None if wanted.line.state == ImportState::Same => continue,
            None => {
                result.failed.push(wanted.line);
                continue;
            }
        };
        let mut line = wanted.line;
        match done {
            Ok(()) => result.done.push(line),
            Err(error) => {
                fail(&mut line, &error);
                result.failed.push(line);
            }
        }
    }
    Ok(())
}

async fn save_project(
    app: &Shared,
    folder: &str,
    trust: &[UntrustedFolder],
    wanted: &Wanted,
) -> Reply<()> {
    // Checks the path again, like one that a person typed.
    let path = folder.to_owned();
    let trust = trust.iter().find(|trusted| trusted.path == path).cloned();
    let registered = projects::add(app, ProjectAdd { path, trust }).await?;
    let project = wanted.over(&registered);
    if project != registered {
        projects::update(app, ProjectUpdate { project }).await?;
    }
    Ok(())
}

fn fail(line: &mut ImportLine, error: &RpcError) {
    line.state = ImportState::Blocked;
    line.notes = vec![error.message.clone()];
}
