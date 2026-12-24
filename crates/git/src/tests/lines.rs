use super::*;
use crate::Compare;

#[tokio::test]
async fn totals_match_the_diff_they_stand_for() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let clean = repo.diff_totals(&Compare::Uncommitted).await.unwrap();
    assert_eq!((clean.files, clean.additions, clean.deletions), (0, 0, 0));

    sandbox.write("a.txt", "one\nTWO\nthree\nfour\n");
    sandbox.write("new é.txt", "x\ny\nz\n");
    sandbox.write("blob.bin", b"\0\x01\x02");
    sandbox.remove("dir/b.txt");
    let totals = repo.diff_totals(&Compare::Uncommitted).await.unwrap();
    let (files, additions, deletions) = repo
        .diff(&Compare::Uncommitted, false)
        .await
        .unwrap()
        .totals();
    assert_eq!(
        (totals.files, totals.additions, totals.deletions),
        (files, additions, deletions)
    );
    // a.txt: +2 -1, the new file: +3, the deleted one: -1, the binary file counts as a file.
    assert_eq!(
        (totals.files, totals.additions, totals.deletions),
        (4, 5, 2)
    );
    assert_eq!(totals.base, None);
}

#[tokio::test]
async fn totals_follow_renames_and_a_repository_without_commit() {
    let sandbox = Sandbox::new();
    sandbox.git(["mv", "a.txt", "moved.txt"]);
    let repo = sandbox.repo().await;
    let totals = repo.diff_totals(&Compare::Uncommitted).await.unwrap();
    assert_eq!(
        (totals.files, totals.additions, totals.deletions),
        (1, 0, 0)
    );

    let unborn = Sandbox::unborn();
    unborn.write("first.txt", "a\nb\n");
    let totals = unborn
        .repo()
        .await
        .diff_totals(&Compare::Uncommitted)
        .await
        .unwrap();
    assert_eq!(
        (totals.files, totals.additions, totals.deletions),
        (1, 2, 0)
    );
}

#[tokio::test]
async fn totals_of_a_branch_name_their_base() {
    let sandbox = Sandbox::new();
    sandbox.git(["switch", "-qc", "feat"]);
    sandbox.write("c.txt", "1\n2\n");
    sandbox.commit_all("c");
    let repo = sandbox.repo().await;
    let compare = Compare::Since {
        base: "main".into(),
    };
    let totals = repo.diff_totals(&compare).await.unwrap();
    assert_eq!(totals.base.as_deref(), Some("main"));
    assert_eq!(
        (totals.files, totals.additions, totals.deletions),
        (1, 2, 0)
    );
    let missing = Compare::Since {
        base: "nowhere".into(),
    };
    assert!(refused(repo.diff_totals(&missing).await).contains("does not exist"));
}

#[tokio::test]
async fn totals_of_a_commit() {
    let sandbox = Sandbox::new();
    sandbox.write("a.txt", "one\n");
    sandbox.commit_all("shrink");
    let sha = sandbox.git(["rev-parse", "HEAD"]);
    let totals = sandbox
        .repo()
        .await
        .diff_totals(&Compare::Commit { sha })
        .await
        .unwrap();
    assert_eq!(
        (totals.files, totals.additions, totals.deletions),
        (1, 0, 2)
    );
}

#[tokio::test]
async fn lines_come_from_the_file_on_disk_or_from_the_commit() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    sandbox.write("a.txt", "one\nchanged\nthree\n");
    let found = repo
        .file_lines(&Compare::Uncommitted, "a.txt", 2, 3)
        .await
        .unwrap();
    assert_eq!((found.from, found.total), (2, 3));
    assert_eq!(found.lines, ["changed", "three"]);

    let sha = sandbox.git(["rev-parse", "HEAD"]);
    let old = repo
        .file_lines(&Compare::Commit { sha }, "a.txt", 1, 9)
        .await
        .unwrap();
    assert_eq!(old.lines, ["one", "two", "three"]);
}

#[tokio::test]
async fn lines_are_refused_outside_the_folder_and_for_what_is_not_text() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let ask = |path: &'static str| {
        let repo = repo.clone();
        async move { repo.file_lines(&Compare::Uncommitted, path, 1, 5).await }
    };
    for path in [
        "../x",
        "/etc/passwd",
        "dir/../a.txt",
        "",
        "dir/",
        "missing.txt",
        "dir",
    ] {
        assert!(ask(path).await.is_err(), "{path:?}");
    }
    sandbox.write("blob.bin", b"\0abc");
    assert!(refused(ask("blob.bin").await).contains("not text"));

    // A link is not the file it points to, even when that file is in the folder.
    std::os::unix::fs::symlink("a.txt", sandbox.path.join("link")).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", sandbox.path.join("out")).unwrap();
    assert!(ask("link").await.is_err());
    assert!(ask("out").await.is_err());

    let range = repo.file_lines(&Compare::Uncommitted, "a.txt", 0, 1).await;
    assert!(refused(range).contains("from 1"));
    let range = repo.file_lines(&Compare::Uncommitted, "a.txt", 3, 2).await;
    assert!(range.is_err());
    let bad = Compare::Commit {
        sha: "0000000".into(),
    };
    assert!(repo.file_lines(&bad, "a.txt", 1, 1).await.is_err());
}

#[tokio::test]
async fn text_is_searched_in_listed_files_only() {
    let sandbox = Sandbox::new();
    sandbox.write(".gitignore", "ignored.txt\nbuild/\n");
    sandbox.write("ignored.txt", "needle\n");
    sandbox.write("build/out.txt", "needle\n");
    sandbox.write("src/lib.rs", "fn needle() {}\nlet Needle = 1;\n");
    sandbox.write("untracked é.txt", "a needle here\n");
    sandbox.write("bin", b"needle\0");
    std::os::unix::fs::symlink("src/lib.rs", sandbox.path.join("link.rs")).unwrap();
    let repo = sandbox.repo().await;
    let names = repo.files().await.unwrap();
    let spec = crate::GrepSpec {
        query: "needle".into(),
        case_sensitive: false,
        whole_word: false,
        regex: false,
        limit: 100,
    };
    let found = crate::grep(repo.root(), names.clone(), &spec)
        .await
        .unwrap();
    let hits: Vec<_> = found
        .matches
        .iter()
        .map(|hit| (hit.path.as_str(), hit.line))
        .collect();
    assert_eq!(
        hits,
        [("src/lib.rs", 1), ("src/lib.rs", 2), ("untracked é.txt", 1)]
    );
    assert!(!found.truncated);

    let few = crate::GrepSpec {
        limit: 2,
        ..spec.clone()
    };
    let found = crate::grep(repo.root(), names, &few).await.unwrap();
    assert_eq!(found.matches.len(), 2);
    assert!(found.truncated);
}
