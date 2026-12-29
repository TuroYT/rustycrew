//! Which sessions are listed and ticked, and the words about them.

use rustycrew_i18n::{one, t};
use rustycrew_proto::{AgentId, PastSession, ProjectId, SessionFolder, SessionHolder};
use std::collections::BTreeSet;

/// What names a session: an agent, and its own name for it.
pub type Key = (AgentId, String);

pub fn key(session: &PastSession) -> Key {
    (session.agent.clone(), session.id.clone())
}

/// Whether importing it does something: it is new here, or went on since.
pub fn is_wanted(session: &PastSession) -> bool {
    session.thread_id.is_none() || session.behind
}

/// Holds the sessions whose folder is gone, and that no project took the place of.
pub fn is_gone(folder: &SessionFolder) -> bool {
    folder.missing && folder.project_id.is_none()
}

/// The folders that the dialog is limited to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Project(ProjectId),
    Folder(String),
}

impl Scope {
    pub fn of(folder: &SessionFolder) -> Self {
        match &folder.project_id {
            Some(id) => Self::Project(id.clone()),
            None => Self::Folder(folder.path.clone()),
        }
    }

    fn holds(&self, folder: &SessionFolder) -> bool {
        *self == Self::All || *self == Self::of(folder)
    }

    /// As the value of an option.
    pub fn to_value(&self) -> String {
        match self {
            Self::All => String::new(),
            Self::Project(id) => format!("project:{id}"),
            Self::Folder(path) => format!("folder:{path}"),
        }
    }

    pub fn from_value(value: &str) -> Self {
        match value.split_once(':') {
            Some(("project", id)) => Self::Project(id.into()),
            Some(("folder", path)) => Self::Folder(path.to_owned()),
            _ => Self::All,
        }
    }
}

/// The folders of `scope` with the sessions that `query` finds. A folder whose own name or path
/// matches keeps all of its sessions.
pub fn shown(folders: &[SessionFolder], scope: &Scope, query: &str) -> Vec<SessionFolder> {
    let query = query.trim().to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&query);
    let in_scope = folders.iter().filter(|folder| scope.holds(folder));
    in_scope
        .filter_map(|folder| {
            if query.is_empty() || has(&folder.name) || has(&folder.path) {
                return Some(folder.clone());
            }
            let found = folder.sessions.iter().filter(|session| {
                has(&session.title) || session.branch.as_deref().is_some_and(has)
            });
            let sessions: Vec<_> = found.cloned().collect();
            (!sessions.is_empty()).then(|| SessionFolder {
                sessions,
                ..folder.clone()
            })
        })
        .collect()
}

/// Whether all or some of what can be imported from `sessions` is ticked.
pub fn ticked(sessions: &[PastSession], picked: &BTreeSet<Key>) -> (bool, bool) {
    let (mut wanted, mut on) = (0usize, 0usize);
    for session in sessions.iter().filter(|session| is_wanted(session)) {
        wanted += 1;
        on += usize::from(picked.contains(&key(session)));
    }
    (wanted > 0 && on == wanted, on > 0 && on < wanted)
}

/// A path as people write it: `~` for the home folder.
pub fn short_path(path: &str, home: &str) -> String {
    let home = home.trim_end_matches(['/', '\\']);
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with(['/', '\\'])) => {
            format!("~{rest}")
        }
        _ => path.to_owned(),
    }
}

/// What is counted, for [`count_of`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    Session,
    Message,
    Project,
    Item,
}

/// `1 session`, `3 projects`.
pub fn count_of(count: usize, thing: Thing) -> String {
    let (single, many) = match thing {
        Thing::Session => (t!("session", "session"), t!("sessions", "sessions")),
        Thing::Message => (t!("message", "message"), t!("messages", "messages")),
        Thing::Project => (t!("project", "projet"), t!("projects", "projets")),
        Thing::Item => (t!("item", "élément"), t!("items", "éléments")),
    };
    let noun = if one(count) { single } else { many };
    format!("{count} {noun}")
}

/// The main button. It says which of the two it does when it only does one.
pub fn import_words(new: usize, behind: usize) -> String {
    match (new, behind) {
        (0, 0) => t!("Import", "Importer").into(),
        (0, n) => {
            let sessions = count_of(n, Thing::Session);
            t!(
                format!("Update {sessions}"),
                format!("Mettre à jour {sessions}")
            )
        }
        (n, m) => {
            let sessions = count_of(n + m, Thing::Session);
            t!(format!("Import {sessions}"), format!("Importer {sessions}"))
        }
    }
}

