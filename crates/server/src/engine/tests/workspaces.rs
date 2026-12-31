//! Worktrees, their setup and their end.

use super::*;
use rustycrew_proto::PermissionMode::*;

impl World {
    async fn in_worktree(&self, message: &str) -> ThreadId {
        let mut new = self.options(FullAccess, Some(message));
        new.workspace = WorkspaceKind::Worktree;
        self.create(new).await.unwrap().id
    }

    fn branches(&self) -> Vec<String> {
        let names = git(self.folder(), &["branch", "--format=%(refname:short)"]);
        names.lines().map(str::to_owned).collect()
    }
}

#[tokio::test]
async fn a_worktree_is_created_and_prepared_before_the_first_prompt() {
    let mut world = World::new().await;
    world
        .set_actions(&["echo ready > ready.txt; echo 🦀", "echo no >&2; exit 3"])
        .await;
    let id = world.in_worktree("Edit: the notes!").await;
    let view = world.settled(&id).await;
    let workspace = &view.thread.workspace;
    assert_eq!(workspace.branch.as_deref(), Some("crew/edit-the-notes"));
    assert_eq!(workspace.base_branch.as_deref(), Some("main"));
    let folder = Path::new(&workspace.path);
    assert!(
        folder.ends_with("worktrees/my-project/edit-the-notes"),
        "{folder:?}"
    );
    assert!(folder.join("notes.md").is_file());
    assert_eq!(world.file("notes.md"), None, "the project is left alone");
    assert_eq!(
        git(folder, &["branch", "--show-current"]),
        "crew/edit-the-notes"
    );

    let (steps, output) = setup(&view);
    assert_eq!(
        steps,
        [
            ("Check project and base branch", SetupState::Done),
            ("Check out files", SetupState::Done),
            ("Run setup script: Prepare", SetupState::Done),
            ("Run setup script: Prepare", SetupState::Failed),
            ("Start agent", SetupState::Done),
        ]
    );
    let printed: Vec<&str> = output.lines().collect();
    assert_eq!(
        printed,
        [
            "$ echo ready > ready.txt; echo 🦀",
            "🦀",
            "$ echo no >&2; exit 3",
            "no"
        ]
    );
    let [(NoticeLevel::Warning, notice)] = notices(&view)[..] else {
        panic!("{:?}", notices(&view));
    };
    assert!(notice.contains("ended with code 3"), "{notice}");
    // The setup is not part of what the agent changed.
    let turn = &view.turns[0];
    assert_eq!(turn.status, TurnStatus::Completed);
    assert!(matches!(
        turn.checkpoint,
        Checkpoint::Ready { files: 1, .. }
    ));

    let view = world.turn(&id, "again").await;
    assert_eq!(view.thread.workspace, *workspace, "created once");
    assert_eq!(tools(&view).len(), 1);
}

/// The steps of the setup and what its commands printed.
fn setup(view: &ThreadView) -> (Vec<(&str, SetupState)>, &str) {
    let mut rows = view.items.iter().filter_map(|item| match &item.body {
        ItemBody::Setup { steps, output } => Some((steps, output)),
        _ => None,
    });
    let (steps, output) = rows.next().expect("a setup row");
    assert!(rows.next().is_none(), "one row for all of it");
    let steps = steps.iter().map(|step| (step.label.as_str(), step.state));
    (steps.collect(), output)
}

