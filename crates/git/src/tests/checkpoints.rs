use super::*;

/// Every file, symlink and folder outside of `.git`, with content and executable bit.
fn disk(root: &Path) -> Vec<(PathBuf, String)> {
    fn walk(root: &Path, folder: &Path, seen: &mut Vec<(PathBuf, String)>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if folder == root && path.ends_with(".git") {
                continue;
            }
            let name = path.strip_prefix(root).unwrap().to_owned();
            let found = path.symlink_metadata().unwrap();
            let content = if found.is_dir() {
                walk(root, &path, seen);
                "folder".into()
            } else if found.is_symlink() {
                format!("link {:?}", fs::read_link(&path).unwrap())
            } else {
                format!("{} {:?}", executable(&path), fs::read(&path).unwrap())
            };
            seen.push((name, content));
        }
    }
    let mut seen = Vec::new();
    walk(root, root, &mut seen);
    seen.sort();
    seen
}

/// The least friendly name that the system takes.
const QUOTED: &str = if cfg!(windows) {
    "a 'quoted' name é"
} else {
    "a \"quoted\"\nname é"
};

async fn save(repo: &Repo, name: &str) {
    repo.checkpoint(&thread(), name).await.unwrap();
}

async fn restore(repo: &Repo, name: &str) {
    repo.restore(&thread(), name).await.unwrap();
}

/// Paths in a checkpoint.
fn holds(sandbox: &Sandbox, name: &str) -> Vec<String> {
    let list = sandbox.git([
        "-c",
        "core.quotePath=false",
        "ls-tree",
        "-r",
        "--name-only",
        &format!("refs/rustycrew/thread-1/{name}"),
    ]);
    list.lines().map(str::to_owned).collect()
}

#[tokio::test]
async fn restores_every_kind_of_change() {
    let sandbox = Sandbox::new();
    // Only Linux has file names that are not UTF-8.
    #[cfg(target_os = "linux")]
    let odd: &std::ffi::OsStr = std::os::unix::ffi::OsStrExt::from_bytes(b"not utf8 \xff");
    #[cfg(not(target_os = "linux"))]
    let odd = "not utf8 \u{ff}";
    sandbox.write(".gitignore", "ignored/\n");
    sandbox.write("ignored/keep", "1");
    sandbox.write("-rf", "dash");
    sandbox.write(QUOTED, "odd");
    sandbox.write(odd, "bytes");
    sandbox.write("run.sh", "#!/bin/sh\n");
    set_mode(&sandbox.path.join("run.sh"), 0o755);
    sandbox.write("binary", b"\0\xff\r\n\0");
    sandbox.write("empty", "");
    sandbox.write("deep/er/untracked", "u");
    sandbox.write("a.txt", "edited\n");
    symlink("a.txt", sandbox.path.join("link")).unwrap();
    // For git a Windows junction is a folder: `an_ignored_symlink_in_the_way…` has that case.
    if cfg!(unix) {
        symlink(OUTSIDE, sandbox.path.join("folder link")).unwrap();
    }
    symlink("nowhere", sandbox.path.join("dangling")).unwrap();
    sandbox.git(["add", "run.sh"]);
    let repo = sandbox.repo().await;
    let before = disk(&sandbox.path);
    let state = sandbox.state();
    save(&repo, "start").await;
    assert_eq!(sandbox.state(), state);

    sandbox.write("ignored/new", "2");
    sandbox.remove("-rf");
    sandbox.write(QUOTED, "changed");
    sandbox.write(odd, "changed");
    set_mode(&sandbox.path.join("run.sh"), 0o644);
    sandbox.write("binary", "text");
    sandbox.remove("empty");
    sandbox.write("empty/now/a folder", "x");
    sandbox.remove("deep");
    sandbox.write("deep", "now a file");
    sandbox.remove("link");
    sandbox.write("link", "now a file");
    if cfg!(unix) {
        sandbox.remove("folder link");
    }
    sandbox.write("folder link/passwd", "x");
    sandbox.write("created/by/agent", "x");
    sandbox.remove("dir");
    if cfg!(unix) {
        symlink(OUTSIDE, sandbox.path.join("dir")).unwrap();
    }
    restore(&repo, "start").await;

    let mut expected = before;
    expected.push(("ignored/new".into(), "false [50]".into()));
    expected.sort();
    assert_eq!(disk(&sandbox.path), expected);
    assert_eq!(sandbox.state(), state);
}

