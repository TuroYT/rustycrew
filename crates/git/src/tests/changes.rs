use super::*;

fn paths<const N: usize>(paths: [&str; N]) -> Vec<String> {
    paths.map(str::to_owned).to_vec()
}

fn staged(sandbox: &Sandbox) -> String {
    sandbox.git(["diff", "--cached", "--name-only"])
}

#[tokio::test]
async fn commits_everything_but_nested_repositories() {
    let sandbox = Sandbox::new();
    sandbox.write("a.txt", "x\n");
    sandbox.write(ODD_NAME, "x\n");
    sandbox.remove("dir/b.txt");
    git(&sandbox.path, ["init", "-q", "nested"]);
    sandbox.write("nested/file", "x");
    let repo = sandbox.repo().await;
    let commit = repo
        .commit("Subject é\n\n# not a comment\n", None)
        .await
        .unwrap();
    assert_eq!(commit.subject, "Subject é");
    assert_eq!(commit.sha, sandbox.git(["rev-parse", "HEAD"]));
    assert!(
        sandbox
            .git(["log", "-1", "--format=%b"])
            .contains("# not a comment")
    );
    assert!(repo.status().await.unwrap().files.is_empty());
    assert!(!sandbox.git(["ls-files"]).contains("nested"));

    assert!(refused(repo.commit("x", None).await).contains("nothing to commit"));
    assert!(refused(repo.commit(" \n", None).await).contains("empty"));
}

#[tokio::test]
async fn commits_only_the_chosen_files() {
    let sandbox = Sandbox::new();
    sandbox.write("old", "same content\nfor the rename\n");
    sandbox.commit_all("old");
    sandbox.git(["mv", "old", "new"]);
    sandbox.write("staged", "x\n");
    sandbox.git(["add", "staged"]);
    sandbox.write("a.txt", "x\n");
    // As a pattern it would also take `a.txt`.
    sandbox.write("[a].txt", "literal\n");
    let repo = sandbox.repo().await;
    repo.commit("rename", Some(&paths(["new", "[a].txt", "[a].txt"])))
        .await
        .unwrap();
    assert_eq!(
        sandbox.git(["show", "--format=", "--name-status", "--find-renames"]),
        "A\t[a].txt\nR100\told\tnew"
    );
    assert_eq!(staged(&sandbox), "staged");
    assert_eq!(repo.status().await.unwrap().files.len(), 2);
    let message = refused(repo.commit("x", Some(&paths(["dir/b.txt"]))).await);
    assert!(message.contains("no change"), "{message}");
    assert!(refused(repo.commit("x", Some(&[])).await).contains("nothing"));
}

#[tokio::test]
async fn the_first_commit_and_a_subfolder() {
    let sandbox = Sandbox::unborn();
    sandbox.write("dir/x", "x");
    sandbox.write("out", "x");
    let repo = open(&sandbox.path.join("dir")).await;
    repo.commit("first", None).await.unwrap();
    assert_eq!(sandbox.git(["ls-files"]), "dir/x");
}

#[tokio::test]
async fn a_refusing_hook_leaves_the_index_as_it_was() {
    let sandbox = Sandbox::new();
    script(
        &sandbox.path.join(".git/hooks/pre-commit"),
        "echo 'lint: tabs é' >&2; exit 1",
    );
    sandbox.write("a.txt", "x\n");
    sandbox.write("new", "x\n");
    let before = sandbox.git(["status", "--porcelain"]);
    let repo = sandbox.repo().await;
    let error = repo.commit("x", None).await.unwrap_err();
    assert_eq!(error.to_string(), "lint: tabs é");
    assert_eq!(sandbox.git(["status", "--porcelain"]), before);
}

#[tokio::test]
async fn a_missing_identity_is_explained() {
    let sandbox = Sandbox::new();
    sandbox.git(["config", "user.name", ""]);
    sandbox.git(["config", "user.email", ""]);
    sandbox.write("a.txt", "x\n");
    let message = refused(sandbox.repo().await.commit("x", None).await);
    assert!(
        message.contains("git config --global user.name"),
        "{message}"
    );
}

fn conflict(sandbox: &Sandbox) {
    sandbox.git(["switch", "-qc", "other"]);
    sandbox.write("a.txt", "theirs\n");
    sandbox.write("theirs", "x\n");
    sandbox.commit_all("theirs");
    sandbox.git(["switch", "-q", "main"]);
    sandbox.write("a.txt", "ours\n");
    sandbox.commit_all("ours");
}

#[tokio::test]
async fn a_merge_is_committed_whole_and_resolved() {
    let sandbox = Sandbox::new();
    conflict(&sandbox);
    assert!(!try_git(&sandbox.path, ["merge", "other"]).0);
    let repo = sandbox.repo().await;
    let status = repo.status().await.unwrap();
    assert!(
        status
            .files
            .iter()
            .any(|f| f.path == "a.txt" && f.conflicted)
    );
    let message = refused(repo.commit("merge", None).await);
    assert!(message.contains("conflict markers"), "{message}");

    sandbox.write("a.txt", "both\n");
    let message = refused(repo.commit("merge", Some(&paths(["a.txt"]))).await);
    assert!(message.contains("merge is in progress"), "{message}");
    repo.commit("merge", None).await.unwrap();
    assert_eq!(
        sandbox.git(["log", "-1", "--format=%P"]).split(' ').count(),
        2
    );
    assert!(repo.status().await.unwrap().files.is_empty());
}

