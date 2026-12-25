use super::*;

/// A repository whose `origin` is a local bare one, and another clone of it.
fn shared() -> (Sandbox, PathBuf) {
    let sandbox = Sandbox::new();
    let bare = sandbox.outside("origin.git");
    git(
        &sandbox.path,
        ["clone", "-q", "--bare", ".", bare.to_str().unwrap()],
    );
    sandbox.git(["remote", "add", "origin", bare.to_str().unwrap()]);
    let other = sandbox.outside("other");
    sandbox.git([
        "clone",
        "-q",
        bare.to_str().unwrap(),
        other.to_str().unwrap(),
    ]);
    identify(&other);
    (sandbox, other)
}

fn elsewhere(other: &Path, file: &str) {
    fs::write(other.join(file), "elsewhere\n").unwrap();
    git(other, ["add", "-A"]);
    git(other, ["commit", "-qm", file]);
    git(other, ["push", "-q"]);
}

#[tokio::test]
async fn clones_a_local_repository() {
    let (sandbox, _) = shared();
    let bare = sandbox.outside("origin.git");
    let parent = sandbox.outside("projects");
    let url = format!("{}/", file_url(&bare));
    assert!(refused(Repo::clone(&url, &parent).await).contains("does not exist"));
    fs::create_dir(&parent).unwrap();
    let repo = Repo::clone(&url, &parent).await.unwrap();
    assert_eq!(repo.root(), parent.join("origin"));
    assert_eq!(
        repo.default_branch().await.unwrap().as_deref(),
        Some("main")
    );
    assert!(refused(Repo::clone(&url, &parent).await).contains("already exists"));
    refused(Repo::clone("https://github.com", &parent).await);

    let error = Repo::clone("--upload-pack=touch x/y", &parent).await;
    assert!(error.is_err() && !parent.join("x").exists());
    let error = Repo::clone("ext::sh -c touch% pwned", &parent).await;
    assert!(error.is_err() && !parent.join("pwned").exists());
    let gone = file_url(&bare).replace("file://", "file://me:hunter2@") + "/x";
    let error = Repo::clone(&gone, &parent).await.unwrap_err();
    assert!(!format!("{error:?}").contains("hunter2"), "{error:?}");
    assert!(!parent.join("x").exists());
}

#[tokio::test]
async fn pushes_and_sets_the_upstream_once() {
    let (sandbox, other) = shared();
    let repo = sandbox.repo().await;
    repo.switch("feat/x", true).await.unwrap();
    sandbox.write("new", "x");
    repo.commit("new", None).await.unwrap();
    assert_eq!(repo.status().await.unwrap().upstream, None);
    repo.push().await.unwrap();
    let status = repo.status().await.unwrap();
    assert_eq!(status.upstream.as_deref(), Some("origin/feat/x"));
    assert_eq!((status.ahead, status.behind), (0, 0));
    assert!(status.has_remote && !status.can_open_pr);

    // Somebody else moved the branch: never forced.
    git(&other, ["fetch", "-q"]);
    git(&other, ["switch", "-q", "feat/x"]);
    elsewhere(&other, "theirs");
    sandbox.write("new", "y");
    repo.commit("mine", None).await.unwrap();
    assert_eq!(repo.status().await.unwrap().ahead, 1);
    assert!(refused(repo.push().await).contains("Pull first"));
    assert!(refused(repo.pull().await).contains("both have new commits"));
    assert_eq!(sandbox.git(["log", "-1", "--format=%s"]), "mine");
}

#[tokio::test]
async fn a_branch_that_follows_main_is_not_pushed_there() {
    let (sandbox, other) = shared();
    sandbox.git(["fetch", "-q"]);
    sandbox.git(["switch", "-q", "-c", "topic", "--track", "origin/main"]);
    sandbox.write("new", "x");
    let repo = sandbox.repo().await;
    repo.commit("topic", None).await.unwrap();
    repo.push().await.unwrap();
    git(&other, ["fetch", "-q"]);
    assert_eq!(
        git(&other, ["log", "-1", "--format=%s", "origin/main"]),
        "first"
    );
    assert_eq!(
        git(&other, ["log", "-1", "--format=%s", "origin/topic"]),
        "topic"
    );
    assert_eq!(
        repo.status().await.unwrap().upstream.as_deref(),
        Some("origin/topic")
    );
}

#[tokio::test]
async fn pulls_fast_forward_without_losing_files() {
    let (sandbox, other) = shared();
    let repo = sandbox.repo().await;
    assert!(refused(repo.pull().await).contains("does not follow"));
    repo.push().await.unwrap();
    repo.pull().await.unwrap();
    elsewhere(&other, "theirs");
    repo.pull().await.unwrap();
    assert_eq!(sandbox.read("theirs"), "elsewhere\n");

    elsewhere(&other, "cache");
    sandbox.write(".git/info/exclude", "cache\n");
    sandbox.write("cache", "precious");
    let error = repo.pull().await.unwrap_err();
    assert!(error.to_string().contains("cache"), "{error}");
    assert_eq!(sandbox.read("cache"), "precious");
    assert_eq!(repo.status().await.unwrap().behind, 1);
}

#[tokio::test]
async fn explains_what_cannot_be_pushed() {
    let sandbox = Sandbox::unborn();
    let repo = sandbox.repo().await;
    assert!(refused(repo.push().await).contains("no commit"));
    sandbox.write("x", "");
    sandbox.commit_all("x");
    assert!(refused(repo.push().await).contains("no remote"));
    sandbox.git(["checkout", "-q", "--detach"]);
    assert!(refused(repo.push().await).contains("detached"));
    assert!(refused(repo.pull().await).contains("detached"));
}

#[tokio::test]
async fn switches_to_a_remote_branch() {
    let (sandbox, other) = shared();
    git(&other, ["switch", "-qc", "feat/theirs"]);
    git(&other, ["push", "-q", "-u", "origin", "feat/theirs"]);
    sandbox.git(["fetch", "-q"]);
    let repo = sandbox.repo().await;
    for _ in 0..2 {
        repo.switch("origin/feat/theirs", false).await.unwrap();
        let status = repo.status().await.unwrap();
        assert_eq!(status.branch.as_deref(), Some("feat/theirs"));
        assert_eq!(status.upstream.as_deref(), Some("origin/feat/theirs"));
        repo.switch("main", false).await.unwrap();
    }
    // A worktree from a remote branch follows nothing until it is pushed.
    let path = sandbox.outside("w");
    let tree = repo.worktree_add(&path, "x", "origin/main").await.unwrap();
    assert_eq!(tree.status().await.unwrap().upstream, None);
}
