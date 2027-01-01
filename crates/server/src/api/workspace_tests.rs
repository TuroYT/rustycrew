//! The calls that tell more about a workspace: totals, lines, branch pages, text search,
//! pull requests, editors and the progress of long operations.

use super::harness::*;
use crate::auth::{Auth, Identity};
use rustycrew_platform::path::canonicalize;
use rustycrew_platform::testing::write_hook;
use rustycrew_proto::{rpc::*, *};
use rustycrew_store::Credential;
use std::{fs, path::Path};

fn refused<T: std::fmt::Debug>(reply: Result<T, RpcError>) -> ErrorCode {
    reply.expect_err("the call was refused").code
}

fn put(folder: &Path, name: &str, text: &str) {
    let path = folder.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn full<R: Rpc>() -> bool {
    R::FULL_ACCESS
}

async fn totals(world: &World, thread: &ThreadId, scope: DiffScope) -> DiffTotals {
    let call = GitTotals {
        thread_id: thread.clone(),
        scope,
        base: None,
    };
    world.call(call).await.unwrap()
}

#[tokio::test]
async fn totals_count_without_sending_the_text_and_follow_the_scope() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    let none = totals(&world, &id, DiffScope::Uncommitted).await;
    assert_eq!((none.files, none.additions, none.deletions), (0, 0, 0));

    put(world.folder(), "new.txt", "a\nb\nc\n");
    put(world.folder(), "README.md", "# Changed\n");
    let now = totals(&world, &id, DiffScope::Uncommitted).await;
    assert_eq!((now.files, now.additions, now.deletions), (2, 4, 1));
    assert_eq!(now.base, None);
    let diff = world
        .call(GitDiffGet {
            thread_id: id.clone(),
            scope: DiffScope::Uncommitted,
            ignore_whitespace: false,
            base: None,
        })
        .await
        .unwrap();
    assert_eq!(diff.totals(), (now.files, now.additions, now.deletions));

    // A branch names the branch it is measured from, and `base` replaces it.
    git(world.folder(), &["switch", "-qc", "work"]);
    git(world.folder(), &["add", "."]);
    git(world.folder(), &["commit", "-qm", "work"]);
    let branch = totals(&world, &id, DiffScope::Branch).await;
    assert_eq!(branch.base.as_deref(), Some("main"));
    assert_eq!((branch.files, branch.additions), (2, 4));
    let same = GitTotals {
        thread_id: id.clone(),
        scope: DiffScope::Branch,
        base: Some("work".into()),
    };
    let none = world.call(same).await.unwrap();
    assert_eq!((none.files, none.base.as_deref()), (0, Some("work")));
    let head = git(world.folder(), &["rev-parse", "HEAD"]);
    let commit = totals(&world, &id, DiffScope::Commit { sha: head }).await;
    assert_eq!((commit.files, commit.additions), (2, 4));
    let missing = GitTotals {
        thread_id: id.clone(),
        scope: DiffScope::Commit {
            sha: "0".repeat(40),
        },
        base: None,
    };
    assert_eq!(refused(world.call(missing).await), ErrorCode::Invalid);
    let turn = GitTotals {
        thread_id: id,
        scope: DiffScope::Turn {
            turn_id: "nope".into(),
        },
        base: None,
    };
    assert_eq!(refused(world.call(turn).await), ErrorCode::NotFound);
}