/// The mark of a session that is in use, and what that means for importing it.
pub fn open_words(holder: SessionHolder) -> (&'static str, &'static str) {
    match holder {
        SessionHolder::Terminal => (
            t!("Open in a terminal", "Ouverte dans un terminal"),
            t!(
                "Your next message goes on in a copy, so that the one in the terminal stays as it is.",
                "Votre prochain message continue dans une copie : celle du terminal reste telle quelle."
            ),
        ),
        SessionHolder::Program => (
            t!("Open in another program", "Ouverte dans un autre programme"),
            t!(
                "Your next message goes on in a copy, so that the one in the other program stays as it is.",
                "Votre prochain message continue dans une copie : celle de l’autre programme reste telle quelle."
            ),
        ),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn session(id: &str, title: &str) -> PastSession {
        PastSession {
            agent: "claude".into(),
            id: id.into(),
            title: title.into(),
            started_at: 0,
            last_active: 0,
            messages: None,
            branch: None,
            ran_in: None,
            open_in: None,
            thread_id: None,
            behind: false,
        }
    }

    pub fn folder(path: &str, project: Option<&str>, sessions: Vec<PastSession>) -> SessionFolder {
        SessionFolder {
            path: path.into(),
            name: path.rsplit('/').next().unwrap_or(path).into(),
            project_id: project.map(Into::into),
            missing: false,
            sessions,
        }
    }

    #[test]
    fn a_search_looks_at_titles_branches_and_folders() {
        let mut on_branch = session("2", "Other");
        on_branch.branch = Some("fix/été".into());
        let folders = [
            folder(
                "/code/ledger",
                Some("p"),
                vec![session("1", "Fix totals"), on_branch],
            ),
            folder("/code/notes", None, vec![session("3", "Fix dates")]),
        ];
        let found = |scope: &Scope, query: &str| -> Vec<String> {
            let shown = shown(&folders, scope, query);
            let sessions = shown.iter().flat_map(|folder| &folder.sessions);
            sessions.map(|session| session.id.clone()).collect()
        };
        assert_eq!(found(&Scope::All, "  "), ["1", "2", "3"]);
        assert_eq!(found(&Scope::All, "fix t"), ["1"]);
        assert_eq!(found(&Scope::All, "ÉTÉ"), ["2"]);
        assert_eq!(found(&Scope::All, "LEDGER"), ["1", "2"]);
        assert_eq!(found(&Scope::Project("p".into()), "fix"), ["1", "2"]);
        assert_eq!(found(&Scope::Folder("/code/notes".into()), ""), ["3"]);
        assert!(found(&Scope::All, "nothing").is_empty());
        assert!(shown(&[], &Scope::All, "").is_empty());
    }

    #[test]
    fn a_scope_survives_being_an_option() {
        let scopes = [
            Scope::All,
            Scope::Project("p:1".into()),
            Scope::Folder("C:\\code\\a:b".into()),
            // Those whose folder is gone.
            Scope::Folder(String::new()),
        ];
        for scope in scopes {
            assert_eq!(Scope::from_value(&scope.to_value()), scope);
        }
    }

    #[test]
    fn what_is_already_here_does_not_count_for_the_box_of_a_folder() {
        let mut here = session("1", "Here");
        here.thread_id = Some("t".into());
        let mut behind = here.clone();
        (behind.id, behind.behind) = ("2".into(), true);
        let all = [here.clone(), behind, session("3", "New")];
        let picked = |ids: &[&str]| {
            ids.iter()
                .map(|id| ("claude".into(), (*id).into()))
                .collect()
        };
        assert_eq!(ticked(&all, &picked(&[])), (false, false));
        assert_eq!(ticked(&all, &picked(&["3"])), (false, true));
        assert_eq!(ticked(&all, &picked(&["2", "3"])), (true, false));
        assert_eq!(ticked(&[here], &picked(&["1"])), (false, false));
        assert_eq!(ticked(&[], &picked(&[])), (false, false));
    }

    #[test]
    fn the_button_says_what_it_does() {
        assert_eq!(import_words(0, 0), "Import");
        assert_eq!(import_words(1, 0), "Import 1 session");
        assert_eq!(import_words(2, 1), "Import 3 sessions");
        assert_eq!(import_words(0, 1), "Update 1 session");
    }

    #[test]
    fn the_home_folder_is_a_tilde() {
        assert_eq!(short_path("/home/ada/code", "/home/ada"), "~/code");
        assert_eq!(short_path("/home/ada", "/home/ada/"), "~");
        assert_eq!(
            short_path("/home/adam/code", "/home/ada"),
            "/home/adam/code"
        );
        assert_eq!(short_path("C:\\Users\\ada\\x", "C:\\Users\\ada"), "~\\x");
        assert_eq!(short_path("/srv", ""), "/srv");
        assert_eq!(short_path("/srv", "/"), "/srv");
        assert_eq!(short_path("", "/home/ada"), "");
    }

    #[test]
    fn a_lost_folder_that_became_a_project_is_not_gone() {
        let mut lost = folder("/gone", None, vec![]);
        assert!(!is_gone(&lost));
        lost.missing = true;
        assert!(is_gone(&lost));
        lost.project_id = Some("p".into());
        assert!(!is_gone(&lost));
    }
}
