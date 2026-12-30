use super::*;

#[tokio::test]
async fn discover_knows_what_is_a_working_tree() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    assert_eq!(repo.root(), sandbox.path);
    let inside = open(&sandbox.path.join("dir")).await;
    assert_eq!(inside.root(), sandbox.path.join("dir"));

    let plain = tempfile::tempdir().unwrap();
    git(plain.path(), ["init", "-q", "--bare", "b.git"]);
    for path in [
        plain.path().to_owned(),
        plain.path().join("missing"),
        plain.path().join("b.git"),
        sandbox.path.join(".git"),
        sandbox.path.join("a.txt"),
    ] {
        assert!(Repo::discover(&path).await.unwrap().is_none(), "{path:?}");
    }
}

#[tokio::test]
async fn a_folder_of_files_that_looks_like_a_repository_is_none() {
    let sandbox = Sandbox::new();
    for (name, content) in [
        ("docs/HEAD", "ref: refs/heads/main\n"),
        ("docs/objects/keep", ""),
        ("docs/refs/keep", ""),
        (
            "docs/config",
            "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = ..\n",
        ),
    ] {
        sandbox.write(name, content);
    }
    let docs = sandbox.path.join("docs");
    // Git itself takes it for one.
    assert_eq!(git(&docs, ["rev-parse", "--is-inside-work-tree"]), "true");
    assert!(Repo::discover(&docs).await.unwrap().is_none());
    assert_eq!(sandbox.repo().await.root(), sandbox.path);
}

#[tokio::test]
async fn a_worktree_of_a_bare_repository_is_a_working_tree() {
    let sandbox = Sandbox::new();
    let bare = sandbox.outside("bare.git");
    let bare_name = bare.to_str().unwrap();
    sandbox.git(["clone", "-q", "--bare", ".", bare_name]);
    let tree = sandbox.outside("tree");
    git(&bare, ["worktree", "add", "-q", tree.to_str().unwrap()]);
    assert_eq!(open(&tree).await.root(), tree);
}

#[tokio::test]
async fn odd_folder_names_work() {
    let sandbox = Sandbox::new();
    let odd = sandbox.outside(if cfg!(windows) {
        "-a 'b%& é"
    } else {
        "-a 'b\"\n"
    });
    fs::rename(&sandbox.path, &odd).unwrap();
    let repo = open(&odd).await;
    repo.checkpoint(&thread(), "c").await.unwrap();
    assert_eq!(repo.files().await.unwrap(), ["a.txt", "dir/b.txt"]);
    let inner = open(&odd.join("dir")).await;
    assert_eq!(inner.files().await.unwrap(), ["b.txt"]);
}

#[tokio::test]
async fn create_makes_a_first_commit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new/My app");
    let repo = Repo::create(&path).await.unwrap();
    assert_eq!(
        repo.current_branch().await.unwrap().as_deref(),
        Some("main")
    );
    assert_eq!(
        repo.default_branch().await.unwrap().as_deref(),
        Some("main")
    );
    assert_eq!(
        fs::read_to_string(path.join("README.md")).unwrap(),
        "# My app\n"
    );
    let commits = repo.commits(10).await.unwrap();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].subject, "Initial commit");
    assert!(commits[0].committed_at > 1_700_000_000_000);
    assert!(repo.status().await.unwrap().files.is_empty());

    let message = refused(Repo::create(&path).await);
    assert!(message.contains("not empty"), "{message}");
    fs::create_dir(dir.path().join("empty")).unwrap();
    assert!(Repo::create(&dir.path().join("empty")).await.is_ok());
}

#[tokio::test]
async fn an_unborn_repository_answers_everything() {
    let sandbox = Sandbox::unborn();
    let repo = sandbox.repo().await;
    assert_eq!(
        repo.current_branch().await.unwrap().as_deref(),
        Some("main")
    );
    assert_eq!(
        repo.default_branch().await.unwrap().as_deref(),
        Some("main")
    );
    assert!(repo.branches().await.unwrap().is_empty());
    assert!(repo.commits(5).await.unwrap().is_empty());
    assert!(repo.files().await.unwrap().is_empty());
    let status = repo.status().await.unwrap();
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert!(status.files.is_empty() && !status.has_remote && !status.can_open_pr);
}

const ODD_TARGET: &str = if cfg!(windows) {
    "to a 'new' name"
} else {
    "to a \"new\"\nname"
};

#[tokio::test]
async fn status_reports_each_kind() {
    let sandbox = Sandbox::new();
    for name in ["gone", "renamed", "staged", "retyped"] {
        sandbox.write(name, format!("content of {name}\nline\nline\n"));
    }
    sandbox.commit_all("more");
    sandbox.remove("gone");
    sandbox.git(["mv", "renamed", ODD_TARGET]);
    sandbox.git(["rm", "-q", "--cached", "staged"]);
    sandbox.remove("retyped");
    symlink("elsewhere", sandbox.path.join("retyped")).unwrap();
    sandbox.write("a.txt", "changed\n");
    sandbox.write("-new é", "");
    sandbox.write(".gitignore", "ignored\n");
    sandbox.write("ignored", "x");
    git(&sandbox.path, ["init", "-q", "nested"]);
    sandbox.write("nested/file", "x");

    let status = sandbox.repo().await.status().await.unwrap();
    let seen: Vec<_> = status
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.kind, file.untracked))
        .collect();
    use ChangeKind::*;
    assert_eq!(
        seen,
        [
            ("-new é", Added, true),
            (".gitignore", Added, true),
            ("a.txt", Modified, false),
            ("gone", Deleted, false),
            ("retyped", Modified, false),
            ("staged", Modified, false),
            (ODD_TARGET, Renamed, false),
        ]
    );
    assert_eq!(status.files[6].old_path.as_deref(), Some("renamed"));
}

