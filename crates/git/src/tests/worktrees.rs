use super::*;
use std::sync::Arc;

#[tokio::test]
async fn adds_and_removes_but_keeps_the_branch() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let path = sandbox.outside("trees").join("proj").join("feat x");
    let tree = repo.worktree_add(&path, "feat/x", "main").await.unwrap();
    assert_eq!(tree.root(), path);
    assert_eq!(
        tree.current_branch().await.unwrap().as_deref(),
        Some("feat/x")
    );
    let branches = repo.branches().await.unwrap();
    let branch = branches.iter().find(|b| b.name == "feat/x").unwrap();
    assert_eq!(branch.checked_out_at.as_deref(), path.to_str());

    // Itself, from inside.
    tree.worktree_remove(&path, false).await.unwrap();
    assert!(!path.exists());
    assert!(
        repo.branches()
            .await
            .unwrap()
            .iter()
            .any(|b| b.name == "feat/x")
    );
}

#[tokio::test]
async fn refuses_bad_requests() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let path = sandbox.outside("w");
    assert!(refused(repo.worktree_add(&path, "main", "main").await).contains("already exists"));
    assert!(refused(repo.worktree_add(&path, "x", "nope").await).contains("does not exist"));
    assert!(refused(repo.worktree_add(&path, "-x", "main").await).contains("not a valid"));
    fs::create_dir(&path).unwrap();
    fs::write(path.join("mine"), "x").unwrap();
    assert!(repo.worktree_add(&path, "x", "main").await.is_err());
    assert!(path.join("mine").exists());
    // The branch made for the failed worktree does not stay.
    assert_eq!(repo.branches().await.unwrap().len(), 1);

    assert!(refused(repo.worktree_remove(&path, true).await).contains("not a worktree"));
    assert!(refused(repo.worktree_remove(&sandbox.path, true).await).contains("main folder"));
    assert!(
        refused(repo.worktree_remove(&sandbox.path.join("dir"), true).await)
            .contains("not a worktree")
    );
    assert!(sandbox.has("a.txt"));

    let unborn = Sandbox::unborn();
    let message = refused(unborn.repo().await.worktree_add(&path, "x", "main").await);
    assert!(message.contains("no commit yet"), "{message}");
}

#[tokio::test]
async fn removal_protects_work() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let path = sandbox.outside("w");
    let add = async |branch: &str| {
        repo.worktree_add(&path, branch, "main").await.unwrap();
    };
    add("one").await;
    fs::write(path.join("new"), "x").unwrap();
    let message = refused(repo.worktree_remove(&path, false).await);
    assert!(message.contains("in 1 file."), "{message}");
    assert!(path.join("new").exists());
    assert!(
        refused(repo.worktree_remove(&path.join("dir"), true).await).contains("not a worktree")
    );
    repo.worktree_remove(&path, true).await.unwrap();
    assert!(!path.exists());

    // A repository created inside does not show in the status, and is protected too.
    add("two").await;
    git(&path, ["init", "-q", "nested"]);
    assert!(refused(repo.worktree_remove(&path, false).await).contains("uncommitted"));
    fs::remove_dir_all(path.join("nested")).unwrap();

    git(&path, ["checkout", "-q", "--detach"]);
    git(&path, ["commit", "-q", "--allow-empty", "-m", "lost"]);
    for force in [false, true] {
        assert!(refused(repo.worktree_remove(&path, force).await).contains("on no branch"));
    }
    assert!(path.join("a.txt").exists());
    // The commit is known even when its folder is gone.
    fs::rename(&path, sandbox.outside("moved")).unwrap();
    assert!(refused(repo.worktree_remove(&path, true).await).contains("on no branch"));
    fs::rename(sandbox.outside("moved"), &path).unwrap();
    git(&path, ["branch", "saved"]);
    git(&sandbox.path, ["worktree", "lock", path.to_str().unwrap()]);
    assert!(refused(repo.worktree_remove(&path, true).await).contains("locked"));
    git(
        &sandbox.path,
        ["worktree", "unlock", path.to_str().unwrap()],
    );
    repo.worktree_remove(&path, false).await.unwrap();

    // The user already deleted the folder.
    add("three").await;
    fs::remove_dir_all(&path).unwrap();
    repo.worktree_remove(&path, false).await.unwrap();
    assert_eq!(sandbox.git(["worktree", "list"]).lines().count(), 1);
}

#[tokio::test]
async fn commits_of_a_stopped_rebase_are_protected() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let path = sandbox.outside("w");
    repo.worktree_add(&path, "x", "main").await.unwrap();
    let commit = |dir: &Path, file: &str, text: &str| {
        fs::write(dir.join(file), text).unwrap();
        git(dir, ["add", "-A"]);
        git(dir, ["commit", "-qm", file]);
    };
    commit(&path, "first", "x");
    commit(&path, "a.txt", "x");
    commit(&sandbox.path, "a.txt", "y");
    assert!(!try_git(&path, ["rebase", "-q", "main"]).0, "stops");
    assert!(refused(repo.worktree_remove(&path, true).await).contains("on no branch"));
    // Without a commit of its own, there is nothing to lose but uncommitted changes.
    git(&path, ["rebase", "--abort"]);
    git(&path, ["checkout", "-q", "--detach", "main"]);
    fs::write(path.join("a.txt"), "z").unwrap();
    repo.worktree_remove(&path, true).await.unwrap();
    assert!(!path.exists());
}

