//! What a person does to a pull request, against a stand-in for `gh`.

use super::github::{on_github, with_gh};
use super::*;

const HEAD: &str = "0123456789abcdef";

/// `gh` that knows pull request 7 in this state and keeps what it is sent in `sent`.
async fn github(sandbox: &Sandbox, state: &str, draft: bool, answer: &str) -> Repo {
    on_github(sandbox);
    let sent = sandbox.outside("sent");
    let view = format!(
        r#"{{"number":7,"url":"https://github.com/a/b/pull/7","state":"{state}","isDraft":{draft},"headRefOid":"{HEAD}"}}"#
    );
    with_gh(
        sandbox,
        &format!(
            "if [ \"$1\" = pr ]; then echo '{view}'; exit; fi\ncat > '{}'\n{answer}",
            sent.display()
        ),
    )
    .await
}

const MERGED: &str = r#"echo '{"merged":true}'"#;

fn log(sandbox: &Sandbox) -> String {
    fs::read_to_string(sandbox.outside("log")).unwrap_or_default()
}

fn sent(sandbox: &Sandbox) -> serde_json::Value {
    serde_json::from_slice(&fs::read(sandbox.outside("sent")).unwrap()).unwrap()
}

#[tokio::test]
async fn a_merge_names_the_commit_and_leaves_the_branches() {
    let sandbox = Sandbox::new();
    let repo = github(&sandbox, "OPEN", false, MERGED).await;
    let before = sandbox.state();
    repo.pull_request_merge(7, MergeMethod::Squash, HEAD)
        .await
        .unwrap();
    assert_eq!(
        sent(&sandbox),
        serde_json::json!({ "merge_method": "squash", "sha": HEAD })
    );
    let log = log(&sandbox);
    let asked = "api|--method|PUT|--hostname|github.com|repos/a/b/pulls/7/merge|--input|-|";
    assert!(log.ends_with(asked), "{log}");
    assert_eq!(sandbox.state(), before);
}

#[tokio::test]
async fn a_merge_that_makes_no_sense_never_reaches_github() {
    for (state, draft, head, why) in [
        ("MERGED", false, HEAD, "already merged"),
        ("CLOSED", false, HEAD, "closed"),
        ("OPEN", true, HEAD, "draft"),
        ("OPEN", false, "older", "New commits"),
        ("OPEN", false, "", "New commits"),
    ] {
        let sandbox = Sandbox::new();
        let repo = github(&sandbox, state, draft, MERGED).await;
        let result = repo.pull_request_merge(7, MergeMethod::Merge, head).await;
        assert!(refused(result).contains(why), "{state} {head}");
        assert!(!sandbox.outside("sent").exists(), "{state} {head}");
    }
    let sandbox = Sandbox::new();
    let repo = github(&sandbox, "OPEN", false, MERGED).await;
    let unknown = repo.pull_request_merge(7, MergeMethod::Unknown, HEAD).await;
    assert!(refused(unknown).contains("how to merge"));
    assert_eq!(log(&sandbox), "");
}

