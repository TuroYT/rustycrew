//! Threads for tests.

use rustycrew_proto::*;

pub fn thread(
    id: &str,
    parent: Option<&str>,
    status: ThreadStatus,
    mode: PermissionMode,
) -> Thread {
    Thread {
        id: id.into(),
        project_id: "p".into(),
        title: id.into(),
        config: RunConfig {
            agent: "claude".into(),
            model: None,
            effort: None,
            mode,
            plan: false,
        },
        workspace: Workspace {
            kind: WorkspaceKind::Local,
            path: "/x".into(),
            branch: None,
            base_branch: None,
        },
        status,
        origin: parent.map(|parent| ThreadOrigin {
            kind: OriginKind::Delegate,
            thread_id: Some(parent.into()),
        }),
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
