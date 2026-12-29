use super::*;
use crate::Compare;
use crate::patch::{self, Limits};

async fn uncommitted(sandbox: &Sandbox) -> Diff {
    sandbox
        .repo()
        .await
        .diff(&Compare::Uncommitted, false)
        .await
        .unwrap()
}

fn find<'a>(diff: &'a Diff, path: &str) -> &'a FileDiff {
    diff.files.iter().find(|file| file.path == path).unwrap()
}

fn lines(file: &FileDiff) -> Vec<(LineKind, Option<u32>, Option<u32>, &str)> {
    file.hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .map(|line| (line.kind, line.old, line.new, line.text.as_str()))
        .collect()
}

const ODD_TARGET: &str = if cfg!(windows) {
    "new 'name' é"
} else {
    "new \"name\"\n\t\u{1}é"
};

#[tokio::test]
async fn shows_each_kind_of_change() {
    use LineKind::*;
    let sandbox = Sandbox::new();
    let rename = "1\n2\n3\n4\n5\n6\n7\n8\n";
    for (name, content) in [
        ("old", rename),
        ("typed", "t\n"),
        ("run", "x\n"),
        ("last", "x\ny"),
    ] {
        sandbox.write(name, content);
    }
    sandbox.commit_all("more");
    for setting in [
        "diff.noprefix",
        "diff.mnemonicPrefix",
        "diff.suppressBlankEmpty",
    ] {
        sandbox.git(["config", setting, "true"]);
    }
    sandbox.git(["config", "diff.external", "false"]);
    sandbox.git(["config", "color.ui", "always"]);
    sandbox.write("a.txt", "one\n\nthree\n-- x\n");
    sandbox.remove("old");
    sandbox.write(ODD_TARGET, rename.replace('5', "five"));
    sandbox.remove("typed");
    symlink("target", sandbox.path.join("typed")).unwrap();
    set_mode(&sandbox.path.join("run"), 0o755);
    sandbox.write("last", "x\nz");
    sandbox.write("bin", b"\0\x01");
    sandbox.write("empty", "");
    sandbox.remove("dir");
    let state = sandbox.state();
    let diff = uncommitted(&sandbox).await;
    assert_eq!(sandbox.state(), state);
    assert_eq!(diff.files.len(), if cfg!(windows) { 7 } else { 8 });
    assert!(diff.files.iter().all(|file| !file.truncated));

    let edited = find(&diff, "a.txt");
    assert_eq!((edited.additions, edited.deletions), (2, 1));
    assert_eq!(
        lines(edited),
        [
            (Context, Some(1), Some(1), "one"),
            (Removed, Some(2), None, "two"),
            (Added, None, Some(2), ""),
            (Context, Some(3), Some(3), "three"),
            (Added, None, Some(4), "-- x"),
        ]
    );
    let renamed = find(&diff, ODD_TARGET);
    assert_eq!(renamed.kind, ChangeKind::Renamed);
    assert_eq!(renamed.old_path.as_deref(), Some("old"));
    assert_eq!((renamed.additions, renamed.deletions), (1, 1));
    assert_eq!(renamed.hunks[0].old_start, 2);
    assert_eq!(
        lines(find(&diff, "typed")),
        [
            (Removed, Some(1), None, "t"),
            (Added, None, Some(1), "target")
        ]
    );
    if cfg!(unix) {
        let mode = find(&diff, "run");
        assert_eq!(mode.kind, ChangeKind::Modified);
        assert!(mode.hunks.is_empty() && !mode.binary);
    }
    assert_eq!(
        lines(find(&diff, "last"))[1..],
        [(Removed, Some(2), None, "y"), (Added, None, Some(2), "z")]
    );
    let binary = find(&diff, "bin");
    assert!(binary.binary && binary.hunks.is_empty() && binary.kind == ChangeKind::Added);
    assert_eq!(find(&diff, "empty").kind, ChangeKind::Added);
    assert_eq!(find(&diff, "dir/b.txt").kind, ChangeKind::Deleted);
}