#[tokio::test]
async fn a_device_that_watches_sees_only_what_the_thread_changed() {
    let world = World::new().await;
    let folder = world.folder();
    let commit = |name: &str| {
        put(folder, name, "secret\n");
        git(folder, &["add", "."]);
        git(folder, &["commit", "-qm", name]);
        git(folder, &["rev-parse", "HEAD"])
    };
    let old = commit("old.txt");
    git(folder, &["switch", "-qc", "other"]);
    let other = commit("other.txt");
    git(folder, &["switch", "-qc", "work", "main"]);
    let own = commit("own.txt");
    put(folder, "README.md", "# Stashed\n");
    git(folder, &["stash", "-q"]);
    let id = world.thread(PermissionMode::FullAccess, None).await.id;

    let watcher = device(Access::ReadOnly);
    let read = async |scope: DiffScope, base: Option<&str>| {
        let base = base.map(str::to_owned);
        let diff = GitDiffGet {
            thread_id: id.clone(),
            scope: scope.clone(),
            ignore_whitespace: false,
            base: base.clone(),
        };
        let totals = GitTotals {
            thread_id: id.clone(),
            scope,
            base,
        };
        world.call(diff.clone()).await.expect("others may");
        let diff = world.call_as(&watcher, diff).await;
        let totals = world.call_as(&watcher, totals).await;
        let totals = totals.map(|totals| totals.files);
        let files = diff.map(|diff| diff.files.len() as u32);
        assert_eq!(files, totals, "both say the same");
        files.map_err(|error| error.code)
    };
    let branch = DiffScope::Branch;
    let at = |sha: &str| DiffScope::Commit { sha: sha.into() };
    assert_eq!(read(DiffScope::Uncommitted, None).await, Ok(0));
    assert_eq!(read(branch.clone(), None).await, Ok(1));
    assert_eq!(read(branch.clone(), Some("main")).await, Ok(1));
    assert_eq!(read(at(&own), None).await, Ok(1));
    for base in ["HEAD~2", "other", &old, "refs/heads/main", "main~1"] {
        let seen = read(branch.clone(), Some(base)).await;
        assert_eq!(seen, Err(ErrorCode::Forbidden), "{base}");
    }
    let short = &own[..12];
    for sha in ["stash@{0}", "HEAD", "work", short, &old, &other] {
        let seen = read(at(sha), None).await;
        assert_eq!(seen, Err(ErrorCode::Forbidden), "{sha}");
    }
}

#[tokio::test]
async fn lines_between_hunks_come_from_the_file_and_stay_inside_the_folder() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    put(world.folder(), "long.txt", "one\ntwo\nthree\nfour\n");
    let lines = |path: &str, from: u32, to: u32| GitFileLines {
        thread_id: id.clone(),
        scope: DiffScope::Uncommitted,
        path: path.into(),
        from,
        to,
    };
    let middle = world.call(lines("long.txt", 2, 3)).await.unwrap();
    assert_eq!(
        (middle.from, middle.lines, middle.total),
        (2, vec!["two".into(), "three".into()], 4)
    );
    let past = world.call(lines("long.txt", 4, 99)).await.unwrap();
    assert_eq!(past.lines, ["four"]);
    for bad in [lines("long.txt", 0, 1), lines("long.txt", 3, 2)] {
        assert_eq!(refused(world.call(bad).await), ErrorCode::Invalid);
    }
    // A huge range is cut to the most one request returns, not refused.
    let all = world.call(lines("long.txt", 1, u32::MAX)).await.unwrap();
    assert_eq!(all.lines.len(), 4);
    for path in ["../outside.txt", "/etc/passwd", "missing.txt", ""] {
        assert_eq!(
            refused(world.call(lines(path, 1, 2)).await),
            ErrorCode::Invalid,
            "{path:?}"
        );
    }
    // Only a device that may read files gets to read them.
    for full in [
        full::<GitFileLines>(),
        full::<PrSearch>(),
        full::<FilesGrep>(),
        full::<SkillsList>(),
        full::<ProjectsScan>(),
        full::<SourceToolsGet>(),
        full::<EditorsList>(),
        full::<EditorOpen>(),
        full::<GitCancel>(),
        full::<AgentSetupGet>(),
        full::<AgentToolsGet>(),
        full::<AgentSetupRun>(),
    ] {
        assert!(full);
    }
    assert!(!full::<GitTotals>() && !full::<PrDetailGet>());
}