#[tokio::test]
async fn line_breaks_come_back_as_they_were() {
    let sandbox = Sandbox::new();
    sandbox.git(["config", "core.autocrlf", "true"]);
    sandbox.write(".gitattributes", "*.txt text\n*.sh text eol=lf\n");
    let files: [(&str, &[u8]); 4] = [
        ("windows.txt", b"a\r\nb\r\n"),
        ("unix.txt", b"a\nb\n"),
        ("mixed.txt", b"a\r\nb\nc"),
        ("run.sh", b"a\r\nb\r\n"),
    ];
    for (name, content) in files {
        sandbox.write(name, content);
    }
    sandbox.commit_all("files");
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    for (name, _) in files {
        sandbox.write(name, "edited\r\n");
    }
    restore(&repo, "start").await;
    for (name, content) in files {
        assert_eq!(
            fs::read(sandbox.path.join(name)).unwrap(),
            content,
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_restore_can_be_undone() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    sandbox.write("a.txt", "work\n");
    sandbox.write("new/file", "work\n");
    sandbox.remove("dir");
    let after = disk(&sandbox.path);
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("a.txt"), "one\ntwo\nthree\n");
    assert!(!sandbox.has("new") && sandbox.has("dir/b.txt"));

    let safety = sandbox.git([
        "for-each-ref",
        "--format=%(refname:lstrip=3)",
        "refs/rustycrew/thread-1/before-restore-*",
    ]);
    restore(&repo, &safety).await;
    assert_eq!(disk(&sandbox.path), after);
}

#[tokio::test]
async fn works_before_the_first_commit() {
    let sandbox = Sandbox::unborn();
    let repo = sandbox.repo().await;
    save(&repo, "nothing").await;
    sandbox.write("x/new", "1");
    save(&repo, "one").await;
    let state = sandbox.state();
    assert_eq!(state.0, None);
    restore(&repo, "nothing").await;
    assert!(!sandbox.has("x"));
    restore(&repo, "one").await;
    assert_eq!(sandbox.read("x/new"), "1");
    assert_eq!(sandbox.state(), state);
}

#[tokio::test]
async fn runs_no_hook_signs_nothing_and_leaves_no_reflog() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    sandbox.git(["config", "commit.gpgSign", "true"]);
    sandbox.git(["config", "gpg.program", "false"]);
    sandbox.git(["config", "core.logAllRefUpdates", "always"]);
    sandbox.git(["config", "gc.auto", "1"]);
    sandbox.git([
        "config",
        "hook.mine.command",
        &format!("touch '{}'", sandbox.outside("trap").display()),
    ]);
    sandbox.git([
        "config",
        "--add",
        "hook.mine.event",
        "reference-transaction",
    ]);
    sandbox.git(["config", "--add", "hook.mine.event", "post-index-change"]);
    sandbox.trap_hooks();
    sandbox.write("a.txt", "2\n");
    sandbox.write("new", "2\n");
    save(&repo, "next").await;
    restore(&repo, "start").await;
    repo.drop_checkpoints(&thread()).await.unwrap();
    assert!(!sandbox.trapped());
    assert!(!sandbox.path.join(".git/logs/refs/rustycrew").exists());
    // A garbage collection would have packed the loose objects.
    assert!(!sandbox.git(["count-objects"]).starts_with("0 "));
}

#[tokio::test]
async fn names_are_free_text_and_threads_do_not_mix() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let other = ThreadId::new("thread-10");
    for name in ["before turn 1", "..", "x.lock", "a/b", "é", "a"] {
        assert!(!repo.has_checkpoint(&thread(), name).await.unwrap());
        save(&repo, name).await;
        assert!(repo.has_checkpoint(&thread(), name).await.unwrap());
        assert!(!repo.has_checkpoint(&other, name).await.unwrap());
    }
    repo.checkpoint(&other, "a").await.unwrap();
    repo.drop_checkpoints(&thread()).await.unwrap();
    repo.drop_checkpoints(&thread()).await.unwrap();
    assert!(!repo.has_checkpoint(&thread(), "a").await.unwrap());
    assert!(repo.has_checkpoint(&other, "a").await.unwrap());

    refused(repo.checkpoint(&thread(), "").await);
    refused(repo.checkpoint(&thread(), &"x".repeat(241)).await);
    save(&repo, &"x".repeat(240)).await;
    refused(repo.restore(&thread(), "a").await);
}