#[tokio::test]
async fn white_space_can_be_ignored() {
    let sandbox = Sandbox::new();
    sandbox.write("a.txt", "one\n  two\nthree \n");
    sandbox.write("dir/b.txt", "c\n");
    set_mode(&sandbox.path.join("a.txt"), 0o644);
    let repo = sandbox.repo().await;
    assert_eq!(
        repo.diff(&Compare::Uncommitted, false)
            .await
            .unwrap()
            .files
            .len(),
        2
    );
    let diff = repo.diff(&Compare::Uncommitted, true).await.unwrap();
    assert_eq!(diff.files.len(), 1);
    assert_eq!(lines(&diff.files[0]).len(), 2);
}

#[tokio::test]
async fn a_conflict_reads_as_a_normal_diff() {
    let sandbox = Sandbox::new();
    sandbox.git(["switch", "-qc", "other"]);
    sandbox.write("a.txt", "theirs\n");
    sandbox.commit_all("theirs");
    sandbox.git(["switch", "-q", "main"]);
    sandbox.write("a.txt", "ours\n");
    sandbox.commit_all("ours");
    assert!(!try_git(&sandbox.path, ["merge", "other"]).0);
    let diff = uncommitted(&sandbox).await;
    assert_eq!(diff.files.len(), 1);
    let texts: Vec<_> = lines(&diff.files[0]).iter().map(|line| line.3).collect();
    assert_eq!(
        texts,
        ["<<<<<<< HEAD", "ours", "=======", "theirs", ">>>>>>> other"]
    );
    assert_eq!((diff.files[0].additions, diff.files[0].deletions), (4, 0));
}

#[tokio::test]
async fn compares_with_the_right_commit() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repo().await;
    let first = sandbox.git(["rev-parse", "HEAD"]);
    let root = repo
        .diff(&Compare::Commit { sha: first.clone() }, false)
        .await
        .unwrap();
    assert_eq!(root.totals(), (2, 4, 0));

    sandbox.git(["switch", "-qc", "feat"]);
    sandbox.write("mine", "x\n");
    sandbox.commit_all("mine");
    sandbox.git(["switch", "-q", "main"]);
    sandbox.write("theirs", "x\n");
    sandbox.commit_all("theirs");
    sandbox.git(["switch", "-q", "feat"]);
    sandbox.write("new", "x\n");
    let names = |diff: Diff| {
        diff.files
            .into_iter()
            .map(|file| file.path)
            .collect::<Vec<_>>()
    };
    let since = |base: &str| Compare::Since { base: base.into() };
    assert_eq!(
        names(repo.diff(&since("main"), false).await.unwrap()),
        ["mine", "new"]
    );

    // A local base left behind by its remote does not bring other people's work in.
    sandbox.git(["remote", "add", "origin", "/nowhere"]);
    sandbox.git(["update-ref", "refs/remotes/origin/main", "main"]);
    sandbox.git(["branch", "-q", "-f", "main", &first]);
    sandbox.git(["merge", "-q", "origin/main"]);
    assert_eq!(
        names(repo.diff(&since("main"), false).await.unwrap()),
        ["mine", "new"]
    );
    sandbox.git(["branch", "-qD", "main"]);
    assert_eq!(
        names(repo.diff(&since("main"), false).await.unwrap()),
        ["mine", "new"]
    );

    assert!(refused(repo.diff(&since("nope"), false).await).contains("does not exist"));
    for sha in ["", "--output=x", "nope"] {
        refused(repo.diff(&Compare::Commit { sha: sha.into() }, false).await);
    }
    sandbox.git(["checkout", "-q", "--orphan", "alone"]);
    sandbox.git(["commit", "-qm", "alone"]);
    assert!(refused(repo.diff(&since("origin/main"), false).await).contains("no history"));
}