#[tokio::test]
async fn branches_come_in_pages_with_a_cursor_and_a_filter() {
    let world = World::new().await;
    for index in 0..5 {
        git(world.folder(), &["branch", &format!("topic-{index}")]);
    }
    git(world.folder(), &["branch", "other"]);
    let page = |query: &str, cursor: Option<String>, limit: u32| GitBranches {
        project_id: world.project.id.clone(),
        query: query.into(),
        cursor,
        limit,
    };
    let first = world.call(page("", None, 3)).await.unwrap();
    assert_eq!(first.total, 7);
    assert_eq!(first.branches.len(), 3);
    assert_eq!(first.branches[0].name, "main");
    assert!(first.branches[0].current && first.branches[0].default);
    let second = world
        .call(page("", first.next_cursor.clone(), 3))
        .await
        .unwrap();
    let third = world
        .call(page("", second.next_cursor.clone(), 3))
        .await
        .unwrap();
    assert_eq!(third.next_cursor, None);
    let mut names: Vec<_> = [first, second, third]
        .into_iter()
        .flat_map(|page| page.branches.into_iter().map(|branch| branch.name))
        .collect();
    assert_eq!(names.len(), 7, "no branch twice, none lost");
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 7);

    let topics = world.call(page("TOPIC", None, 0)).await.unwrap();
    assert_eq!((topics.total, topics.branches.len()), (5, 5));
    let none = world.call(page("zzz", None, 0)).await.unwrap();
    assert_eq!(
        (none.total, none.branches.len(), none.next_cursor),
        (0, 0, None)
    );
    let bad = world.call(page("", Some("x".into()), 3)).await;
    assert_eq!(refused(bad), ErrorCode::Invalid);
    let huge = world.call(page("", None, u32::MAX)).await.unwrap();
    assert_eq!(huge.branches.len(), 7, "a huge limit is cut, not refused");
    let past = world.call(page("", Some("9999".into()), 3)).await.unwrap();
    assert!(past.branches.is_empty() && past.next_cursor.is_none());
}

#[tokio::test]
async fn text_is_searched_in_files_git_lists_and_bad_patterns_are_explained() {
    let world = World::new().await;
    put(
        world.folder(),
        "src/a.rs",
        "fn needle() {}\nlet other = 1;\n",
    );
    put(world.folder(), "src/b.rs", "// Needle in a comment\n");
    put(world.folder(), ".gitignore", "ignored/\n");
    put(world.folder(), "ignored/c.rs", "needle\n");
    let grep = |query: &str, case: bool, word: bool, regex: bool, limit: u32| FilesGrep {
        project_id: world.project.id.clone(),
        thread_id: None,
        query: query.into(),
        case_sensitive: case,
        whole_word: word,
        regex,
        limit,
    };
    let found = world
        .call(grep("needle", false, false, false, 0))
        .await
        .unwrap();
    let paths: Vec<_> = found.matches.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(
        paths,
        ["src/a.rs", "src/b.rs"],
        "the ignored folder is not read"
    );
    assert!(!found.truncated);
    let exact = world
        .call(grep("needle", true, false, false, 0))
        .await
        .unwrap();
    assert_eq!(exact.matches.len(), 1);
    let limited = world
        .call(grep("needle", false, false, false, 1))
        .await
        .unwrap();
    assert!((limited.matches.len(), limited.truncated) == (1, true));
    let pattern = world
        .call(grep(r"\bn\w+dle\b", true, false, true, 0))
        .await
        .unwrap();
    assert_eq!(pattern.matches.len(), 1);
    let word = world
        .call(grep("need", false, true, false, 0))
        .await
        .unwrap();
    assert!(word.matches.is_empty());
    let empty = world.call(grep("", false, false, false, 0)).await.unwrap();
    assert!(empty.matches.is_empty());
    let broken = world.call(grep("(", false, false, true, 0)).await;
    assert_eq!(refused(broken), ErrorCode::Invalid);
    let long = "a".repeat(10_000);
    assert_eq!(
        refused(world.call(grep(&long, false, false, false, 0)).await),
        ErrorCode::Invalid
    );
    let thread = FilesGrep {
        thread_id: Some("nope".into()),
        ..grep("x", false, false, false, 0)
    };
    assert!(world.call(thread).await.is_err());
}

