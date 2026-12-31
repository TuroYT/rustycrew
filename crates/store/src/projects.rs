use crate::Result;
use crate::codec::{from_json, readable, to_json};
use crate::db::begin;
use rusqlite::{Connection, OptionalExtension, Row, params};
use rustycrew_proto::{
    AgentBrowser, Project, ProjectAction, ProjectId, RunConfig, ThreadId, WorkspaceKind,
};
use serde::{Deserialize, Serialize};

const COLUMNS: &str = "id, name, path, is_git, default_branch, missing, position, created_at, data";

#[derive(Serialize)]
struct DataOut<'a> {
    default_config: &'a Option<RunConfig>,
    default_workspace: &'a Option<WorkspaceKind>,
    actions: &'a [ProjectAction],
    pinned: bool,
    scratch: bool,
    /// `None` follows the settings.
    agent_browser: Option<bool>,
}

#[derive(Deserialize)]
struct DataIn {
    default_config: Option<RunConfig>,
    default_workspace: Option<WorkspaceKind>,
    actions: Vec<ProjectAction>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    scratch: bool,
    #[serde(default)]
    agent_browser: Option<bool>,
}

/// A project as stored, JSON not yet decoded.
pub(crate) struct ProjectRow {
    pub(crate) id: String,
    name: String,
    path: String,
    is_git: bool,
    default_branch: Option<String>,
    missing: bool,
    position: i64,
    created_at: i64,
    data: String,
}

impl ProjectRow {
    pub fn encode(project: &Project) -> Result<Self> {
        let data = to_json(&DataOut {
            default_config: &project.default_config,
            default_workspace: &project.default_workspace,
            actions: &project.actions,
            pinned: project.pinned,
            scratch: project.scratch,
            agent_browser: match project.agent_browser {
                Some(AgentBrowser::On) => Some(true),
                Some(AgentBrowser::Off) => Some(false),
                Some(AgentBrowser::General | AgentBrowser::Unknown) | None => None,
            },
        })?;
        Ok(Self {
            id: project.id.to_string(),
            name: project.name.clone(),
            path: project.path.clone(),
            is_git: project.is_git,
            default_branch: project.default_branch.clone(),
            missing: project.missing,
            position: project.position,
            created_at: project.created_at,
            data,
        })
    }

    pub fn decode(self) -> Result<Project> {
        let data: DataIn = from_json(&self.data)?;
        Ok(Project {
            id: self.id.into(),
            name: self.name,
            path: self.path,
            is_git: self.is_git,
            default_branch: self.default_branch,
            missing: self.missing,
            position: self.position,
            pinned: data.pinned,
            created_at: self.created_at,
            default_config: data.default_config,
            default_workspace: data.default_workspace,
            actions: data.actions,
            scratch: data.scratch,
            agent_browser: Some(match data.agent_browser {
                Some(true) => AgentBrowser::On,
                Some(false) => AgentBrowser::Off,
                None => AgentBrowser::General,
            }),
        })
    }

    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            path: row.get(2)?,
            is_git: row.get(3)?,
            default_branch: row.get(4)?,
            missing: row.get(5)?,
            position: row.get(6)?,
            created_at: row.get(7)?,
            data: row.get(8)?,
        })
    }
}

pub(crate) fn all(conn: &Connection) -> Result<Vec<ProjectRow>> {
    let sql = format!("SELECT {COLUMNS} FROM projects ORDER BY position, created_at, id");
    let mut stmt = conn.prepare_cached(&sql)?;
    readable("projects", stmt.query_map([], ProjectRow::read)?)
}

pub(crate) fn all_strict(conn: &Connection) -> Result<Vec<ProjectRow>> {
    let sql = format!("SELECT {COLUMNS} FROM projects ORDER BY position, created_at, id");
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map([], ProjectRow::read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn by_id(conn: &Connection, id: &ProjectId) -> Result<Option<ProjectRow>> {
    let sql = format!("SELECT {COLUMNS} FROM projects WHERE id = ?1");
    Ok(conn
        .prepare_cached(&sql)?
        .query_row([id.as_str()], ProjectRow::read)
        .optional()?)
}

pub(crate) fn by_path(conn: &Connection, path: &str) -> Result<Option<ProjectRow>> {
    let sql = format!("SELECT {COLUMNS} FROM projects WHERE path = ?1");
    Ok(conn
        .prepare_cached(&sql)?
        .query_row([path], ProjectRow::read)
        .optional()?)
}

pub(crate) fn save(conn: &Connection, row: &ProjectRow) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO projects (id, name, path, is_git, default_branch, missing, position, created_at, data)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (id) DO UPDATE SET
            name = excluded.name, path = excluded.path, is_git = excluded.is_git,
            default_branch = excluded.default_branch, missing = excluded.missing,
            position = excluded.position, created_at = excluded.created_at, data = excluded.data",
    )?
    .execute(params![
        row.id,
        row.name,
        row.path,
        row.is_git,
        row.default_branch,
        row.missing,
        row.position,
        row.created_at,
        row.data
    ])?;
    Ok(())
}

/// Deletes the project; its threads and everything under them go with it.
pub(crate) fn delete(conn: &mut Connection, id: &ProjectId) -> Result<Vec<ThreadId>> {
    let tx = begin(conn)?;
    let threads = {
        let mut stmt = tx.prepare_cached(
            "SELECT id FROM threads WHERE project_id = ?1 ORDER BY last_activity_at DESC, id",
        )?;
        stmt.query_map([id.as_str()], |row| row.get::<_, String>(0))?
            .map(|id| id.map(ThreadId::from))
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    tx.prepare_cached("DELETE FROM projects WHERE id = ?1")?
        .execute([id.as_str()])?;
    tx.commit()?;
    Ok(threads)
}