#[tokio::test]
async fn works_before_the_first_commit_and_when_clean() {
    let sandbox = Sandbox::unborn();
    assert!(uncommitted(&sandbox).await.files.is_empty());
    sandbox.write("staged", "x\n");
    sandbox.git(["add", "staged"]);
    sandbox.write("new", "x\n");
    assert_eq!(uncommitted(&sandbox).await.totals(), (2, 2, 0));
    let clean = Sandbox::new();
    assert!(uncommitted(&clean).await.files.is_empty());
    let text = clean
        .repo()
        .await
        .diff_text(&Compare::Uncommitted, 100)
        .await;
    assert_eq!(text.unwrap(), "");
}

#[tokio::test]
async fn compares_checkpoints_inside_a_subfolder() {
    let sandbox = Sandbox::new();
    let repo = open(&sandbox.path.join("dir")).await;
    repo.checkpoint(&thread(), "from").await.unwrap();
    sandbox.write("a.txt", "outside");
    sandbox.write("dir/b.txt", "changed\n");
    sandbox.write("dir/new", "x\n");
    let diff = repo.diff(&Compare::Uncommitted, false).await.unwrap();
    assert_eq!(diff.totals(), (2, 2, 1));
    repo.checkpoint(&thread(), "to").await.unwrap();
    let compare = |from: &str, to: &str| Compare::Checkpoints {
        thread: thread(),
        from: from.into(),
        to: to.into(),
    };
    let diff = repo.diff(&compare("from", "to"), false).await.unwrap();
    assert_eq!(diff.totals(), (2, 2, 1));
    assert_eq!(diff.files[0].path, "b.txt");
    assert!(
        repo.diff(&compare("to", "to"), false)
            .await
            .unwrap()
            .files
            .is_empty()
    );
    assert!(refused(repo.diff(&compare("from", "x"), false).await).contains("does not exist"));
}

#[tokio::test]
async fn large_files_are_cut_but_counted() {
    let sandbox = Sandbox::new();
    let long = "é line of text that is long enough\n".repeat(20_000);
    sandbox.write("long", &long);
    sandbox.write("one line", "x".repeat(500_000));
    sandbox.write("z", "small\n");
    let huge = fs::File::create(sandbox.path.join("huge")).unwrap();
    huge.set_len(crate::checkpoint::HUGE + 1).unwrap();
    let diff = uncommitted(&sandbox).await;
    let file = find(&diff, "long");
    assert!(file.truncated && file.additions == 20_000);
    assert!(lines(file).len() > 1000 && lines(file).len() < 20_000);
    assert!(find(&diff, "one line").truncated);
    assert!(find(&diff, "one line").hunks.is_empty());
    assert!(!find(&diff, "z").truncated);
    assert!(find(&diff, "huge").truncated);
}

/// Many untracked files, each small enough, once took gigabytes.
#[tokio::test]
async fn untracked_files_beyond_the_budget_are_counted_but_not_read() {
    let sandbox = Sandbox::new();
    let size = |name: &str, len: u64| {
        let file = fs::File::create(sandbox.path.join(name)).unwrap();
        file.set_len(len).unwrap();
    };
    let half = crate::diff::UNTRACKED_BUDGET / 2;
    sandbox.write("z note", "small\n");
    size("half 1", half - 6);
    size("half 2", half);
    let left_out = |diff: &Diff| -> Vec<String> {
        let files = diff.files.iter().filter(|file| file.truncated);
        files.map(|file| file.path.clone()).collect()
    };
    let diff = uncommitted(&sandbox).await;
    assert_eq!(diff.files.len(), 3);
    assert!(left_out(&diff).is_empty(), "exactly the budget");

    size("half 2", half + 1);
    let diff = uncommitted(&sandbox).await;
    assert_eq!(left_out(&diff), ["half 2"], "one byte more");
    assert_eq!(diff.files.len(), 3);
    assert_eq!(find(&diff, "z note").additions, 1);
    let repo = sandbox.repo().await;
    let totals = repo.diff_totals(&Compare::Uncommitted).await.unwrap();
    assert_eq!(
        (totals.files, totals.additions, totals.deletions),
        diff.totals()
    );
}