#[tokio::test]
async fn a_subfolder_only_sees_itself() {
    let sandbox = Sandbox::new();
    sandbox.write("a.txt", "outside\n");
    sandbox.write("new", "outside\n");
    sandbox.write("dir/new", "inside\n");
    let repo = open(&sandbox.path.join("dir")).await;
    let status = repo.status().await.unwrap();
    assert_eq!(status.files.len(), 1);
    assert_eq!(status.files[0].path, "new");
    assert_eq!(repo.files().await.unwrap(), ["b.txt", "new"]);

    sandbox.git(["commit", "-qam", "outside only"]);
    assert_eq!(repo.commits(9).await.unwrap().len(), 1);
    assert_eq!(sandbox.repo().await.commits(9).await.unwrap().len(), 2);
}

#[tokio::test]
async fn files_leaves_out_what_is_not_there() {
    let sandbox = Sandbox::new();
    sandbox.write(".gitignore", "*.log\n");
    sandbox.write("x.log", "");
    sandbox.write("dir/new", "");
    sandbox.remove("a.txt");
    git(&sandbox.path, ["init", "-q", "nested"]);
    let files = sandbox.repo().await.files().await.unwrap();
    assert_eq!(files, [".gitignore", "dir/b.txt", "dir/new"]);
}

#[tokio::test]
async fn commits_since_a_branch_are_its_own() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    assert!(repo.commits_since("main", 9).await.unwrap().is_empty());
    sandbox.git(["switch", "-qc", "work"]);
    for n in 0..2 {
        sandbox.git(["commit", "-q", "--allow-empty", "-m", &format!("é {n}")]);
    }
    let own = repo.commits_since("main", 9).await.unwrap();
    let subjects: Vec<&str> = own.iter().map(|commit| commit.subject.as_str()).collect();
    assert_eq!(subjects, ["é 1", "é 0"]);
    for commit in &own {
        assert!(repo.is_commit_since(&commit.sha, "main").await.unwrap());
    }
    assert_eq!(repo.commits_since("main", 1).await.unwrap().len(), 1);
    assert!(repo.commits_since("nope", 9).await.is_err());
}

#[tokio::test]
async fn commits_are_newest_first_and_limited() {
    let sandbox = Sandbox::new();
    for n in 0..3 {
        sandbox.git(["commit", "-q", "--allow-empty", "-m", &format!("é {n}")]);
    }
    let repo = sandbox.repo().await;
    assert!(repo.commits(0).await.unwrap().is_empty());
    assert_eq!(repo.commits(1).await.unwrap()[0].subject, "é 2");
    assert_eq!(repo.commits(4).await.unwrap().len(), 4);
    assert_eq!(repo.commits(100).await.unwrap().len(), 4);
    assert_eq!(repo.commits(1).await.unwrap()[0].author, "Test");
}

#[tokio::test]
async fn branches_come_local_first_then_newest() {
    let sandbox = Sandbox::new();
    let at = |date: &str, branch: &str| {
        sandbox.git(["switch", "-qc", branch]);
        let status = Command::new("git")
            .args(["commit", "-q", "--allow-empty", "-m", branch])
            .current_dir(&sandbox.path)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_COMMITTER_DATE", date)
            .status()
            .unwrap();
        assert!(status.success());
    };
    at("2001-01-01T00:00:00Z", "old");
    at("2002-01-01T00:00:00Z", "feat/new");
    sandbox.git(["update-ref", "refs/remotes/origin/feat/new", "HEAD"]);
    sandbox.git(["update-ref", "refs/remotes/origin/only", "HEAD"]);
    sandbox.git([
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/only",
    ]);
    sandbox.git(["remote", "add", "origin", "/nowhere"]);

    let repo = sandbox.repo().await;
    let branches = repo.branches().await.unwrap();
    let names: Vec<_> = branches
        .iter()
        .map(|b| (b.name.as_str(), b.remote))
        .collect();
    assert_eq!(
        names,
        [
            ("main", false),
            ("feat/new", false),
            ("old", false),
            ("origin/only", true)
        ]
    );
    assert!(branches[1].current && !branches[0].current);
    assert_eq!(branches[1].committed_at, 1_009_843_200_000);
    assert_eq!(branches[1].checked_out_at.as_deref(), sandbox.path.to_str());
    assert_eq!(
        repo.default_branch().await.unwrap().as_deref(),
        Some("only")
    );

    sandbox.git(["checkout", "-q", "--detach"]);
    assert_eq!(repo.current_branch().await.unwrap(), None);
    assert_eq!(repo.status().await.unwrap().branch, None);
}