#[tokio::test]
async fn a_revealed_ignored_file_is_not_deleted() {
    let sandbox = Sandbox::new();
    sandbox.write(".gitignore", ".env\n/dir/cache/\n");
    sandbox.write("dir/.gitignore", "local\n");
    sandbox.commit_all("ignore");
    sandbox.write(".env", "secret");
    sandbox.write("dir/local", "mine");
    sandbox.write("dir/cache/x", "mine");
    let repo = sandbox.repo().await;
    let inner = open(&sandbox.path.join("dir")).await;
    save(&repo, "start").await;
    inner.checkpoint(&thread(), "inner").await.unwrap();

    sandbox.write(".gitignore", "");
    sandbox.remove("dir/.gitignore");
    sandbox.write("new", "agent");
    restore(&repo, "start").await;
    assert_eq!(sandbox.read(".env"), "secret");
    assert_eq!(sandbox.read("dir/local"), "mine");
    assert_eq!(sandbox.read("dir/cache/x"), "mine");
    assert!(!sandbox.has("new"));
    assert_eq!(sandbox.read("dir/.gitignore"), "local\n");

    // From a subfolder, whose rules above still apply.
    sandbox.remove("dir/.gitignore");
    sandbox.write("dir/new", "agent");
    inner.restore(&thread(), "inner").await.unwrap();
    assert!(sandbox.has("dir/local") && sandbox.has("dir/cache/x") && !sandbox.has("dir/new"));
}

#[tokio::test]
async fn an_ignored_file_is_backed_up_before_it_is_replaced() {
    let sandbox = Sandbox::new();
    sandbox.write("app.log", "old");
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    sandbox.write(".gitignore", "*.log\nlinked\n");
    sandbox.write("app.log", "precious");
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("app.log"), "old");
    let safety = sandbox.git([
        "for-each-ref",
        "--format=%(refname)",
        "refs/rustycrew/thread-1/before-restore-*",
    ]);
    assert_eq!(
        sandbox.git(["show", &format!("{safety}:app.log")]),
        "precious"
    );
}

#[tokio::test]
async fn an_ignored_symlink_in_the_way_is_not_followed() {
    let sandbox = Sandbox::new();
    let outside = sandbox.outside("precious");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("b.txt"), "precious").unwrap();
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    sandbox.remove("dir");
    symlink(&outside, sandbox.path.join("dir")).unwrap();
    sandbox.write(".git/info/exclude", "dir\n");
    if cfg!(windows) {
        // Git takes a junction for a folder and cannot keep it: it is left to the user.
        let message = refused(repo.restore(&thread(), "start").await);
        assert!(message.contains("`dir` stands where"), "{message}");
        assert!(sandbox.path.join("dir").is_symlink());
        sandbox.remove("dir");
    }
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("dir/b.txt"), "b\n");
    assert!(!sandbox.path.join("dir").is_symlink());
    assert_eq!(
        fs::read_to_string(outside.join("b.txt")).unwrap(),
        "precious"
    );
}

#[tokio::test]
async fn refuses_to_replace_a_folder_with_ignored_files() {
    let sandbox = Sandbox::new();
    sandbox.write(".git/info/exclude", "*.secret\n");
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    sandbox.remove("a.txt");
    sandbox.write("a.txt/x", "1");
    sandbox.write("a.txt/y.secret", "2");
    sandbox.write("dir/b.txt", "edited");
    let before = disk(&sandbox.path);
    let message = refused(repo.restore(&thread(), "start").await);
    assert!(message.contains("a.txt/y.secret"), "{message}");
    assert_eq!(disk(&sandbox.path), before);
}