#[tokio::test]
async fn a_worktree_starts_from_the_newest_commit_of_the_remote() {
    let world = World::new().await;
    let remote = world.dir.path().join("remote");
    git(
        world.dir.path(),
        &["clone", "-q", "--bare", "project", "remote"],
    );
    let url = remote.to_str().unwrap();
    git(world.folder(), &["remote", "add", "origin", url]);
    git(world.folder(), &["fetch", "-q"]);
    // Somebody else pushes.
    git(world.dir.path(), &["clone", "-q", "remote", "other"]);
    let other = world.dir.path().join("other");
    std::fs::write(other.join("new.txt"), "new").unwrap();
    git(&other, &["add", "."]);
    git(&other, &["commit", "-q", "-m", "second"]);
    git(&other, &["push", "-q"]);

    let engine = &world.app.engine;
    let base = |branch: Option<&str>| {
        engine.remote_base(&world.app, &world.project.id, branch.map(str::to_owned))
    };
    assert_eq!(base(None).await.unwrap(), "origin/main");
    assert_eq!(base(Some("origin/main")).await.unwrap(), "origin/main");
    assert!(is_refused(base(Some("nope")).await, ErrorCode::Invalid));

    let start = async |world: &World| {
        let mut new = world.options(FullAccess, Some("hello"));
        new.workspace = WorkspaceKind::Worktree;
        new.base_branch = Some("origin/main".into());
        let id = world.create(new).await.unwrap().id;
        world.settled(&id).await
    };
    let view = start(&world).await;
    assert!(
        Path::new(&view.thread.workspace.path)
            .join("new.txt")
            .is_file()
    );
    assert_eq!(setup(&view).0[1], ("Fetch base branch", SetupState::Done));

    // Offline, it starts from what is known.
    std::fs::remove_dir_all(&remote).unwrap();
    let view = start(&world).await;
    assert_eq!(view.turns[0].status, TurnStatus::Completed);
    assert_eq!(setup(&view).0[1], ("Fetch base branch", SetupState::Failed));
    assert!(notices(&view)[0].1.contains("could not be fetched"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn threads_with_the_same_title_get_their_own_worktree() {
    let world = World::new().await;
    git(world.folder(), &["branch", "crew/same"]);
    let ids = join_all((0..4).map(|_| world.in_worktree("same"))).await;
    let mut branches = Vec::new();
    for id in &ids {
        let view = world.settled(id).await;
        assert_eq!(
            view.turns[0].status,
            TurnStatus::Completed,
            "{:?}",
            view.turns
        );
        branches.push(view.thread.workspace.branch.unwrap());
    }
    branches.sort();
    assert_eq!(
        branches,
        ["crew/same-2", "crew/same-3", "crew/same-4", "crew/same-5"]
    );
}

#[tokio::test]
async fn a_worktree_that_cannot_be_created_fails_the_turn() {
    let world = World::new().await;
    let mut new = world.options(FullAccess, Some("hello"));
    new.workspace = WorkspaceKind::Worktree;
    new.base_branch = Some("nowhere".into());
    let id = world.create(new).await.unwrap().id;
    let view = world.settled(&id).await;
    let error = view.turns[0].error.as_deref().unwrap();
    assert!(error.contains("could not be created"), "{error}");
    assert_eq!(view.thread.reason, None);
    let (steps, _) = setup(&view);
    assert_eq!(steps[1], ("Check out files", SetupState::Failed));
    assert_eq!(steps[2], ("Start agent", SetupState::Skipped));
    assert_eq!(world.branches(), ["main"]);

    std::fs::remove_dir_all(world.folder().join(".git")).unwrap();
    let mut new = world.options(FullAccess, None);
    new.workspace = WorkspaceKind::Worktree;
    assert!(is_refused(world.create(new).await, ErrorCode::Invalid));
}

#[tokio::test]
async fn deleting_a_thread_keeps_or_removes_its_worktree() {
    let world = World::new().await;
    let kept = world.in_worktree("edit kept").await;
    let gone = world.in_worktree("edit gone").await;
    let folder = |view: ThreadView| PathBuf::from(view.thread.workspace.path);
    let kept_folder = folder(world.settled(&kept).await);
    let gone_folder = folder(world.settled(&gone).await);

    world.delete(&kept, false).await.unwrap();
    assert!(kept_folder.join("notes.md").is_file());
    world.delete(&gone, true).await.unwrap();
    assert!(!gone_folder.exists());
    assert_eq!(
        world.branches(),
        ["crew/edit-gone", "crew/edit-kept", "main"]
    );
    for id in [kept, gone] {
        let view = world.app.engine.view(&world.app, &id, None).await;
        assert!(is_refused(view, ErrorCode::NotFound));
        assert!(is_refused(
            world.delete(&id, true).await,
            ErrorCode::NotFound
        ));
        let sent = world.deliver(&id, "x", Delivery::Queue).await;
        assert!(is_refused(sent, ErrorCode::NotFound));
    }
    assert_eq!(git(world.folder(), &["for-each-ref", "refs/rustycrew"]), "");
    assert!(lock(&world.app.engine.actors).mailboxes.is_empty());
}

#[tokio::test]
async fn a_shared_worktree_outlives_all_threads_but_the_last() {
    let world = World::new().await;
    let id = world.in_worktree("edit").await;
    let view = world.settled(&id).await;
    let folder = PathBuf::from(&view.thread.workspace.path);
    let engine = &world.app.engine;
    let fork = engine.fork(&world.app, &id, &view.turns[0].id).await;
    let fork = fork.unwrap();
    assert_eq!(fork.workspace, view.thread.workspace);
    let refused = world.delete(&id, true).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::Conflict);
    assert!(refused.message.contains(&fork.title), "{}", refused.message);
    world.delete(&fork.id, false).await.unwrap();
    world.delete(&id, true).await.unwrap();
    assert!(!folder.exists());
}

#[tokio::test]
async fn nobody_joins_a_worktree_that_is_going() {
    let world = World::new().await;
    let id = world.in_worktree("edit").await;
    let folder = PathBuf::from(world.settled(&id).await.thread.workspace.path);
    // It ignores the hangup of its terminal, so the end of the thread takes a while.
    let open = TerminalOpen {
        project_id: world.project.id.clone(),
        thread_id: Some(id.clone()),
        cols: 80,
        rows: 24,
        command: Some("sh -c \"trap '' HUP; touch ready; sleep 60\"".into()),
    };
    let app = &world.app;
    app.terminals.open(app, open).await.unwrap();
    let deadline = Instant::now() + PATIENCE;
    while !folder.join("ready").exists() {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let config = world.options(FullAccess, None).config;
    let (deleted, joined) = tokio::join!(world.delete(&id, true), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(folder.exists(), "it is not gone yet");
        app.engine.create_beside(app, &id, config, None).await
    });
    deleted.unwrap();
    assert!(is_refused(joined, ErrorCode::Conflict));
    assert!(!folder.exists());
    assert_eq!(app.store.threads(false).await.unwrap(), []);
}

#[tokio::test]
async fn a_working_thread_can_be_deleted() {
    let world = World::new().await;
    let id = world.in_worktree("endless").await;
    let view = world.until(&id, |view| !said(view).is_empty()).await;
    world.send(&id, "later").await;
    let (first, second) = tokio::join!(world.delete(&id, true), world.delete(&id, true));
    assert!(first.is_ok() || second.is_ok(), "{first:?} {second:?}");
    assert!(!Path::new(&view.thread.workspace.path).exists());
    assert_eq!(world.app.store.threads(false).await.unwrap(), []);
}

/// What still writes in a worktree when its thread is deleted would bring it back.
/// Not on macOS, which does not tell what an agent left behind.
#[cfg(any(target_os = "linux", windows))]
#[tokio::test]
async fn programs_left_in_a_worktree_end_before_it_is_removed() {
    let mut world = World::new().await;
    let writer =
        |name: &str| format!("while :; do mkdir -p $PWD/out; date > $PWD/out/{name}; done");
    let server = format!("({}) >/dev/null 2>&1 &", writer("server"));
    world.set_actions(&[&server]).await;
    let id = world.in_worktree("edit").await;
    let view = world.settled(&id).await;
    let folder = PathBuf::from(&view.thread.workspace.path);
    // Ignores the hangup of its terminal.
    let open = TerminalOpen {
        project_id: world.project.id.clone(),
        thread_id: Some(id.clone()),
        cols: 80,
        rows: 24,
        command: Some(format!("sh -c \"trap '' HUP; {}\"", writer("terminal"))),
    };
    let app = &world.app;
    app.terminals.open(app, open).await.unwrap();
    let written = |name: &str| folder.join("out").join(name).exists();
    let deadline = Instant::now() + PATIENCE;
    while !(written("server") && written("terminal")) {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    world.delete(&id, true).await.unwrap();
    assert!(!folder.exists());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!folder.exists());
}

#[tokio::test]
async fn a_folder_taken_for_a_change_keeps_turns_waiting() {
    let world = World::new().await;
    let engine = &world.app.engine;
    let path = &world.project.path;
    let short = Duration::from_millis(50);
    let alone = engine.folder_alone(path, short).await.unwrap();
    let id = world.start("edit").await;
    world
        .until(&id, |view| view.thread.status == ThreadStatus::Starting)
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(world.view(&id).await.thread.status, ThreadStatus::Starting);
    assert_eq!(world.file("notes.md"), None);
    drop(alone);
    world.settled(&id).await;
    assert!(world.file("notes.md").is_some());

    let id = world.start("endless").await;
    world.until(&id, |view| !said(view).is_empty()).await;
    assert!(engine.folder_alone(path, short).await.is_none());
    world.enough(&id).await;
    // The turn after a refusal is not held up, and the folder is free again.
    assert!(engine.folder_alone(path, short).await.is_some());
}

#[tokio::test]
async fn a_delegated_thread_never_has_more_rights_than_its_parent() {
    let mut world = World::new().await;
    world.set_actions(&["touch setup.txt"]).await;
    let new = world.options(AcceptEdits, None);
    let parent = world.create(new).await.unwrap().id;
    let mut new = world.options(FullAccess, Some("hello"));
    new.workspace = WorkspaceKind::Worktree;
    new.origin = Some(ThreadOrigin {
        kind: OriginKind::Delegate,
        thread_id: Some(parent.clone()),
    });
    let child = world.create(new).await.unwrap();
    assert_eq!(child.config.mode, AcceptEdits);
    let view = world.settled(&child.id).await;
    assert!(tools(&view).is_empty(), "no command runs without approval");
    assert!(notices(&view)[0].1.contains("were not run"));

    let patch = |mode| ThreadPatch {
        config: Some(config(mode)),
        ..ThreadPatch::default()
    };
    let more = world.update(&child.id, patch(FullAccess)).await;
    assert!(is_refused(more, ErrorCode::Conflict));
    world.update(&child.id, patch(AcceptEdits)).await.unwrap();

    // The same for a schedule its agent made, but not for one of the user.
    for (made_by, runs) in [(Some(parent.clone()), false), (None, true)] {
        let mut new = world.options(AcceptEdits, Some("hello"));
        new.workspace = WorkspaceKind::Worktree;
        new.origin = Some(ThreadOrigin {
            kind: OriginKind::Schedule,
            thread_id: made_by,
        });
        let run = world.create(new).await.unwrap();
        let view = world.settled(&run.id).await;
        let folder = Path::new(&view.thread.workspace.path);
        assert_eq!(folder.join("setup.txt").exists(), runs);
        let refused = notices(&view)
            .iter()
            .any(|(_, text)| text.contains("were not run"));
        assert_eq!(refused, !runs);
    }

    // Nothing is set up for an agent's thread that still plans, even with full access.
    world.update(&parent, patch(FullAccess)).await.unwrap();
    for kind in [OriginKind::Delegate, OriginKind::Schedule] {
        let mut new = world.options(FullAccess, Some("hello"));
        new.config.plan = true;
        new.workspace = WorkspaceKind::Worktree;
        new.origin = Some(ThreadOrigin {
            kind,
            thread_id: Some(parent.clone()),
        });
        let planning = world.create(new).await.unwrap();
        assert!(planning.config.plan);
        let view = world.settled(&planning.id).await;
        let folder = Path::new(&view.thread.workspace.path);
        assert!(!folder.join("setup.txt").exists());
        assert!(notices(&view)[0].1.contains("were not run"));
    }

    // A parent that loses rights takes them from its children too.
    world.update(&parent, patch(Supervised)).await.unwrap();
    let view = world.turn(&child.id, "hello").await;
    assert_eq!(view.turns[1].config.mode, Supervised);
}