#[tokio::test]
async fn many_diffs_at_once_all_finish() {
    let sandbox = Sandbox::new();
    sandbox.write("new", "x\n");
    let repo = sandbox.repo().await;
    let bad = Compare::Commit { sha: "nope".into() };
    for _ in 0..3 {
        // A refused one gives its turn back.
        refused(repo.diff(&bad, false).await);
    }
    let one = || repo.diff_totals(&Compare::Uncommitted);
    let all = async { tokio::join!(one(), one(), one(), one(), one(), one()) };
    let all = tokio::time::timeout(std::time::Duration::from_secs(60), all).await;
    let (a, b, c, d, e, f) = all.expect("no diff waits forever");
    for totals in [a, b, c, d, e, f] {
        assert_eq!(totals.unwrap().files, 1);
    }
}

#[tokio::test]
async fn text_is_cut_on_a_line() {
    let sandbox = Sandbox::new();
    sandbox.write("a.txt", "one\ntwo\nthree\néé\n");
    let repo = sandbox.repo().await;
    let whole = repo
        .diff_text(&Compare::Uncommitted, usize::MAX)
        .await
        .unwrap();
    assert!(whole.starts_with("diff --git a/a.txt b/a.txt\n") && whole.ends_with("\n+éé\n"));
    for max in 0..=whole.len() {
        let text = repo.diff_text(&Compare::Uncommitted, max).await.unwrap();
        let expected = whole.floor_char_boundary(max);
        let expected = whole[..expected].rfind('\n').map_or(0, |at| at + 1);
        assert_eq!(text, whole[..expected], "{max}");
        // Every length is slow, so keep to those around the end.
        if max == 3 {
            break;
        }
    }
    for max in whole.len() - 8..=whole.len() {
        let text = repo.diff_text(&Compare::Uncommitted, max).await.unwrap();
        let complete = max == whole.len();
        assert_eq!(text.ends_with("+éé\n"), complete, "{max}");
        assert!(text.len() <= max && text.ends_with('\n'));
    }
}

const OUTPUT: &[u8] = b":100644 100644 1 2 M\0a\0:100644 100644 1 2 M\0b\0\
1\t1\ta\x001\t0\tb\0\0\
diff --git a/a b/a\nindex 1..2 100644\n--- a/a\n+++ b/a\n@@ -1 +1 @@ fn x\n-12\n+34\n\
diff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -0,0 +1 @@\n+56\n";

#[test]
fn limits_apply_to_a_file_then_to_all() {
    let parse = |file, total| patch::parse(OUTPUT, false, &Limits { file, total });
    let shape = |files: &[FileDiff]| {
        files
            .iter()
            .map(|file| (lines(file).len(), file.truncated))
            .collect::<Vec<_>>()
    };
    // Each line counts for its 2 bytes and a fixed 40.
    assert_eq!(shape(&parse(84, 126)), [(2, false), (1, false)]);
    assert_eq!(shape(&parse(83, 126)), [(1, true), (1, false)]);
    assert_eq!(shape(&parse(84, 125)), [(2, false), (0, true)]);
    assert_eq!(shape(&parse(0, 0)), [(0, true), (0, true)]);
    let files = parse(84, 126);
    assert_eq!(files[0].hunks[0].header, "fn x");
    assert_eq!(files[1].hunks[0].old_start, 0);
}

#[test]
fn an_output_cut_anywhere_is_read_as_far_as_it_goes() {
    for end in 0..OUTPUT.len() {
        let files = patch::parse(&OUTPUT[..end], true, &Limits::DEFAULT);
        assert!(files.iter().skip(1).all(|file| file.truncated));
        for line in files.iter().flat_map(lines) {
            assert_eq!(line.3.len(), 2, "a cut line is dropped");
        }
    }
    assert!(patch::parse(b"", false, &Limits::DEFAULT).is_empty());
    assert!(patch::parse(b"garbage\n@@ -x +y @@\n+1\n", false, &Limits::DEFAULT).is_empty());
}