#[tokio::test]
async fn nested_repositories_are_left_alone() {
    let sandbox = Sandbox::new();
    git(&sandbox.path, ["init", "-q", "before"]);
    sandbox.write("before/x", "1");
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    assert_eq!(holds(&sandbox, "start"), ["a.txt", "dir/b.txt"]);
    sandbox.write("before/x", "2");
    git(&sandbox.path, ["init", "-q", "after"]);
    sandbox.write("after/y", "3");
    identify(&sandbox.path.join("after"));
    git(&sandbox.path.join("after"), ["add", "-A"]);
    git(&sandbox.path.join("after"), ["commit", "-qm", "x"]);
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("before/x"), "2");
    assert_eq!(sandbox.read("after/y"), "3");

    // A folder that has become a repository of its own is not written into.
    sandbox.remove("dir");
    git(&sandbox.path, ["init", "-q", "dir"]);
    let message = refused(repo.restore(&thread(), "start").await);
    assert!(
        message.contains("`dir` is now a git repository"),
        "{message}"
    );
}

#[tokio::test]
async fn submodules_are_left_alone() {
    let library = Sandbox::new();
    let sandbox = Sandbox::new();
    sandbox.git([
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "--quiet",
        "add",
        library.path.to_str().unwrap(),
        "lib",
    ]);
    sandbox.commit_all("submodule");
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    sandbox.write("lib/a.txt", "inside\n");
    sandbox.write("lib/new", "inside\n");
    sandbox.write("a.txt", "x\n");
    assert_eq!(repo.status().await.unwrap().files.len(), 1);
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("lib/a.txt"), "inside\n");
    assert!(sandbox.has("lib/new"));
    assert!(repo.status().await.unwrap().files.is_empty());
    assert!(!repo.files().await.unwrap().contains(&"lib".to_owned()));

    // A new commit inside does show, and can be committed but not discarded.
    identify(&sandbox.path.join("lib"));
    git(&sandbox.path.join("lib"), ["commit", "-qam", "inside"]);
    let status = repo.status().await.unwrap();
    assert_eq!(status.files[0].path, "lib");
    let message = refused(repo.discard(&["lib".into()]).await);
    assert!(message.contains("submodule"), "{message}");
    repo.commit("bump", None).await.unwrap();
    assert!(repo.status().await.unwrap().files.is_empty());
}

#[tokio::test]
async fn large_untracked_files_are_skipped_and_survive() {
    let sandbox = Sandbox::new();
    let size = |name: &str, bytes: u64| {
        let file = fs::File::create(sandbox.path.join(name)).unwrap();
        file.set_len(bytes).unwrap();
    };
    size("just over", crate::checkpoint::LARGEST_COPY + 1);
    size("just under", crate::checkpoint::LARGEST_COPY);
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    assert_eq!(
        holds(&sandbox, "start"),
        ["a.txt", "dir/b.txt", "just under"]
    );

    // Now small enough to be in the safety checkpoint, but it was there at the start.
    size("just over", 3);
    // Grown since: replaced, so it has to be backed up whatever its size.
    size("just under", crate::checkpoint::LARGEST_COPY + 1);
    size("new", crate::checkpoint::LARGEST_COPY + 1);
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("just over").len(), 3);
    assert_eq!(
        sandbox.path.join("just under").metadata().unwrap().len(),
        crate::checkpoint::LARGEST_COPY
    );
    assert!(sandbox.has("new"), "it could not be backed up");
}

/// The limit is for files git does not follow: the others are in the repository anyway.
#[tokio::test]
async fn large_tracked_files_still_come_back() {
    let sandbox = Sandbox::new();
    let large = "x".repeat(usize::try_from(crate::checkpoint::LARGEST_COPY).unwrap() + 1);
    sandbox.write("large", &large);
    sandbox.commit_all("large");
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    assert!(holds(&sandbox, "start").contains(&"large".to_owned()));
    sandbox.remove("large");
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("large"), large);
}

/// Checkpoints of older versions hold untracked files of up to 50 MB.
#[tokio::test]
async fn a_large_file_of_an_older_checkpoint_comes_back() {
    let sandbox = Sandbox::new();
    let large = "x".repeat(usize::try_from(crate::checkpoint::LARGEST_COPY).unwrap() + 1);
    sandbox.write("render", &large);
    let repo = sandbox.repo().await;
    let reference = crate::checkpoint::reference(&thread(), "old").unwrap();
    let every_size = [b"render".to_vec()].into();
    repo.save(&reference, &every_size).await.unwrap();
    // Left out of the ones made since, which must not make a restore delete it.
    save(&repo, "new").await;
    assert_eq!(holds(&sandbox, "new"), ["a.txt", "dir/b.txt"]);
    restore(&repo, "new").await;
    assert_eq!(sandbox.read("render"), large);
    sandbox.write("render", "damaged");
    restore(&repo, "old").await;
    assert_eq!(sandbox.read("render"), large);
}