#[tokio::test]
async fn pull_requests_are_empty_without_a_remote_and_a_missing_thread_is_told() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    let detail = PrDetailGet {
        thread_id: id.clone(),
        number: None,
    };
    assert_eq!(world.call(detail).await.unwrap(), None);
    let numbered = PrDetailGet {
        thread_id: id,
        number: Some(7),
    };
    assert_eq!(world.call(numbered).await.unwrap(), None);
    let search = |query: &str| PrSearch {
        project_id: world.project.id.clone(),
        query: query.into(),
        limit: 10,
    };
    assert!(world.call(search("")).await.unwrap().is_empty());
    assert!(world.call(search("#12")).await.unwrap().is_empty());
    let gone = PrSearch {
        project_id: "nope".into(),
        query: String::new(),
        limit: 1,
    };
    assert_eq!(refused(world.call(gone).await), ErrorCode::NotFound);
    let missing = PrDetailGet {
        thread_id: "nope".into(),
        number: None,
    };
    assert_eq!(refused(world.call(missing).await), ErrorCode::NotFound);
}

#[tokio::test]
async fn a_device_that_only_watches_reads_the_pull_request_of_the_thread_alone() {
    let world = World::new().await;
    let thread = world.thread(PermissionMode::FullAccess, None).await;
    let ask = async |number| {
        let detail = PrDetailGet {
            thread_id: thread.id.clone(),
            number,
        };
        world.call_as(&device(Access::ReadOnly), detail).await
    };
    assert_eq!(refused(ask(Some(7)).await), ErrorCode::Forbidden);
    assert_eq!(ask(None).await.unwrap(), None);

    let pull_request = Some(PullRequest {
        number: 7,
        url: String::new(),
        title: String::new(),
        state: PrState::Open,
        checks: CheckState::None,
        base: "main".into(),
        head: "x".into(),
    });
    let thread = Thread {
        pull_request,
        ..thread.clone()
    };
    world.app.store.thread_save(&thread).await.unwrap();
    assert_eq!(ask(Some(7)).await.unwrap(), None);
    assert_eq!(refused(ask(Some(8)).await), ErrorCode::Forbidden);
}

#[tokio::test]
async fn nothing_runs_to_cancel_and_pushes_report_to_everyone() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    let target = GitTarget::Thread {
        thread_id: id.clone(),
    };
    let stop = GitCancel {
        target: target.clone(),
    };
    assert!(!world.call(stop).await.unwrap());
    let clone = GitCancel {
        target: GitTarget::Clone {
            url: "https://user:secret@host.test/r.git".into(),
        },
    };
    assert!(!world.call(clone).await.unwrap());

    // A push without a remote fails, and everyone hears it began and failed.
    let (_client, mut frames) = world.app.hub.connect();
    let refused_push = world
        .call(GitPush {
            thread_id: id.clone(),
        })
        .await;
    assert!(refused_push.is_err());
    let mut phases = Vec::new();
    while let Ok(frame) = frames.try_recv() {
        if let ServerFrame::GitProgress { progress } = frame {
            assert_eq!(progress.target, target);
            assert_eq!(progress.operation, GitOperation::Push);
            phases.push(progress.phase);
        }
    }
    assert_eq!(phases.first(), Some(&ProgressPhase::Running));
    assert_eq!(phases.last(), Some(&ProgressPhase::Failed));
    // The next one is not blocked by the failed one.
    assert!(world.call(GitPush { thread_id: id }).await.is_err());
}