/// What Windows does not remove, it does not touch either.
#[cfg(windows)]
#[tokio::test]
async fn a_worktree_in_use_is_kept_whole() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let path = sandbox.outside("w");
    repo.worktree_add(&path, "x", "main").await.unwrap();
    let held = hold(&path.join("dir/b.txt"));
    let message = refused(repo.worktree_remove(&path, true).await);
    assert!(message.contains("still works in"), "{message}");
    assert!(path.join("a.txt").exists() && path.join("dir/b.txt").exists());
    assert_eq!(sandbox.git(["worktree", "list"]).lines().count(), 2);
    let free = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        drop(held);
    };
    let (removed, ()) = tokio::join!(repo.worktree_remove(&path, true), free);
    removed.unwrap();
    assert!(!path.exists());
}

/// A folder that cannot be written to stands for a program that still fills it: git gives up
/// halfway and has forgotten the worktree by then. Windows has no such folders.
#[cfg(unix)]
#[tokio::test]
async fn a_removal_git_does_not_finish_is_finished() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let left = |name: &str| -> Vec<PathBuf> {
        let entries = fs::read_dir(sandbox.dir.path()).unwrap();
        let paths = entries.map(|entry| entry.unwrap().path());
        paths
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with(name)
            })
            .collect()
    };
    // The obstacle goes away while we try again.
    let path = sandbox.outside("one");
    repo.worktree_add(&path, "one", "main").await.unwrap();
    set_mode(&path.join("dir"), 0o555);
    let free = async {
        while path.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        for rest in left("one") {
            set_mode(&rest.join("dir"), 0o755);
        }
    };
    let (removed, ()) = tokio::join!(repo.worktree_remove(&path, true), free);
    removed.unwrap();
    assert_eq!(left("one"), [] as [PathBuf; 0]);

    // It stays: the worktree is gone all the same.
    let path = sandbox.outside("two");
    repo.worktree_add(&path, "two", "main").await.unwrap();
    set_mode(&path.join("dir"), 0o555);
    repo.worktree_remove(&path, true).await.unwrap();
    assert!(!path.exists());
    let rest = left("two");
    assert_eq!(rest.len(), 1, "{rest:?}");
    set_mode(&rest[0].join("dir"), 0o755);
    assert_eq!(sandbox.git(["worktree", "list"]).lines().count(), 1);
}

#[tokio::test]
async fn an_unfinished_merge_is_protected() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let path = sandbox.outside("w");
    repo.worktree_add(&path, "x", "main").await.unwrap();
    git(&path, ["commit", "-q", "--allow-empty", "-m", "x"]);
    sandbox.git(["commit", "-q", "--allow-empty", "-m", "y"]);
    git(&path, ["merge", "-q", "--no-commit", "--no-ff", "main"]);
    let message = refused(repo.worktree_remove(&path, false).await);
    assert!(message.contains("merge is in progress"), "{message}");
}

#[tokio::test]
async fn a_subfolder_project_gets_the_same_subfolder() {
    let sandbox = Sandbox::new();
    let repo = open(&sandbox.path.join("dir")).await;
    let path = sandbox.outside("w");
    let tree = repo.worktree_add(&path, "x", "main").await.unwrap();
    assert_eq!(tree.root(), path.join("dir"));
    assert_eq!(tree.files().await.unwrap(), ["b.txt"]);
    repo.worktree_remove(tree.root(), false).await.unwrap();
    assert!(!path.exists());

    // It did not exist yet at that commit.
    sandbox.write("late/x", "x");
    sandbox.commit_all("late");
    let repo = open(&sandbox.path.join("late")).await;
    let tree = repo.worktree_add(&path, "y", "HEAD~1").await.unwrap();
    assert!(tree.root().is_dir() && tree.files().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_failing_checkout_hook_does_not_lose_the_worktree() {
    let sandbox = Sandbox::new();
    script(&sandbox.path.join(".git/hooks/post-checkout"), "exit 1");
    let repo = sandbox.repo().await;
    let tree = repo
        .worktree_add(&sandbox.outside("w"), "x", "main")
        .await
        .unwrap();
    assert_eq!(tree.files().await.unwrap().len(), 2);
}

#[tokio::test]
async fn several_at_once() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let (a, b, c) = (
        sandbox.outside("a"),
        sandbox.outside("b"),
        sandbox.outside("c"),
    );
    let added = tokio::join!(
        repo.worktree_add(&a, "a", "main"),
        repo.worktree_add(&b, "b", "main"),
        repo.worktree_add(&c, "c", "main"),
    );
    added.0.unwrap();
    added.1.unwrap();
    added.2.unwrap();
    assert_eq!(sandbox.git(["worktree", "list"]).lines().count(), 4);
}

#[tokio::test]
async fn all_worktrees_of_a_repository_wait_for_each_other() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let tree = repo.worktree_add(&sandbox.outside("a"), "a", "main").await;
    let tree = tree.unwrap();
    let (b, c) = (sandbox.outside("b"), sandbox.outside("c"));
    repo.worktree_add(&c, "c", "main").await.unwrap();
    let lock = repo.worktrees_lock().await;
    assert!(Arc::ptr_eq(&lock, &tree.worktrees_lock().await));
    let other = Sandbox::new();
    let other = other.repo().await.worktrees_lock().await;
    assert!(!Arc::ptr_eq(&lock, &other));

    let alone = lock.write().await;
    let work = async {
        tokio::join!(
            tree.worktree_add(&b, "b", "main"),
            repo.worktree_remove(&c, false)
        )
    };
    tokio::pin!(work);
    let wait = std::time::Duration::from_millis(300);
    assert!(tokio::time::timeout(wait, &mut work).await.is_err());
    assert!(!b.exists() && c.exists());
    drop(alone);
    let (added, removed) = work.await;
    added.unwrap();
    removed.unwrap();
    assert!(b.exists() && !c.exists());
}
