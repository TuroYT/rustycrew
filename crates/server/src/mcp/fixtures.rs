//! Threads for tests.

use rustycrew_proto::*;

pub fn thread(
    id: &str,
    parent: Option<&str>,
    status: ThreadStatus,
    mode: PermissionMode,
) -> Thread {
    let config = RunConfig {
        agent: "claude".into(),
        model: None,
        effort: None,
        mode,
        plan: false,
        options: Default::default(),
    };
    let workspace = Workspace {
        kind: WorkspaceKind::Local,
        path: "/x".into(),
        branch: None,
        base_branch: None,
        borrowed: false,
    };
    Thread {
        status,
        origin: parent.map(|parent| ThreadOrigin {
            kind: OriginKind::Delegate,
            thread_id: Some(parent.into()),
        }),
        ..Thread::new(id.into(), "p".into(), id, config, workspace, 0)
    }
}