#[tokio::test]
async fn editors_are_for_the_machine_of_the_server_only() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    // The test client is not marked local, as one behind a proxy or on the network is not.
    assert!(world.call(EditorsList {}).await.unwrap().is_empty());
    let open = EditorOpen {
        folder: FolderRef::Thread(id.clone()),
        editor: "vscode".into(),
        path: Some("README.md".into()),
        line: Some(1),
    };
    let message = world.call(open).await.unwrap_err().message;
    assert!(message.contains("own machine"), "{message}");

    let (client, _frames) = world.app.hub.connect();
    world.app.hub.mark_local(client);
    let full = device(Access::Full);
    let as_local = |call: EditorOpen| world.call_from(client, &full, call);
    let call = |editor: &str, path: Option<&str>| EditorOpen {
        folder: FolderRef::Thread(id.clone()),
        editor: editor.into(),
        path: path.map(Into::into),
        line: None,
    };
    for bad in ["rm", "../x", "", "vscode;ls"] {
        let error = as_local(call(bad, None)).await.unwrap_err();
        assert!(
            error.message.contains("not an editor"),
            "{bad}: {}",
            error.message
        );
    }
    // Paths are checked before anything starts, whatever editor is installed.
    let outside = as_local(call("vscode", Some("../../etc/passwd"))).await;
    assert!(outside.is_err());
    let gone = as_local(call("vscode", Some("missing.txt")))
        .await
        .unwrap_err();
    assert!(gone.message.contains("does not exist") || gone.message.contains("not found"));
    // A project has a folder before it has a thread.
    let of_project = |id: &str, path: &str| EditorOpen {
        folder: FolderRef::Project(id.into()),
        ..call("vscode", Some(path))
    };
    let own = world.project.id.as_str();
    let outside = as_local(of_project(own, "../../etc/passwd")).await;
    assert_eq!(
        refused(outside),
        refused(as_local(call("vscode", Some("../../etc/passwd"))).await)
    );
    let gone = as_local(of_project("gone", "README.md")).await;
    assert_eq!(refused(gone), ErrorCode::NotFound);
    world.app.hub.disconnect(client);
}

#[tokio::test]
async fn a_worktree_to_come_opens_neither_a_terminal_nor_an_editor() {
    let world = World::new().await;
    let mut thread = world.thread(PermissionMode::FullAccess, None).await;
    let open = |thread: &Thread| TerminalOpen {
        project_id: world.project.id.clone(),
        thread_id: Some(thread.id.clone()),
        cols: 80,
        rows: 24,
        command: None,
    };
    let made = world.call(open(&thread)).await.unwrap();
    assert_eq!(made.cwd, world.project.path);
    thread.workspace.kind = WorkspaceKind::Worktree;
    thread.workspace.branch = None;
    world.app.store.thread_save(&thread).await.unwrap();
    assert_eq!(
        refused(world.call(open(&thread)).await),
        ErrorCode::Conflict
    );
    let (client, _frames) = world.app.hub.connect();
    world.app.hub.mark_local(client);
    let editor = EditorOpen {
        folder: FolderRef::Thread(thread.id.clone()),
        editor: "vscode".into(),
        path: None,
        line: None,
    };
    let full = device(Access::Full);
    let editor = world.call_from(client, &full, editor).await;
    assert_eq!(refused(editor), ErrorCode::Conflict);
}

#[tokio::test]
async fn a_commit_keeps_the_folder_to_itself_until_its_end() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    let script = "#!/bin/sh\ntouch .git/begun\nwhile ! [ -e .git/go ]; do sleep 0.02; done\n";
    write_hook(world.folder(), "pre-commit", script);
    put(world.folder(), "new.txt", "new\n");
    let commit = GitCommit {
        thread_id: id.clone(),
        message: "work".into(),
        paths: None,
    };
    let free = async || {
        let engine = &world.app.engine;
        let folder = engine.folder_alone(&world.project.path, std::time::Duration::ZERO);
        folder.await.is_some()
    };
    assert!(free().await);
    let during = async {
        while !world.folder().join(".git/begun").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let held = !free().await;
        put(world.folder(), ".git/go", "");
        held
    };
    let (made, held) = tokio::join!(world.call(commit), during);
    made.unwrap();
    assert!(held, "no turn may start under a commit");
    assert!(free().await);
}

#[tokio::test]
async fn skills_and_scans_name_only_known_projects() {
    let world = World::new().await;
    let gone = SkillsList {
        project_id: "nope".into(),
        agent: None,
    };
    assert_eq!(refused(world.call(gone).await), ErrorCode::NotFound);
    let none = SkillsList {
        project_id: world.project.id.clone(),
        agent: Some("not-an-agent".into()),
    };
    assert!(world.call(none).await.unwrap().is_empty());
    let found = world.call(ProjectsScan {}).await.unwrap();
    assert!(
        found.iter().all(|repo| repo.path != world.project.path),
        "known projects are left out"
    );
    assert!(found.len() <= 200);
}