#[tokio::test]
async fn a_rebase_conflict_can_be_committed() {
    let sandbox = Sandbox::new();
    conflict(&sandbox);
    assert!(!try_git(&sandbox.path, ["rebase", "other"]).0);
    sandbox.write("a.txt", "both\n");
    let repo = sandbox.repo().await;
    repo.commit("resolved", None).await.unwrap();
    sandbox.git(["rebase", "--continue"]);
    assert_eq!(sandbox.git(["log", "-1", "--format=%s"]), "resolved");
    assert_eq!(
        repo.current_branch().await.unwrap().as_deref(),
        Some("main")
    );
}

#[tokio::test]
async fn discards_only_what_is_named() {
    let sandbox = Sandbox::new();
    sandbox.write("old", "same content\nfor the rename\n");
    sandbox.write("deleted", "d");
    sandbox.write("both", "head");
    sandbox.commit_all("more");
    sandbox.git(["mv", "old", "renamed"]);
    sandbox.remove("deleted");
    sandbox.write("both", "staged");
    sandbox.git(["add", "both"]);
    sandbox.write("both", "tree");
    sandbox.write("added", "x");
    sandbox.git(["add", "added"]);
    sandbox.write("new/deep/file", "x");
    sandbox.write("new/keep", "x");
    sandbox.write("a.txt", "keep");
    set_mode(&sandbox.path.join("dir/b.txt"), 0o755);
    let repo = sandbox.repo().await;
    repo.discard(&paths([
        "renamed",
        "deleted",
        "both",
        "added",
        "new/deep/file",
        "dir/b.txt",
        "not changed",
        "../outside",
    ]))
    .await
    .unwrap();
    assert_eq!(sandbox.git(["status", "--porcelain"]), "M a.txt\n?? new/");
    assert_eq!(sandbox.read("both"), "head");
    assert!(sandbox.has("old") && !sandbox.has("renamed") && !sandbox.has("new/deep"));
    assert!(!executable(&sandbox.path.join("dir/b.txt")));
    repo.discard(&[]).await.unwrap();
    assert_eq!(sandbox.read("a.txt"), "keep");
}

#[tokio::test]
async fn discard_never_destroys_an_unnamed_file() {
    let sandbox = Sandbox::new();
    sandbox.write(".git/info/exclude", "*.secret\n");
    sandbox.remove("a.txt");
    sandbox.write("a.txt/new", "work");
    sandbox.write("a.txt/x.secret", "secret");
    sandbox.remove("dir");
    symlink(OUTSIDE, sandbox.path.join("dir")).unwrap();
    let repo = sandbox.repo().await;
    let message = refused(repo.discard(&paths(["a.txt"])).await);
    assert!(message.contains("`a.txt/"), "{message}");
    let message = refused(repo.discard(&paths(["a.txt", "a.txt/new"])).await);
    assert!(message.contains("x.secret"), "{message}");
    let message = refused(repo.discard(&paths(["dir/b.txt"])).await);
    assert!(message.contains("`dir`"), "{message}");
    assert!(sandbox.has("a.txt/new") && sandbox.path.join("dir").is_symlink());

    if cfg!(windows) {
        // Git takes a junction for a folder, so it cannot be named.
        sandbox.remove("dir");
        repo.discard(&paths(["dir/b.txt"])).await.unwrap();
    } else {
        repo.discard(&paths(["dir/b.txt", "dir"])).await.unwrap();
    }
    assert_eq!(sandbox.read("dir/b.txt"), "b\n");
    sandbox.remove("a.txt/x.secret");
    fs::create_dir_all(sandbox.path.join("a.txt/empty/inner")).unwrap();
    repo.discard(&paths(["a.txt", "a.txt/new"])).await.unwrap();
    assert_eq!(sandbox.read("a.txt"), "one\ntwo\nthree\n");
}

#[tokio::test]
async fn discard_handles_conflicts_unborn_and_detached() {
    let sandbox = Sandbox::new();
    conflict(&sandbox);
    sandbox.git(["checkout", "-q", "--detach"]);
    assert!(!try_git(&sandbox.path, ["merge", "other"]).0);
    let repo = sandbox.repo().await;
    repo.discard(&paths(["a.txt", "theirs"])).await.unwrap();
    assert_eq!(sandbox.read("a.txt"), "ours\n");
    assert!(!sandbox.has("theirs"));
    assert!(repo.status().await.unwrap().files.is_empty());

    let unborn = Sandbox::unborn();
    unborn.write("staged", "x");
    unborn.git(["add", "staged"]);
    unborn.write("new", "x");
    unborn
        .repo()
        .await
        .discard(&paths(["staged", "new"]))
        .await
        .unwrap();
    assert!(!unborn.has("staged") && !unborn.has("new"));
    assert_eq!(unborn.git(["ls-files"]), "");
}