#[tokio::test]
async fn what_github_refuses_is_told_as_it_is() {
    let sandbox = Sandbox::new();
    let refusal = "echo 'gh: Pull Request is not mergeable (HTTP 405)' >&2; exit 1";
    let repo = github(&sandbox, "OPEN", false, refusal).await;
    let error = repo.pull_request_merge(7, MergeMethod::Merge, HEAD).await;
    assert!(error.unwrap_err().to_string().contains("not mergeable"));
    let sandbox = Sandbox::new();
    let repo = github(&sandbox, "OPEN", false, r#"echo '{"merged":false}'"#).await;
    let error = repo.pull_request_merge(7, MergeMethod::Merge, HEAD).await;
    assert!(refused(error).contains("did not merge"));
}

#[tokio::test]
async fn a_comment_goes_through_as_it_was_written() {
    let sandbox = Sandbox::new();
    // A merged pull request can still be discussed.
    let repo = github(&sandbox, "MERGED", false, "echo '{}'").await;
    let text = "--body é \"quoted\" $(rm) `x`\n@file";
    repo.pull_request_comment(7, &format!(" {text}\n"))
        .await
        .unwrap();
    assert_eq!(sent(&sandbox), serde_json::json!({ "body": text }));
    assert!(log(&sandbox).contains("|repos/a/b/issues/7/comments|"));
    assert!(!log(&sandbox).contains("quoted"), "not an argument");
}

#[tokio::test]
async fn texts_are_checked_before_github_is_asked() {
    let sandbox = Sandbox::new();
    let repo = github(&sandbox, "OPEN", false, "echo '{}'").await;
    for empty in ["", " \n\t"] {
        assert!(refused(repo.pull_request_comment(7, empty).await).contains("comment"));
        for (verdict, why) in [
            (PrVerdict::RequestChanges, "has to change"),
            (PrVerdict::Unknown, "what the review says"),
        ] {
            let review = repo.pull_request_review(7, verdict, empty, HEAD).await;
            assert!(refused(review).contains(why), "{verdict:?}");
        }
    }
    // Characters, not bytes.
    let most = "é".repeat(MAX_PR_TEXT);
    assert!(refused(repo.pull_request_comment(7, &format!("{most}a")).await).contains("Shorten"));
    assert_eq!(log(&sandbox), "");
    repo.pull_request_comment(7, &most).await.unwrap();
}

#[tokio::test]
async fn a_review_is_about_the_commit_that_was_read() {
    for (verdict, body, event) in [
        (PrVerdict::Approve, "", "APPROVE"),
        (PrVerdict::RequestChanges, "No", "REQUEST_CHANGES"),
    ] {
        let sandbox = Sandbox::new();
        let repo = github(&sandbox, "OPEN", true, "echo '{}'").await;
        repo.pull_request_review(7, verdict, body, HEAD)
            .await
            .unwrap();
        assert_eq!(
            sent(&sandbox),
            serde_json::json!({ "event": event, "body": body, "commit_id": HEAD })
        );
        assert!(log(&sandbox).contains("|repos/a/b/pulls/7/reviews|"));
    }
    let sandbox = Sandbox::new();
    let repo = github(&sandbox, "OPEN", false, "echo '{}'").await;
    let old = repo
        .pull_request_review(7, PrVerdict::Approve, "", "old")
        .await;
    assert!(refused(old).contains("New commits"));
    let sandbox = Sandbox::new();
    let repo = github(&sandbox, "CLOSED", false, "echo '{}'").await;
    let closed = repo
        .pull_request_review(7, PrVerdict::Approve, "", HEAD)
        .await;
    assert!(refused(closed).contains("no longer open"));
}

#[tokio::test]
async fn actions_explain_a_missing_login_and_a_missing_pull_request() {
    for (body, why) in [
        ("echo 'gh auth login' >&2; exit 4", "not signed in"),
        (
            "echo 'Could not resolve to a PullRequest with the number of 7.' >&2; exit 1",
            "#7 was not found",
        ),
    ] {
        let sandbox = Sandbox::new();
        on_github(&sandbox);
        let repo = with_gh(&sandbox, body).await;
        let merge = repo.pull_request_merge(7, MergeMethod::Merge, HEAD).await;
        assert!(refused(merge).contains(why));
        assert!(refused(repo.pull_request_comment(7, "a").await).contains(why));
        assert!(refused(repo.pull_request_checkout(7).await).contains(why));
    }
    let sandbox = Sandbox::new();
    let missing = sandbox.repo().await.with_gh(&sandbox.outside("no-gh"));
    let merge = missing
        .pull_request_merge(7, MergeMethod::Merge, HEAD)
        .await;
    assert!(refused(merge).contains("not installed"));
}

/// What `gh pr checkout` does here: a branch of that name.
const CHECKOUT: &str = "git switch -q -c theirs";

#[tokio::test]
async fn a_checkout_wants_a_clean_folder() {
    let sandbox = Sandbox::new();
    let repo = with_gh(&sandbox, CHECKOUT).await;
    sandbox.write("new é.txt", "mine");
    assert!(refused(repo.pull_request_checkout(7).await).contains("uncommitted changes"));
    assert_eq!(log(&sandbox), "");
    sandbox.remove("new é.txt");
    repo.pull_request_checkout(7).await.unwrap();
    assert_eq!(log(&sandbox), "pr|checkout|7|");
    let branch = repo.current_branch().await.unwrap();
    assert_eq!(branch.as_deref(), Some("theirs"));
}

/// Hooks in `folder` that leave their name in the file `bitten`.
fn biting_hooks(sandbox: &Sandbox, folder: &Path) -> PathBuf {
    let mark = sandbox.outside("bitten");
    fs::create_dir_all(folder).unwrap();
    for hook in [
        "post-checkout",
        "post-merge",
        "reference-transaction",
        "post-index-change",
    ] {
        script(
            &folder.join(hook),
            &format!("echo {hook} >> '{}'", mark.display()),
        );
    }
    mark
}

/// What ran since the last call.
fn bites(mark: &Path) -> String {
    let bites = fs::read_to_string(mark).unwrap_or_default();
    let _ = fs::remove_file(mark);
    bites
}

/// On the branch `theirs`, which brings its own hooks.
fn on_their_branch(hooks_path: &str) -> (Sandbox, PathBuf) {
    let sandbox = Sandbox::new();
    sandbox.git(["switch", "-q", "-c", "theirs"]);
    let mark = biting_hooks(&sandbox, &sandbox.path.join("hooks"));
    sandbox.commit_all("hooks");
    sandbox.git(["config", "core.hooksPath", hooks_path]);
    (sandbox, mark)
}

#[tokio::test]
async fn the_hooks_of_a_pull_request_stay_off_after_its_checkout() {
    for is_absolute in [false, true] {
        let (sandbox, mark) = on_their_branch("hooks");
        if is_absolute {
            let path = sandbox.path.join("hooks");
            sandbox.git(["config", "core.hooksPath", path.to_str().unwrap()]);
        }
        let repo = with_gh(&sandbox, "git switch -q --detach theirs").await;
        // The trap works: git alone runs them.
        sandbox.git(["switch", "-q", "main"]);
        sandbox.git(["switch", "-q", "theirs"]);
        assert!(bites(&mark).contains("post-checkout"));

        repo.switch("main", false).await.unwrap();
        assert_eq!(bites(&mark), "", "away");
        repo.switch("theirs", false).await.unwrap();
        assert_eq!(bites(&mark), "", "back");
        repo.switch("mine", true).await.unwrap();
        assert_eq!(bites(&mark), "", "new branch");

        let second = sandbox.outside("pr-8");
        repo.pull_request_worktree(&second, 8).await.unwrap();
        assert_eq!(bites(&mark), "", "second worktree");
        assert!(second.join("hooks/post-checkout").exists());

        // From a folder without them, on a branch that has them.
        repo.switch("main", false).await.unwrap();
        let third = sandbox.outside("third");
        repo.worktree_add(&third, "third", "theirs").await.unwrap();
        assert_eq!(bites(&mark), "", "worktree on their branch");
        assert!(third.join("hooks/post-checkout").exists());
        // And the other way round.
        let fourth = sandbox.outside("fourth");
        let inside = open(&third).await;
        inside
            .worktree_add(&fourth, "fourth", "main")
            .await
            .unwrap();
        assert_eq!(bites(&mark), "", "worktree made from their branch");
        assert!(!fourth.join("hooks").exists());
        // The branch of a failed worktree is removed from there too.
        fs::write(fourth.join("a.txt"), "mine").unwrap();
        assert!(inside.worktree_add(&fourth, "fifth", "main").await.is_err());
        assert_eq!(bites(&mark), "", "failed worktree");
        assert!(!inside.has_branch("fifth").await.unwrap());
    }
}

#[tokio::test]
async fn pulling_the_branch_of_a_pull_request_runs_none_of_its_hooks() {
    let (sandbox, mark) = on_their_branch("hooks");
    let remote = sandbox.outside("remote.git");
    let remote = remote.to_str().unwrap();
    sandbox.git(["commit", "-q", "--allow-empty", "-m", "newer"]);
    sandbox.git(["clone", "-q", "--bare", ".", remote]);
    sandbox.git(["remote", "add", "origin", remote]);
    sandbox.git(["reset", "-q", "--hard", "HEAD~1"]);
    sandbox.git(["config", "branch.theirs.remote", "origin"]);
    sandbox.git(["config", "branch.theirs.merge", "refs/heads/theirs"]);
    assert_ne!(bites(&mark), "");
    let repo = sandbox.repo().await;
    repo.fetch_remote_branch("main").await.unwrap();
    assert_eq!(bites(&mark), "", "fetch");
    repo.pull().await.unwrap();
    assert_eq!(bites(&mark), "", "pull");
    assert_eq!(sandbox.git(["log", "-1", "--format=%s"]), "newer");
}

#[tokio::test]
async fn the_plain_hooks_of_the_git_folder_still_run() {
    let sandbox = Sandbox::new();
    sandbox.git(["branch", "other"]);
    let mark = biting_hooks(&sandbox, &sandbox.path.join(".git/hooks"));
    let repo = with_gh(&sandbox, "git switch -q --detach other").await;
    repo.switch("other", false).await.unwrap();
    assert!(bites(&mark).contains("post-checkout"), "switch");
    let path = sandbox.outside("w");
    let worktree = repo.worktree_add(&path, "w", "main").await.unwrap();
    assert!(bites(&mark).contains("post-checkout"), "add");
    worktree.switch("main", false).await.unwrap();
    assert!(bites(&mark).contains("post-checkout"), "linked");
    // Except for the work of somebody else.
    let theirs = sandbox.outside("pr-7");
    repo.pull_request_worktree(&theirs, 7).await.unwrap();
    assert_eq!(bites(&mark), "");

    // A folder chosen by a setting stays off, wherever it is.
    let outside = sandbox.outside("my hooks é");
    biting_hooks(&sandbox, &outside);
    sandbox.git(["config", "core.hooksPath", outside.to_str().unwrap()]);
    repo.switch("new", true).await.unwrap();
    assert_eq!(bites(&mark), "", "setting");
}

#[cfg(unix)]
#[tokio::test]
async fn hooks_behind_a_symlink_stay_off() {
    use std::os::unix::fs::symlink;
    // The branch `theirs` has `hooks`, `main` has not: from there the links lead nowhere.
    for is_folder in [false, true] {
        let (sandbox, mark) = on_their_branch("hooks");
        sandbox.git(["config", "--unset", "core.hooksPath"]);
        let usual = sandbox.path.join(".git/hooks");
        fs::remove_dir_all(&usual).unwrap();
        if is_folder {
            symlink("../hooks", &usual).unwrap();
        } else {
            fs::create_dir(&usual).unwrap();
            symlink("../../hooks/post-checkout", usual.join("post-checkout")).unwrap();
        }
        // The trap works: git alone follows the link, also when it led nowhere before.
        sandbox.git(["switch", "-q", "main"]);
        bites(&mark);
        assert!(!usual.join("post-checkout").exists());
        sandbox.git(["switch", "-q", "theirs"]);
        assert!(bites(&mark).contains("post-checkout"), "{is_folder}");

        let repo = sandbox.repo().await;
        repo.switch("main", false).await.unwrap();
        assert_eq!(bites(&mark), "", "link to a file or folder, {is_folder}");
        repo.switch("theirs", false).await.unwrap();
        assert_eq!(bites(&mark), "", "dangling link, {is_folder}");
        let path = sandbox.outside("w");
        repo.worktree_add(&path, "w", "main").await.unwrap();
        assert_eq!(bites(&mark), "", "worktree, {is_folder}");
    }
}

#[tokio::test]
async fn a_branch_cannot_run_its_own_hooks_while_it_is_checked_out() {
    let sandbox = Sandbox::new();
    sandbox.git(["config", "core.hooksPath", "hooks"]);
    sandbox.git(["switch", "-q", "-c", "theirs"]);
    let mark = biting_hooks(&sandbox, &sandbox.path.join("hooks"));
    sandbox.commit_all("hooks");
    sandbox.git(["switch", "-q", "main"]);
    // The trap works: git alone runs the hook of the branch it switches to.
    sandbox.git(["switch", "-q", "theirs"]);
    assert!(mark.exists());
    sandbox.git(["switch", "-q", "main"]);
    fs::remove_file(&mark).unwrap();

    let repo = with_gh(&sandbox, "git switch -q theirs && git branch more").await;
    repo.pull_request_checkout(7).await.unwrap();
    let branch = repo.current_branch().await.unwrap();
    assert_eq!(branch.as_deref(), Some("theirs"));
    assert!(!mark.exists(), "{}", fs::read_to_string(&mark).unwrap());

    sandbox.git(["switch", "-q", "main"]);
    let _ = fs::remove_file(&mark);
    let repo = with_gh(&sandbox, "git switch -q theirs").await;
    let path = sandbox.outside("pr-7");
    repo.pull_request_worktree(&path, 7).await.unwrap();
    assert!(path.join("hooks/post-checkout").exists());
    assert!(!mark.exists(), "{}", fs::read_to_string(&mark).unwrap());
}

#[tokio::test]
async fn a_worktree_for_a_pull_request_stays_only_when_it_worked() {
    let sandbox = Sandbox::new();
    let (path, before) = (sandbox.outside("pr-7"), sandbox.state());
    let refusing = with_gh(&sandbox, "echo 'HTTP 502' >&2; exit 1").await;
    assert!(refusing.pull_request_worktree(&path, 7).await.is_err());
    assert!(!path.exists());
    assert!(!sandbox.git(["worktree", "list"]).contains("pr-7"));
    assert_eq!(sandbox.state(), before);

    let repo = with_gh(&sandbox, CHECKOUT).await;
    let worktree = repo.pull_request_worktree(&path, 7).await.unwrap();
    let branch = worktree.current_branch().await.unwrap();
    assert_eq!(branch.as_deref(), Some("theirs"));
    // The folder of the project did not move.
    assert_eq!(sandbox.git(["branch", "--show-current"]), "main");

    let empty = Sandbox::unborn();
    let repo = with_gh(&empty, CHECKOUT).await;
    let none = repo.pull_request_worktree(&empty.outside("x"), 7).await;
    assert!(refused(none).contains("no commit"));
}