#[tokio::test]
async fn devices_tell_their_kind_and_whether_they_are_connected_now() {
    let world = World::new().await;
    let named = |id: &str, name: &str| Device {
        id: id.into(),
        name: name.into(),
        access: Access::Full,
        created_at: 1,
        last_seen_at: 2,
        current: false,
        client: ClientKind::Browser,
        approved_by: None,
    };
    for (id, name) in [
        ("d1", "Firefox on Linux"),
        ("d2", "Safari on iPhone"),
        ("d3", "Chrome on iPad"),
        ("d4", "Chrome on Android"),
    ] {
        world
            .app
            .store
            .device_add(&named(id, name), Credential::Token(id.into()))
            .await
            .unwrap();
    }
    let (client, _frames) = world.app.hub.connect();
    let _session = Auth::socket_opened(
        &world.app,
        &"d2".into(),
        client,
        Identity::Headers(Default::default()),
    );
    let status = world.call(DevicesStatus {}).await.unwrap();
    let seen: Vec<_> = status
        .iter()
        .map(|status| (status.id.as_str(), status.kind, status.connected))
        .collect();
    assert_eq!(seen.len(), 4);
    for expected in [
        ("d1", DeviceKind::Desktop, false),
        ("d2", DeviceKind::Mobile, true),
        ("d3", DeviceKind::Tablet, false),
        ("d4", DeviceKind::Mobile, false),
    ] {
        assert!(seen.contains(&expected), "{expected:?} in {seen:?}");
    }
    assert!(world.call(DevicesStatus {}).await.is_ok());
}

#[tokio::test]
async fn usage_comes_by_day_or_by_hour_with_the_length_of_each_limit() {
    let world = World::new().await;
    let hour = 3_600_000;
    let day = 24 * hour;
    // 2026-12-24 at 09:30 and 17:10 UTC, and the day before at 23:00.
    let nine = 1_798_104_600_000_i64;
    let start = nine - 9 * hour - 30 * 60_000;
    let usage = TokenUsage {
        input: 10,
        output: 5,
        cache_read: 0,
        cache_write: 0,
        cost_usd: None,
    };
    for at in [start - hour, nine, nine + 8 * hour] {
        world
            .app
            .store
            .usage_add(at, &"fake".into(), "model", &usage)
            .await
            .unwrap();
    }
    let ask = |since: Millis, offset: i32, bucket: UsageBucket| UsageGet {
        since,
        utc_offset_minutes: offset,
        bucket,
    };
    let days = world.call(ask(0, 0, UsageBucket::Day)).await.unwrap();
    let names: Vec<_> = days.rows.iter().map(|row| row.day.as_str()).collect();
    assert_eq!(names, ["2026-12-23", "2026-12-24"]);
    assert!(
        days.rows.iter().all(|row| row.unpriced),
        "no cost was reported"
    );

    let hours = world.call(ask(start, 0, UsageBucket::Hour)).await.unwrap();
    let names: Vec<_> = hours.rows.iter().map(|row| row.day.as_str()).collect();
    assert_eq!(names, ["2026-12-24T09", "2026-12-24T17"]);
    // Local hours: two hours east of UTC moves the buckets, not the moments.
    let east = world
        .call(ask(start, 120, UsageBucket::Hour))
        .await
        .unwrap();
    let names: Vec<_> = east.rows.iter().map(|row| row.day.as_str()).collect();
    assert_eq!(names, ["2026-12-24T11", "2026-12-24T19"]);
    // Only the 24 hours from `since`.
    let later = world
        .call(ask(start + day, 0, UsageBucket::Hour))
        .await
        .unwrap();
    assert!(later.rows.is_empty());
    let last = nine + 8 * hour;
    let at_last = world.call(ask(last, 0, UsageBucket::Hour)).await.unwrap();
    assert_eq!(at_last.rows.len(), 1, "a turn at `since` itself counts");
    let after = world
        .call(ask(last + 1, 0, UsageBucket::Hour))
        .await
        .unwrap();
    assert!(after.rows.is_empty(), "one moment after the last turn");
}