#[tokio::test]
async fn flags_and_conflicts_in_the_index_hide_nothing() {
    let sandbox = Sandbox::new();
    sandbox.git(["update-index", "--assume-unchanged", "a.txt"]);
    sandbox.git(["update-index", "--skip-worktree", "dir/b.txt"]);
    sandbox.write("a.txt", "local a\n");
    sandbox.write("dir/b.txt", "local b\n");
    sandbox.write("intent", "to add\n");
    sandbox.git(["add", "-N", "intent"]);
    let repo = sandbox.repo().await;
    let state = sandbox.state();
    save(&repo, "start").await;
    for file in ["a.txt", "dir/b.txt", "intent"] {
        sandbox.write(file, "agent\n");
    }
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("a.txt"), "local a\n");
    assert_eq!(sandbox.read("dir/b.txt"), "local b\n");
    assert_eq!(sandbox.read("intent"), "to add\n");
    assert_eq!(sandbox.state(), state);
}

#[tokio::test]
async fn a_merge_in_progress_survives() {
    let sandbox = Sandbox::new();
    sandbox.git(["switch", "-qc", "other"]);
    sandbox.write("a.txt", "theirs\n");
    sandbox.commit_all("theirs");
    sandbox.git(["switch", "-q", "main"]);
    sandbox.write("a.txt", "ours\n");
    sandbox.commit_all("ours");
    assert!(!try_git(&sandbox.path, ["merge", "other"]).0);
    let conflict = sandbox.read("a.txt");
    assert!(conflict.contains("<<<<<<<"));
    let repo = sandbox.repo().await;
    let state = sandbox.state();
    save(&repo, "start").await;
    sandbox.write("a.txt", "resolved\n");
    sandbox.write("new", "x");
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("a.txt"), conflict);
    assert!(sandbox.path.join(".git/MERGE_HEAD").exists());
    assert_eq!(sandbox.state(), state);
}

#[tokio::test]
async fn a_detached_linked_worktree_works() {
    let sandbox = Sandbox::new();
    let path = sandbox.outside("linked");
    sandbox.git(["worktree", "add", "-q", "--detach", path.to_str().unwrap()]);
    let repo = open(&path).await;
    save(&repo, "start").await;
    fs::write(path.join("a.txt"), "x").unwrap();
    fs::write(path.join("new"), "x").unwrap();
    restore(&repo, "start").await;
    assert_eq!(
        fs::read_to_string(path.join("a.txt")).unwrap(),
        "one\ntwo\nthree\n"
    );
    assert!(!path.join("new").exists());
    // References are shared with the main folder, files are not.
    assert!(
        sandbox
            .repo()
            .await
            .has_checkpoint(&thread(), "start")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn sparse_files_stay_absent() {
    let sandbox = Sandbox::new();
    sandbox.write("big/x", "x\n");
    sandbox.commit_all("big");
    sandbox.git(["sparse-checkout", "set", "--sparse-index", "dir"]);
    assert!(!sandbox.has("big"));
    let repo = sandbox.repo().await;
    let state = sandbox.state();
    save(&repo, "start").await;
    sandbox.write("dir/b.txt", "x\n");
    sandbox.write("outside/new", "x\n");
    save(&repo, "end").await;
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("dir/b.txt"), "b\n");
    assert!(!sandbox.has("big") && !sandbox.has("outside"));
    restore(&repo, "end").await;
    assert_eq!(sandbox.read("outside/new"), "x\n");
    assert_eq!(sandbox.state(), state);
}

#[tokio::test]
async fn line_endings_come_back_byte_for_byte() {
    for setting in ["true", "input", "false"] {
        for attributes in ["", "* text=auto\n", "* text eol=crlf\n"] {
            let sandbox = Sandbox::new();
            sandbox.git(["config", "core.autocrlf", setting]);
            sandbox.git(["config", "core.safecrlf", "true"]);
            sandbox.write(".gitattributes", attributes);
            sandbox.write("a.txt", "one\r\ntwo\r\n");
            sandbox.write("mixed", "one\r\ntwo\n");
            sandbox.write("lf", "one\ntwo\n");
            let repo = sandbox.repo().await;
            let before = disk(&sandbox.path);
            save(&repo, "start").await;
            sandbox.write("a.txt", "one\ntwo\n");
            sandbox.write("mixed", "x");
            sandbox.write("lf", "x\r\n");
            restore(&repo, "start").await;
            assert_eq!(disk(&sandbox.path), before, "{setting} {attributes:?}");
        }
    }
}

#[tokio::test]
async fn filters_apply_and_a_broken_one_loses_nothing() {
    let sandbox = Sandbox::new();
    sandbox.write(".gitattributes", "*.up filter=up\n");
    sandbox.git(["config", "filter.up.clean", "tr A-Z a-z"]);
    sandbox.git(["config", "filter.up.smudge", "tr a-z A-Z"]);
    sandbox.git(["config", "filter.up.required", "true"]);
    sandbox.write("x.up", "HELLO");
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    assert_eq!(
        sandbox.git(["show", "refs/rustycrew/thread-1/start:x.up"]),
        "hello"
    );
    sandbox.write("x.up", "BYE");
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("x.up"), "HELLO");

    sandbox.git(["config", "filter.up.clean", "no-such-program"]);
    sandbox.git(["config", "filter.up.smudge", "no-such-program"]);
    sandbox.write("x.up", "MiXeD");
    save(&repo, "broken").await;
    sandbox.write("x.up", "other");
    restore(&repo, "broken").await;
    assert_eq!(sandbox.read("x.up"), "MiXeD");
}

