use super::github::{VIEW, on_github, with_gh};
use super::*;
use crate::{Update, Watch};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn names(page: &BranchPage) -> Vec<&str> {
    page.branches.iter().map(|b| b.name.as_str()).collect()
}

/// Five local branches besides `main`.
fn many() -> Sandbox {
    let sandbox = Sandbox::new();
    for name in ["a-one", "b-two", "c-three", "d-four", "e-five"] {
        sandbox.git(["switch", "-qc", name, "main"]);
        sandbox.write(format!("{name}.txt"), "x\n");
        sandbox.commit_all(name);
    }
    sandbox.git(["switch", "-q", "c-three"]);
    sandbox
}

#[tokio::test]
async fn pages_start_with_the_current_and_default_branches() {
    let sandbox = many();
    let repo = sandbox.repo().await;
    let page = repo.branch_page("", None, 0).await.unwrap();
    assert_eq!(page.total, 6);
    assert_eq!(page.next_cursor, None);
    assert_eq!(&names(&page)[..2], ["c-three", "main"]);
    assert!(page.branches[0].current && !page.branches[0].default);
    assert!(page.branches[1].default && !page.branches[1].current);
    assert!(page.branches.iter().all(|branch| branch.pr.is_none()));
}

#[tokio::test]
async fn pages_follow_their_cursor_without_gaps_or_repeats() {
    let sandbox = many();
    let repo = sandbox.repo().await;
    let mut seen = Vec::new();
    let mut cursor = None;
    let mut pages = 0;
    loop {
        let page = repo.branch_page("", cursor.as_deref(), 2).await.unwrap();
        pages += 1;
        assert!(page.branches.len() <= 2);
        seen.extend(page.branches.iter().map(|branch| branch.name.clone()));
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(pages, 3);
    let all = repo.branch_page("", None, 0).await.unwrap();
    assert_eq!(seen, names(&all));

    // One element, exactly the limit, and one past the end.
    let one = repo.branch_page("", None, 1).await.unwrap();
    assert_eq!(
        (one.branches.len(), one.next_cursor.as_deref()),
        (1, Some("1"))
    );
    let exact = repo.branch_page("", None, 6).await.unwrap();
    assert_eq!((exact.branches.len(), exact.next_cursor), (6, None));
    let past = repo.branch_page("", Some("6"), 2).await.unwrap();
    assert!(past.branches.is_empty() && past.next_cursor.is_none());
    let far = repo
        .branch_page("", Some("99999999999999999999999"), 2)
        .await;
    assert!(far.is_err());
}

#[tokio::test]
async fn a_cursor_that_is_not_ours_is_refused_and_the_size_is_bounded() {
    let sandbox = many();
    let repo = sandbox.repo().await;
    for cursor in ["", "x", "-1", "1.5", " 1"] {
        let error = repo.branch_page("", Some(cursor), 2).await;
        assert!(refused(error).contains("not valid"), "{cursor:?}");
    }
    let huge = repo.branch_page("", None, u32::MAX).await.unwrap();
    assert_eq!(huge.branches.len(), 6);
}

#[tokio::test]
async fn a_query_keeps_matching_names_only_whatever_their_case() {
    let sandbox = many();
    let repo = sandbox.repo().await;
    let page = repo.branch_page("  THR", None, 0).await.unwrap();
    assert_eq!((names(&page), page.total), (vec!["c-three"], 1));
    let none = repo.branch_page("zzz", None, 0).await.unwrap();
    assert_eq!((none.branches.len(), none.total), (0, 0));
    let multi = repo.branch_page("é", None, 0).await.unwrap();
    assert_eq!(multi.total, 0);
}

#[tokio::test]
async fn remote_branches_are_listed_and_the_remote_default_is_marked() {
    let (sandbox, other) = shared_pair();
    git(&other, ["switch", "-qc", "feat/theirs"]);
    git(&other, ["push", "-q", "-u", "origin", "feat/theirs"]);
    sandbox.git(["fetch", "-q"]);
    let repo = sandbox.repo().await;
    let page = repo.branch_page("", None, 0).await.unwrap();
    assert_eq!(names(&page), ["main", "origin/feat/theirs"]);
    assert!(page.branches[1].remote && !page.branches[1].default);
    let found = repo.branch_page("theirs", None, 0).await.unwrap();
    assert_eq!(names(&found), ["origin/feat/theirs"]);
}

#[tokio::test]
async fn open_pull_requests_are_attached_by_head_branch() {
    let sandbox = many();
    on_github(&sandbox);
    let list = r#"cat <<'END'
[{"number":4,"headRefName":"b-two","isDraft":true},{"number":9,"headRefName":"c-three","isDraft":false}]
END"#;
    let repo = with_gh(&sandbox, list).await;
    let page = repo.branch_page("", None, 0).await.unwrap();
    let pr = |name: &str| {
        page.branches
            .iter()
            .find(|branch| branch.name == name)
            .and_then(|branch| branch.pr)
    };
    assert_eq!(
        pr("c-three"),
        Some(BranchPr {
            number: 9,
            state: PrState::Open
        })
    );
    assert_eq!(
        pr("b-two"),
        Some(BranchPr {
            number: 4,
            state: PrState::Draft
        })
    );
    assert_eq!(pr("main"), None);
}

#[tokio::test]
async fn a_missing_or_failing_gh_never_fails_the_list() {
    // One folder each: the open pull requests are remembered per folder.
    for body in ["exit 4", "echo nonsense", "echo '['"] {
        let sandbox = many();
        on_github(&sandbox);
        let repo = with_gh(&sandbox, body).await;
        let page = repo.branch_page("", None, 0).await.unwrap();
        assert_eq!(page.total, 6, "{body}");
        assert!(page.branches.iter().all(|branch| branch.pr.is_none()));
    }
    let sandbox = many();
    on_github(&sandbox);
    let missing = sandbox.repo().await.with_gh(&sandbox.outside("no-gh"));
    assert_eq!(missing.branch_page("", None, 0).await.unwrap().total, 6);
}

#[tokio::test]
async fn a_remote_start_fetches_the_tip_of_the_branch() {
    let (sandbox, other) = shared_pair();
    git(&other, ["switch", "-qc", "feat"]);
    fs::write(other.join("f.txt"), "f\n").unwrap();
    git(&other, ["add", "-A"]);
    git(&other, ["commit", "-qm", "f"]);
    git(&other, ["push", "-q", "-u", "origin", "feat"]);
    let repo = sandbox.repo().await;
    // Not fetched yet: the repository does not know the branch.
    assert!(!sandbox.git(["branch", "-r"]).contains("feat"));
    assert_eq!(
        repo.fetch_remote_branch("feat").await.unwrap(),
        "origin/feat"
    );
    assert!(sandbox.git(["branch", "-r"]).contains("origin/feat"));
    // Again, spelled with the remote, after the remote moved on.
    fs::write(other.join("g.txt"), "g\n").unwrap();
    git(&other, ["add", "-A"]);
    git(&other, ["commit", "-qm", "g"]);
    git(&other, ["push", "-q"]);
    assert_eq!(
        repo.fetch_remote_branch("origin/feat").await.unwrap(),
        "origin/feat"
    );
    let tip = sandbox.git(["rev-parse", "origin/feat"]);
    assert_eq!(tip, git(&other, ["rev-parse", "HEAD"]));

    assert!(refused(repo.fetch_remote_branch("nope").await).contains("does not exist"));
    assert!(refused(repo.fetch_remote_branch("--upload-pack=x").await).contains("not a valid"));
    assert!(refused(repo.fetch_remote_branch("").await).contains("not a valid"));
    let lonely = Sandbox::new();
    let error = lonely.repo().await.fetch_remote_branch("main").await;
    assert!(refused(error).contains("no remote"));
}

fn shared_pair() -> (Sandbox, PathBuf) {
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

#[tokio::test]
async fn the_status_tells_how_far_the_branch_is_from_the_default_one() {
    let (sandbox, _other) = shared_pair();
    sandbox.git(["fetch", "-q"]);
    let repo = sandbox.repo().await;
    let status = repo.status().await.unwrap();
    assert_eq!(status.default_branch.as_deref(), Some("main"));
    assert_eq!(status.ahead_of_default, 0);
    sandbox.git(["switch", "-qc", "feat"]);
    for name in ["x", "y"] {
        sandbox.write(name, name);
        sandbox.commit_all(name);
    }
    let status = repo.status().await.unwrap();
    assert_eq!(status.ahead_of_default, 2);
    assert_eq!(status.host, GitHost::Other);
    assert_eq!(status.pr, None);
}

#[tokio::test]
async fn the_status_knows_the_host_and_the_pull_request_that_was_read() {
    let sandbox = Sandbox::new();
    on_github(&sandbox);
    sandbox.git(["switch", "-qc", "feat"]);
    let repo = with_gh(&sandbox, VIEW).await;
    assert_eq!(repo.status().await.unwrap().pr, None);
    repo.pull_request().await.unwrap();
    let status = repo.status().await.unwrap();
    assert_eq!(status.host, GitHost::GitHub);
    assert_eq!(status.pr.map(|pr| pr.number), Some(7));
}

#[tokio::test]
async fn a_push_tells_its_steps_and_a_stop_ends_it() {
    let (sandbox, _other) = shared_pair();
    let told = Arc::new(Mutex::new(Vec::new()));
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let sink = told.clone();
    let watch = Watch::new(
        move |update| {
            let text = match update {
                Update::Step(step) => format!("step {step}"),
                Update::Line(line) => format!("line {line}"),
            };
            sink.lock().unwrap().push(text);
        },
        stopped,
    );
    sandbox.git(["switch", "-qc", "feat"]);
    sandbox.write("n.txt", "n");
    sandbox.commit_all("n");
    let repo = sandbox.repo().await.watched(watch.clone());
    repo.push().await.unwrap();
    let told_now = told.lock().unwrap().clone();
    assert_eq!(told_now.first().map(String::as_str), Some("step Pushing"));
    assert!(
        told_now.iter().any(|text| text.starts_with("line ")),
        "{told_now:?}"
    );

    // A hook that never ends: the stop must end it, and everything below it.
    script(&sandbox.path.join(".git/hooks/pre-push"), "sleep 30");
    sandbox.write("m.txt", "m");
    sandbox.commit_all("m");
    let started = Instant::now();
    let pushing = tokio::spawn({
        let repo = repo.clone();
        async move { repo.push().await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    stop.send_replace(true);
    let result = pushing.await.unwrap();
    assert!(matches!(result, Err(GitError::Cancelled)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(20));
    // Asking again with the stop still set does not even start.
    assert!(matches!(repo.push().await, Err(GitError::Cancelled)));
}

#[tokio::test]
async fn a_stopped_clone_leaves_no_folder_and_a_refused_one_keeps_the_old_one() {
    let (sandbox, _other) = shared_pair();
    let bare = sandbox.outside("origin.git");
    let parent = sandbox.outside("projects");
    fs::create_dir(&parent).unwrap();
    let (stop, stopped) = tokio::sync::watch::channel(true);
    let watch = Watch::new(|_| {}, stopped);
    let url = format!("file://{}/", bare.display());
    let result = Repo::clone_watched(&url, &parent, watch).await;
    assert!(matches!(result, Err(GitError::Cancelled)), "{result:?}");
    assert!(!parent.join("origin").exists());
    drop(stop);

    // A folder that was there stays, whatever happens.
    fs::create_dir(parent.join("origin")).unwrap();
    fs::write(parent.join("origin/mine.txt"), "mine").unwrap();
    assert!(Repo::clone(&url, &parent).await.is_err());
    assert!(parent.join("origin/mine.txt").exists());
}