#[tokio::test]
async fn a_limit_window_is_as_long_as_its_label_says() {
    let world = World::new().await;
    let window = |label: &str| LimitWindow {
        agent: "claude".into(),
        label: label.into(),
        used: 0.5,
        resets_at: None,
        updated_at: 1,
        window_ms: None,
    };
    let limits = ["5 hours", "Week (opus)", "Extra usage"]
        .map(window)
        .to_vec();
    world.app.store.limits_save(limits).await.unwrap();
    let report = world
        .call(UsageGet {
            since: 0,
            utc_offset_minutes: 0,
            bucket: UsageBucket::Day,
        })
        .await
        .unwrap();
    let lengths: Vec<_> = report
        .limits
        .iter()
        .map(|limit| (limit.label.as_str(), limit.window_ms))
        .collect();
    assert!(
        lengths.contains(&("5 hours", Some(5 * 3_600_000))),
        "{lengths:?}"
    );
    assert!(lengths.contains(&("Week (opus)", Some(7 * 24 * 3_600_000))));
    assert!(lengths.contains(&("Extra usage", None)));
}

#[tokio::test]
async fn shortcuts_are_saved_as_rules_and_the_old_map_moves_into_them() {
    let world = World::new().await;
    let rule = |key: &str, command: &str, when: Option<&str>| Keybinding {
        key: key.into(),
        command: command.into(),
        when: when.map(Into::into),
    };
    // A map saved by an earlier version stays in force until something is saved.
    world
        .set(|settings| {
            settings
                .keybindings
                .insert("palette.open".into(), "mod+p".into());
        })
        .await;
    let seen = world.app.store.settings().await.unwrap();
    assert_eq!(seen.shortcuts(), [rule("mod+p", "palette.open", None)]);

    let mut sent = seen.for_client(Access::Full);
    assert!(sent.keybindings.is_empty());
    sent.keybinding_rules
        .push(rule("mod+j", "terminal.toggle", Some("!terminalFocus")));
    let saved = world.save(sent).await.unwrap();
    assert!(saved.keybindings.is_empty());
    let stored = world.app.store.settings().await.unwrap();
    assert!(
        stored.keybindings.is_empty(),
        "the old map is gone from the store"
    );
    assert_eq!(
        stored.shortcuts(),
        [
            rule("mod+p", "palette.open", None),
            rule("mod+j", "terminal.toggle", Some("!terminalFocus"))
        ]
    );

    // A removal, then nothing left: no shortcut comes back.
    let mut next = stored.clone();
    next.keybinding_rules = vec![
        rule("", "-palette.open", None),
        rule("", "-terminal.toggle", None),
    ];
    world.save(next).await.unwrap();
    let mut empty = world.app.store.settings().await.unwrap();
    assert!(empty.shortcuts().is_empty());
    empty.keybinding_rules.clear();
    world.save(empty).await.unwrap();
    assert!(
        world
            .app
            .store
            .settings()
            .await
            .unwrap()
            .shortcuts()
            .is_empty()
    );

    // A client that still sends the map is understood as well.
    let mut legacy = world.app.store.settings().await.unwrap();
    legacy
        .keybindings
        .insert("search.open".into(), "mod+k".into());
    world.save(legacy).await.unwrap();
    let stored = world.app.store.settings().await.unwrap();
    assert_eq!(stored.shortcuts(), [rule("mod+k", "search.open", None)]);
    assert!(stored.keybindings.is_empty());

    // Rules are checked like the map was.
    for bad in [
        rule("mod+k", "", None),
        rule("mod+k", "-", None),
        rule(&"k".repeat(500), "x", None),
        rule("mod+k", "x", Some(&"w".repeat(500))),
    ] {
        let mut settings = stored.clone();
        settings.keybinding_rules = vec![bad];
        assert_eq!(refused(world.save(settings).await), ErrorCode::Invalid);
    }
    let mut too_many = stored.clone();
    too_many.keybinding_rules = vec![rule("a", "b", None); 5000];
    assert_eq!(refused(world.save(too_many).await), ErrorCode::Invalid);
}