#[tokio::test]
async fn a_subfolder_project_never_touches_the_rest() {
    let sandbox = Sandbox::new();
    let repo = open(&sandbox.path.join("dir")).await;
    save(&repo, "start").await;
    assert_eq!(holds(&sandbox, "start"), ["dir/b.txt"]);
    sandbox.write("a.txt", "outside\n");
    sandbox.write("outside", "x");
    sandbox.write("dir/b.txt", "inside\n");
    sandbox.write("dir/new", "x");
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("a.txt"), "outside\n");
    assert!(sandbox.has("outside") && !sandbox.has("dir/new"));
    assert_eq!(sandbox.read("dir/b.txt"), "b\n");

    // The folder itself stays, even empty.
    let empty = sandbox.path.join("empty");
    fs::create_dir(&empty).unwrap();
    let repo = open(&empty).await;
    save(&repo, "empty").await;
    sandbox.write("empty/x/y", "x");
    restore(&repo, "empty").await;
    assert_eq!(fs::read_dir(&empty).unwrap().count(), 0);
}

#[tokio::test]
async fn checkpoints_at_the_same_time() {
    let sandbox = Sandbox::new();
    for n in 0..50 {
        sandbox.write(format!("f{n}"), format!("{n}"));
    }
    let repo = sandbox.repo().await;
    let (same, other) = (ThreadId::new("x"), ThreadId::new("y"));
    let results = tokio::join!(
        repo.checkpoint(&same, "a"),
        repo.checkpoint(&same, "a"),
        repo.checkpoint(&same, "b"),
        repo.checkpoint(&other, "a"),
        repo.checkpoint(&other, "b"),
    );
    for result in [results.0, results.1, results.2, results.3, results.4] {
        result.unwrap();
    }
    let trees: std::collections::BTreeSet<_> = ["x/a", "x/b", "y/a", "y/b"]
        .iter()
        .map(|name| sandbox.git(["rev-parse", &format!("refs/rustycrew/{name}^{{tree}}")]))
        .collect();
    assert_eq!(trees.len(), 1);
    let leftovers: Vec<_> = fs::read_dir(sandbox.path.join(".git"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("rustycrew-tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// The index kept between checkpoints only knows size and time. A change right after a
/// checkpoint, of the same size, within the same tick of the clock, must still be seen.
#[tokio::test]
async fn a_change_in_the_same_instant_is_seen() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    for n in 0..8 {
        sandbox.write("same size", format!("{n}"));
        save(&repo, "now").await;
        let saved = sandbox.git(["show", "refs/rustycrew/thread-1/now:same size"]);
        assert_eq!(saved, n.to_string());
    }
}

#[tokio::test]
async fn a_damaged_cache_or_unreadable_file_is_not_fatal() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    let cache = fs::read_dir(sandbox.path.join(".git"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.to_string_lossy().contains("rustycrew-index-"))
        .unwrap();
    fs::write(cache, "garbage").unwrap();
    sandbox.write("locked", "x");
    set_mode(&sandbox.path.join("locked"), 0);
    #[cfg(windows)]
    let _held = hold(&sandbox.path.join("locked"));
    save(&repo, "next").await;
    assert_eq!(holds(&sandbox, "next"), ["a.txt", "dir/b.txt"]);
    // Never backed up, so never deleted.
    restore(&repo, "start").await;
    assert!(sandbox.has("locked"));
}

// Windows files take the rights of their folder, which git leaves alone.
#[cfg(unix)]
#[tokio::test]
async fn private_files_stay_private() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = Sandbox::new();
    let file = sandbox.path.join("key");
    sandbox.write("key", "1");
    set_mode(&file, 0o600);
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    sandbox.write("key", "2");
    restore(&repo, "start").await;
    assert_eq!(sandbox.read("key"), "1");
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
}

#[tokio::test]
async fn a_restore_goes_on_when_the_caller_leaves() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    save(&repo, "start").await;
    sandbox.write("a.txt", "x");
    let lock = crate::checkpoint::tree_lock(&sandbox.path);
    let busy = lock.write().await;
    let id = thread();
    tokio::select! {
        _ = repo.restore(&id, "start") => panic!("it had to wait"),
        // The restore holds the lock too once it waits for it.
        () = async {
            while std::sync::Arc::strong_count(&lock) == 1 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        } => {}
    }
    assert_eq!(sandbox.read("a.txt"), "x");
    drop(busy);
    drop(lock.write().await);
    assert_eq!(sandbox.read("a.txt"), "one\ntwo\nthree\n");
}

/// Many states built from few names, so that files, folders and symlinks keep replacing
/// each other. The sequence is fixed: a failure always comes back.
#[tokio::test]
async fn any_state_comes_back_from_any_other() {
    const NAMES: [&str; 7] = ["a", "a/b", "a/b/c", "a/d", "e", "e/f", "x.log"];
    let mut seed = 7_u32;
    let mut pick = |count: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) as usize % count
    };
    let sandbox = Sandbox::new();
    sandbox.write(".gitignore", "*.log\n");
    sandbox.commit_all("ignore");
    let repo = sandbox.repo().await;
    let clear = |path: &Path| {
        let mut current = PathBuf::new();
        for part in path {
            current.push(part);
            let full = sandbox.path.join(&current);
            let Ok(found) = full.symlink_metadata() else {
                break;
            };
            if current == path || !found.is_dir() {
                sandbox.remove(&current);
            }
        }
    };
    let mut change = || {
        for _ in 0..4 {
            let name = Path::new(NAMES[pick(NAMES.len())]);
            clear(name);
            match pick(5) {
                0 => {}
                1 => {
                    fs::create_dir_all(sandbox.path.join(name).parent().unwrap()).unwrap();
                    symlink("dir", sandbox.path.join(name)).unwrap();
                }
                kind => {
                    sandbox.write(name, format!("{}", pick(3)));
                    set_mode(&sandbox.path.join(name), [0o644, 0o755][kind % 2]);
                }
            }
            if pick(3) == 0 {
                try_git(&sandbox.path, ["add", "-A"]);
            }
        }
    };
    // Empty folders do not exist for git, and ignored files are not restored.
    let visible = || {
        let mut seen = disk(&sandbox.path);
        seen.retain(|(path, content)| content != "folder" && !path.ends_with("x.log"));
        seen
    };
    for round in 0..15 {
        change();
        let wanted = visible();
        save(&repo, "wanted").await;
        change();
        let (other, state) = (disk(&sandbox.path), sandbox.state());
        restore(&repo, "wanted").await;
        assert_eq!(visible(), wanted, "round {round}");
        assert_eq!(sandbox.state(), state, "round {round}");
        let log = |seen: &[(PathBuf, String)]| {
            seen.iter()
                .find(|(path, _)| path.ends_with("x.log"))
                .cloned()
        };
        assert_eq!(log(&disk(&sandbox.path)), log(&other), "round {round}");
    }
}
