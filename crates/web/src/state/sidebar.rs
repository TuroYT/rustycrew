//! How threads are grouped, marked and filtered in the sidebar.

use rustycrew_proto::*;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Groups {
    /// Waiting for the user, from every project, longest wait first.
    pub needs_you: Vec<ThreadId>,
    pub pinned: Vec<ThreadId>,
    /// One per project, in the user's order.
    pub projects: Vec<ProjectGroup>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectGroup {
    pub id: ProjectId,
    /// Most recent activity first.
    pub active: Vec<ThreadId>,
    pub settled: Vec<ThreadId>,
}

/// Every visible thread lands in exactly one list. With a filter, threads match by
/// title, branch or project name, and projects without a match disappear.
pub fn group(projects: &[Project], threads: &[Thread], filter: &str) -> Groups {
    let filtering = !filter.trim().is_empty();
    let name_of = |id: &ProjectId| {
        projects
            .iter()
            .find(|p| p.id == *id)
            .map(|p| p.name.as_str())
    };
    let mut shown: Vec<&Thread> = threads
        .iter()
        .filter(|t| t.archived_at.is_none())
        .filter(|t| {
            !filtering || {
                let branch = t.workspace.branch.as_deref().unwrap_or_default();
                let project = name_of(&t.project_id).unwrap_or_default();
                crate::fuzzy::find(filter, &format!("{} {branch} {project}", t.title)).is_some()
            }
        })
        .collect();
    shown.sort_by(|a, b| {
        let recent = b.last_activity_at.cmp(&a.last_activity_at);
        recent.then_with(|| a.id.cmp(&b.id))
    });

    let mut groups = Groups {
        projects: projects
            .iter()
            .map(|project| ProjectGroup {
                id: project.id.clone(),
                active: Vec::new(),
                settled: Vec::new(),
            })
            .collect(),
        ..Groups::default()
    };
    for thread in shown {
        let id = thread.id.clone();
        if thread.status.needs_user() {
            groups.needs_you.push(id);
        } else if thread.pinned {
            groups.pinned.push(id);
        } else if let Some(group) = groups
            .projects
            .iter_mut()
            .find(|g| g.id == thread.project_id)
        {
            if thread.settled_at.is_some() && !thread.status.is_busy() {
                group.settled.push(id);
            } else {
                group.active.push(id);
            }
        }
    }
    groups.needs_you.reverse();
    if filtering {
        groups
            .projects
            .retain(|group| !group.active.is_empty() || !group.settled.is_empty());
    }
    groups
}

impl Groups {
    /// Threads from top to bottom as displayed, for the next, previous and jump commands.
    pub fn visible(
        &self,
        collapsed: &BTreeSet<ProjectId>,
        settled_open: &BTreeSet<ProjectId>,
        filtering: bool,
    ) -> Vec<ThreadId> {
        let mut out: Vec<ThreadId> = self.needs_you.iter().chain(&self.pinned).cloned().collect();
        for group in &self.projects {
            if !filtering && collapsed.contains(&group.id) {
                continue;
            }
            out.extend(group.active.iter().cloned());
            if filtering || settled_open.contains(&group.id) {
                out.extend(group.settled.iter().cloned());
            }
        }
        out
    }
}

/// The thread `step` places away from `current`, stopping at both ends. Without a
/// current thread, the first or the last one.
pub fn neighbour(
    visible: &[ThreadId],
    current: Option<&ThreadId>,
    step: isize,
) -> Option<ThreadId> {
    let last = visible.len().checked_sub(1)?;
    let at = current.and_then(|id| visible.iter().position(|v| v == id));
    let next = match at {
        Some(at) => at.saturating_add_signed(step).min(last),
        None if step < 0 => last,
        None => 0,
    };
    (at != Some(next)).then(|| visible[next].clone())
}

/// The status shape shown left of a title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Running,
    NeedsYou,
    Failed,
    Unread,
    Idle,
}

pub fn mark(thread: &Thread) -> Mark {
    match thread.status {
        ThreadStatus::NeedsApproval | ThreadStatus::NeedsAnswer => Mark::NeedsYou,
        ThreadStatus::Starting | ThreadStatus::Running => Mark::Running,
        // A failure the user already looked at stays marked until the next turn.
        ThreadStatus::Failed => Mark::Failed,
        ThreadStatus::Idle if thread.unread => Mark::Unread,
        ThreadStatus::Idle => Mark::Idle,
    }
}

impl Mark {
    /// Read by screen readers.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::Running => Some("Running"),
            Self::NeedsYou => Some("Needs you"),
            Self::Failed => Some("Failed"),
            Self::Unread => Some("Unread"),
            Self::Idle => None,
        }
    }
}