/// Every progress frame that is waiting, as `(target, phase, text)`.
fn progress_of(
    frames: &mut tokio::sync::mpsc::Receiver<ServerFrame>,
) -> Vec<(GitTarget, ProgressPhase, String)> {
    let mut seen = Vec::new();
    while let Ok(frame) = frames.try_recv() {
        if let ServerFrame::GitProgress { progress } = frame {
            let text = format!("{} {}", progress.label, progress.detail.unwrap_or_default());
            seen.push((progress.target, progress.phase, text));
        }
    }
    seen
}

#[tokio::test]
async fn a_clone_reports_under_its_address_and_never_with_its_password() {
    let world = World::new().await;
    let parent = tempfile::tempdir().unwrap();
    let parent_path = canonicalize(parent.path()).unwrap();
    let (_client, mut frames) = world.app.hub.connect();

    let local = world.folder().to_str().unwrap().to_owned();
    let call = |url: &str| ProjectClone {
        url: url.into(),
        parent: parent_path.to_str().unwrap().into(),
    };
    let refused = world.call(call(&local)).await.unwrap_err();
    let copy = parent_path.join(world.folder().file_name().unwrap());
    let untrusted = refused.untrusted.unwrap();
    assert_eq!(Path::new(&untrusted.path), copy);
    assert!(copy.join(".git").is_dir());
    let seen = progress_of(&mut frames);
    let target = GitTarget::Clone { url: local };
    assert!(seen.iter().all(|(found, _, _)| *found == target));
    assert_eq!(
        seen.first().map(|seen| seen.1),
        Some(ProgressPhase::Running)
    );
    assert_eq!(seen.last().map(|seen| seen.1), Some(ProgressPhase::Done));

    // Nothing listens there: it fails, and the password is nowhere in what everyone hears.
    let secret = "https://user:hunter2@127.0.0.1:1/some/repo.git";
    let failed = world.call(call(secret)).await.unwrap_err();
    assert!(!failed.message.contains("hunter2"), "{}", failed.message);
    let seen = progress_of(&mut frames);
    let announced = GitTarget::Clone {
        url: "https://127.0.0.1:1/some/repo.git".into(),
    };
    assert!(!seen.is_empty());
    for (found, _, text) in &seen {
        assert_eq!(*found, announced);
        assert!(
            !text.contains("hunter2") && !text.contains("user:"),
            "{text}"
        );
    }
    assert_eq!(seen.last().map(|seen| seen.1), Some(ProgressPhase::Failed));
    // The same address, with or without its password, finds nothing running.
    for url in [secret, "https://127.0.0.1:1/some/repo.git"] {
        let stop = GitCancel {
            target: GitTarget::Clone { url: url.into() },
        };
        assert!(!world.call(stop).await.unwrap());
    }
}

#[tokio::test]
async fn a_cancel_stops_a_push_that_hangs_and_everyone_hears_it() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    let remote = world.dir.path().join("origin.git");
    git(
        world.dir.path(),
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    git(
        world.folder(),
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    write_hook(world.folder(), "pre-push", "#!/bin/sh\nsleep 60\n");
    let (_client, mut frames) = world.app.hub.connect();

    let started = std::time::Instant::now();
    let push = world.call(GitPush {
        thread_id: id.clone(),
    });
    let stop = async {
        let target = GitTarget::Thread {
            thread_id: id.clone(),
        };
        // Cancelling before the push began finds nothing; asking again finds it.
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if world
                .call(GitCancel {
                    target: target.clone(),
                })
                .await
                .unwrap()
            {
                return;
            }
        }
    };
    let (pushed, ()) = tokio::join!(push, stop);
    let error = pushed.unwrap_err();
    assert_eq!(error.message, "Cancelled.");
    assert!(started.elapsed() < PATIENCE, "the hook was not waited for");
    let seen = progress_of(&mut frames);
    assert_eq!(
        seen.last().map(|seen| seen.1),
        Some(ProgressPhase::Cancelled)
    );
    // The thread can push again: nothing is left registered.
    fs::remove_file(world.folder().join(".git/hooks/pre-push")).unwrap();
    world.call(GitPush { thread_id: id }).await.unwrap();
}