#[tokio::test]
async fn discard_in_a_subfolder_stays_there() {
    let sandbox = Sandbox::new();
    sandbox.write("b.txt", "top\n");
    sandbox.commit_all("top");
    sandbox.write("b.txt", "x");
    sandbox.write("dir/b.txt", "x");
    let repo = open(&sandbox.path.join("dir")).await;
    repo.discard(&paths(["b.txt", "../b.txt"])).await.unwrap();
    assert_eq!(sandbox.read("b.txt"), "x");
    assert_eq!(sandbox.read("dir/b.txt"), "b\n");
}

#[tokio::test]
async fn switches_and_creates_branches() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    repo.switch("feat/x", true).await.unwrap();
    assert_eq!(
        repo.current_branch().await.unwrap().as_deref(),
        Some("feat/x")
    );
    repo.switch("main", false).await.unwrap();
    assert!(refused(repo.switch("feat/x", true).await).contains("already exists"));
    assert!(refused(repo.switch("nope", false).await).contains("does not exist"));
    for name in [
        "", "-f", "--orphan", "a..b", "@{-1}", "HEAD", "a b", "x.lock", "-",
    ] {
        let message = refused(repo.switch(name, true).await);
        assert!(message.contains("not a valid"), "{name}: {message}");
    }

    // Local changes and ignored files are never overwritten.
    sandbox.git(["switch", "-q", "feat/x"]);
    sandbox.write("a.txt", "branch\n");
    sandbox.write("cache", "branch\n");
    sandbox.commit_all("branch");
    sandbox.git(["switch", "-q", "main"]);
    sandbox.write("a.txt", "local\n");
    assert!(repo.switch("feat/x", false).await.is_err());
    assert_eq!(sandbox.read("a.txt"), "local\n");
    sandbox.git(["checkout", "-q", "a.txt"]);
    sandbox.write(".git/info/exclude", "cache\n");
    sandbox.write("cache", "precious\n");
    assert!(repo.switch("feat/x", false).await.is_err());
    assert_eq!(sandbox.read("cache"), "precious\n");
}

/// `git rm --cached .env` must never lead to committing or losing the file on disk.
#[tokio::test]
async fn a_file_taken_out_of_git_is_left_alone() {
    let sandbox = Sandbox::new();
    sandbox.write(".env", "committed\n");
    sandbox.write("old", "same content\nfor the rename\n");
    sandbox.commit_all("env");
    let prepare = || {
        sandbox.git(["rm", "-q", "--cached", ".env"]);
        sandbox.write(".git/info/exclude", ".env\nold\n");
        sandbox.write(".env", "secret\n");
        sandbox.git(["mv", "old", "new"]);
        sandbox.write("old", "mine\n");
    };
    prepare();
    let repo = sandbox.repo().await;
    repo.discard(&paths([".env", "new"])).await.unwrap();
    assert_eq!(sandbox.read(".env"), "secret\n");
    assert_eq!(sandbox.read("old"), "mine\n");
    assert!(!sandbox.has("new"));
    assert_eq!(sandbox.git(["status", "--porcelain"]), "M .env\n M old");
    sandbox.git(["checkout", "-q", "."]);

    prepare();
    sandbox.write("a.txt", "x\n");
    sandbox.write("untracked", "x\n");
    let message = refused(repo.commit("x", Some(&paths([".env"]))).await);
    assert!(message.contains("still on disk"), "{message}");
    repo.commit("x", Some(&paths([".env", "new", "untracked"])))
        .await
        .unwrap();
    assert_eq!(
        sandbox.git(["show", "--format=", "--name-status", "--no-renames"]),
        "D\t.env\nA\tnew\nD\told\nA\tuntracked"
    );
    assert_eq!(sandbox.git(["status", "--porcelain"]), "M a.txt");
    assert_eq!(sandbox.read(".env"), "secret\n");
}

#[tokio::test]
async fn a_merge_with_staged_removals_is_committed() {
    let sandbox = Sandbox::new();
    sandbox.write("old", "same content\nfor the rename\n");
    sandbox.write(".env", "x\n");
    sandbox.commit_all("more");
    conflict(&sandbox);
    assert!(!try_git(&sandbox.path, ["merge", "other"]).0);
    sandbox.write("a.txt", "both\n");
    sandbox.git(["mv", "old", "new"]);
    sandbox.git(["rm", "-q", "dir/b.txt"]);
    sandbox.git(["rm", "-q", "--cached", ".env"]);
    sandbox.write(".git/info/exclude", ".env\n");
    sandbox.repo().await.commit("merge", None).await.unwrap();
    assert_eq!(
        sandbox.git(["ls-tree", "-r", "--name-only", "HEAD"]),
        "a.txt\nnew\ntheirs"
    );
    assert!(sandbox.has(".env"));
}