/// `(2) Fix login · RustyCrew`: the count is the number of threads waiting.
pub fn page_title(waiting: usize, screen: Option<&str>) -> String {
    let count = match waiting {
        0 => String::new(),
        n => format!("({n}) "),
    };
    match screen.map(str::trim).filter(|title| !title.is_empty()) {
        Some(title) => format!("{count}{title} · {PRODUCT}"),
        None => format!("{count}{PRODUCT}"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn project(id: &str, position: i64) -> Project {
        Project {
            id: id.into(),
            name: format!("Project {id}"),
            path: format!("/{id}"),
            is_git: true,
            default_branch: None,
            missing: false,
            position,
            created_at: 0,
            default_config: None,
            default_workspace: None,
            actions: Vec::new(),
        }
    }

    pub fn thread(id: &str, project: &str) -> Thread {
        Thread {
            id: id.into(),
            project_id: project.into(),
            title: format!("Thread {id}"),
            config: Settings::default().default_config,
            workspace: Workspace {
                kind: WorkspaceKind::Local,
                path: "/".into(),
                branch: None,
                base_branch: None,
            },
            status: ThreadStatus::Idle,
            origin: None,
            pinned: false,
            settled_at: None,
            archived_at: None,
            unread: false,
            created_at: 0,
            last_activity_at: 0,
            queue_paused: false,
            pull_request: None,
            context: None,
        }
    }

    fn ids(list: &[ThreadId]) -> Vec<&str> {
        list.iter().map(ThreadId::as_str).collect()
    }

    fn sample() -> (Vec<Project>, Vec<Thread>) {
        let at = |id: &str, project: &str, activity: Millis, edit: fn(&mut Thread)| {
            let mut t = thread(id, project);
            t.last_activity_at = activity;
            edit(&mut t);
            t
        };
        let threads = vec![
            at("old", "p", 1, |_| {}),
            at("new", "p", 9, |t| {
                t.workspace.branch = Some("crew/login".into())
            }),
            at("settled", "p", 5, |t| t.settled_at = Some(1)),
            at("resumed", "p", 6, |t| {
                t.settled_at = Some(1);
                t.status = ThreadStatus::Running;
            }),
            at("archived", "p", 9, |t| t.archived_at = Some(1)),
            at("pinned", "q", 3, |t| t.pinned = true),
            at("late", "q", 8, |t| t.status = ThreadStatus::NeedsAnswer),
            at("early", "p", 2, |t| {
                t.status = ThreadStatus::NeedsApproval;
                t.pinned = true;
            }),
            at("orphan", "gone", 2, |_| {}),
        ];
        (vec![project("p", 1), project("q", 2)], threads)
    }

    #[test]
    fn each_thread_lands_in_one_group() {
        let (projects, threads) = sample();
        let groups = group(&projects, &threads, "");
        assert_eq!(ids(&groups.needs_you), ["early", "late"]);
        assert_eq!(ids(&groups.pinned), ["pinned"]);
        assert_eq!(ids(&groups.projects[0].active), ["new", "resumed", "old"]);
        assert_eq!(ids(&groups.projects[0].settled), ["settled"]);
        assert!(groups.projects[1].active.is_empty(), "empty projects stay");
    }

    #[test]
    fn nothing_groups_to_nothing() {
        assert_eq!(group(&[], &[], ""), Groups::default());
        assert_eq!(group(&[], &[thread("a", "p")], "a"), Groups::default());
    }

    #[test]
    fn filters_look_at_title_branch_and_project() {
        let (projects, threads) = sample();
        let groups = group(&projects, &threads, "login");
        assert_eq!(ids(&groups.projects[0].active), ["new"]);
        assert_eq!(groups.projects.len(), 1);
        let groups = group(&projects, &threads, "project q");
        assert_eq!(ids(&groups.needs_you), ["late"]);
        assert_eq!(ids(&groups.pinned), ["pinned"]);
        assert!(groups.projects.is_empty());
        assert_eq!(
            group(&projects, &threads, "  "),
            group(&projects, &threads, "")
        );
    }

    #[test]
    fn the_visible_order_skips_folded_threads() {
        let (projects, threads) = sample();
        let groups = group(&projects, &threads, "");
        let none = BTreeSet::new();
        let p: BTreeSet<ProjectId> = [ProjectId::from("p")].into();
        assert_eq!(
            ids(&groups.visible(&none, &none, false)),
            ["early", "late", "pinned", "new", "resumed", "old"]
        );
        assert_eq!(
            ids(&groups.visible(&none, &p, false)).last(),
            Some(&"settled")
        );
        assert_eq!(
            ids(&groups.visible(&p, &p, false)),
            ["early", "late", "pinned"]
        );
        assert_eq!(groups.visible(&p, &none, true).len(), 7);
    }

    #[test]
    fn neighbours_stop_at_the_ends() {
        let list: Vec<ThreadId> = ["a", "b", "c"].map(ThreadId::from).to_vec();
        let near = |current: Option<&str>, step| {
            neighbour(&list, current.map(ThreadId::from).as_ref(), step).map(|id| id.to_string())
        };
        assert_eq!(near(Some("a"), 1).as_deref(), Some("b"));
        assert_eq!(near(Some("c"), 1), None);
        assert_eq!(near(Some("a"), -1), None);
        assert_eq!(near(None, 1).as_deref(), Some("a"));
        assert_eq!(near(Some("gone"), -1).as_deref(), Some("c"));
        assert_eq!(neighbour(&[], None, 1), None);
        assert_eq!(neighbour(&list[..1], Some(&"a".into()), 1), None);
    }

    #[test]
    fn marks_prefer_what_needs_attention() {
        let mut t = thread("a", "p");
        assert_eq!(mark(&t), Mark::Idle);
        t.unread = true;
        assert_eq!(mark(&t), Mark::Unread);
        t.status = ThreadStatus::Running;
        assert_eq!(mark(&t), Mark::Running);
        t.status = ThreadStatus::Failed;
        assert_eq!(mark(&t), Mark::Failed);
        t.status = ThreadStatus::NeedsAnswer;
        assert_eq!(mark(&t), Mark::NeedsYou);
    }

    #[test]
    fn titles_count_waiting_threads() {
        assert_eq!(page_title(0, None), "RustyCrew");
        assert_eq!(
            page_title(2, Some("Fix login")),
            "(2) Fix login · RustyCrew"
        );
        assert_eq!(page_title(1, Some("  ")), "(1) RustyCrew");
    }
}
