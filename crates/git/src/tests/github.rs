use super::*;

/// A stand-in for `gh` that logs its arguments and runs `body`.
pub(super) async fn with_gh(sandbox: &Sandbox, body: &str) -> Repo {
    let program = sandbox.outside("gh");
    script(
        &program,
        &format!(
            "for arg; do printf '%s|' \"$arg\" >> '{}'; done\n{body}",
            sandbox.outside("log").display()
        ),
    );
    sandbox.repo().await.with_gh(&program)
}

pub(super) fn on_github(sandbox: &Sandbox) {
    let bare = sandbox.outside("origin.git");
    sandbox.git(["init", "-q", "--bare", bare.to_str().unwrap()]);
    sandbox.git(["remote", "add", "origin", "https://github.com/a/b.git"]);
    let key = format!("url.{}.insteadOf", bare.display());
    // Pushes stay on this machine while the address still reads as GitHub.
    sandbox.git(["config", &key, "https://github.com/a/b.git"]);
    sandbox.git(["config", "remote.origin.pushurl", "https://github.com/a/b"]);
    let push = format!("url.{}.pushInsteadOf", bare.display());
    sandbox.git(["config", &push, "never:"]);
}

pub(super) const VIEW: &str = r#"cat <<'END'
{"number":7,"url":"https://github.com/a/b/pull/7","title":"T é","state":"OPEN","isDraft":true,
"baseRefName":"main","headRefName":"feat","statusCheckRollup":null}
END"#;

#[tokio::test]
async fn reads_the_pull_request_of_the_branch() {
    let sandbox = Sandbox::new();
    assert!(
        with_gh(&sandbox, "exit 9")
            .await
            .pull_request()
            .await
            .unwrap()
            .is_none()
    );
    on_github(&sandbox);
    let found = with_gh(&sandbox, VIEW)
        .await
        .pull_request()
        .await
        .unwrap()
        .unwrap();
    assert_eq!((found.number, found.state), (7, PrState::Draft));
    assert_eq!(
        (found.title.as_str(), found.checks),
        ("T é", CheckState::None)
    );
    for silent in [
        r#"echo 'no pull requests found for branch "main"' >&2; exit 1"#,
        "echo 'none of the git remotes configured for this repository point to a known GitHub host' >&2; exit 1",
    ] {
        let repo = with_gh(&sandbox, silent).await;
        assert!(repo.pull_request().await.unwrap().is_none());
    }
    let error = with_gh(&sandbox, "printf '{\"number\":7'")
        .await
        .pull_request()
        .await;
    assert!(refused(error).contains("Unexpected answer"));
    let error = with_gh(&sandbox, "echo 'HTTP 502' >&2; exit 1")
        .await
        .pull_request()
        .await;
    assert_eq!(error.unwrap_err().to_string(), "HTTP 502");
}

#[tokio::test]
async fn explains_a_missing_or_signed_out_gh() {
    let sandbox = Sandbox::new();
    on_github(&sandbox);
    sandbox.git(["switch", "-qc", "feat"]);
    let missing = sandbox.repo().await.with_gh(&sandbox.outside("no-gh"));
    assert!(refused(missing.pull_request().await).contains("not installed"));
    let create = missing.pull_request_create("t", "", "main", false).await;
    assert!(refused(create).contains("not installed"));
    assert!(!missing.status().await.unwrap().can_open_pr);

    let signed_out = with_gh(&sandbox, "echo 'please run: gh auth login' >&2; exit 4").await;
    assert!(refused(signed_out.pull_request().await).contains("not signed in"));
    let create = signed_out.pull_request_create("t", "", "main", false).await;
    assert!(refused(create).contains("not signed in"));
    // Checked before the push.
    assert_eq!(git(&sandbox.outside("origin.git"), ["for-each-ref"]), "");
    assert!(!signed_out.status().await.unwrap().can_open_pr);
}

#[tokio::test]
async fn pushes_then_opens_a_pull_request() {
    let sandbox = Sandbox::new();
    on_github(&sandbox);
    sandbox.git(["config", "--unset", "remote.origin.pushurl"]);
    sandbox.git(["switch", "-qc", "feat"]);
    let created = format!(
        "case \"$1 $2\" in\n'auth token') echo secret;;\n'pr create') cat > '{}'; echo https://github.com/a/b/pull/7;;\n*) {VIEW}\nesac",
        sandbox.outside("body").display()
    );
    let repo = with_gh(&sandbox, &created).await;
    // The address is rewritten to a local path here, which is not GitHub.
    let local = repo.pull_request_create("t", "", "main", false).await;
    assert!(refused(local).contains("no remote on GitHub"));

    sandbox.git(["config", "remote.origin.pushurl", "https://github.com/a/b"]);
    assert!(repo.status().await.unwrap().can_open_pr);
    assert!(refused(repo.pull_request_create(" ", "", "main", false).await).contains("title"));
    assert!(
        refused(
            repo.pull_request_create("t", "", "origin/feat", false)
                .await
        )
        .contains("base branch")
    );

    // Already there, so nothing has to be sent.
    sandbox.git(["update-ref", "refs/remotes/origin/feat", "HEAD"]);
    let opened = repo
        .pull_request_create("--title é", "-- body\n", "origin/main", true)
        .await
        .unwrap();
    assert_eq!(opened.number, 7);
    assert_eq!(
        fs::read_to_string(sandbox.outside("body")).unwrap(),
        "-- body\n"
    );
    let log = fs::read_to_string(sandbox.outside("log")).unwrap();
    assert!(
        log.contains("pr|create|--body-file=-|--title=--title é|--base=main|--draft|"),
        "{log}"
    );
}

const DETAIL: &str = r#"cat <<'END'
{"number":7,"url":"https://github.com/a/b/pull/7","title":"T é","state":"OPEN","isDraft":false,
"baseRefName":"main","headRefName":"feat","author":{"login":"ana"},"body":"Why","mergeable":"MERGEABLE",
"reviewDecision":"APPROVED","statusCheckRollup":[{"name":"build","status":"COMPLETED","conclusion":"FAILURE"}],
"additions":3,"deletions":1,"changedFiles":2}
END"#;

#[tokio::test]
async fn reads_a_pull_request_in_detail() {
    let sandbox = Sandbox::new();
    on_github(&sandbox);
    sandbox.git(["switch", "-qc", "feat"]);
    let repo = with_gh(&sandbox, DETAIL).await;
    let detail = repo.pull_request_detail(None).await.unwrap().unwrap();
    assert_eq!((detail.pr.number, detail.author.as_str()), (7, "ana"));
    assert_eq!(detail.review, ReviewDecision::Approved);
    assert_eq!(detail.checks[0].status, CheckStatus::Failed);
    assert_eq!(detail.pr.checks, CheckState::Failing);
    let log = std::fs::read_to_string(sandbox.outside("log")).unwrap();
    assert!(log.starts_with("pr|view|--json|"), "{log}");

    // By number: the number is the only thing passed besides the fields.
    let again = repo.pull_request_detail(Some(12)).await.unwrap();
    assert!(again.is_some());
    let log = std::fs::read_to_string(sandbox.outside("log")).unwrap();
    assert!(log.contains("pr|view|12|--json|"), "{log}");
}

#[tokio::test]
async fn the_conversation_comes_from_the_api_and_can_do_without_it() {
    let sandbox = Sandbox::new();
    on_github(&sandbox);
    let told = r#"{"data":{"repository":{"pullRequest":{
        "comments":{"totalCount":1,"nodes":[{"author":{"__typename":"Bot","login":"ci"},"body":"é","createdAt":"2026-12-24T10:00:00Z","url":"u"}]},
        "reviews":{"totalCount":0,"nodes":[]},"reviewThreads":{"totalCount":0,"nodes":[]}}}}}"#;
    let body = format!("if [ \"$1\" = api ]; then echo '{told}'; exit; fi\n{DETAIL}");
    let repo = with_gh(&sandbox, &body).await;
    let detail = repo.pull_request_detail(Some(7)).await.unwrap().unwrap();
    assert!(detail.comments[0].bot && detail.comments.len() == 1);
    assert_eq!(detail.reviews_error, None);
    let log = std::fs::read_to_string(sandbox.outside("log")).unwrap();
    let asked = "api|graphql|--hostname|github.com|-f|owner=a|-f|name=b|-F|number=7|";
    assert!(log.contains(asked), "{log}");

    let body = format!("if [ \"$1\" = api ]; then echo 'HTTP 502' >&2; exit 1; fi\n{DETAIL}");
    let repo = with_gh(&sandbox, &body).await;
    let detail = repo.pull_request_detail(Some(7)).await.unwrap().unwrap();
    assert!(detail.comments.iter().all(|comment| !comment.bot));
    assert_eq!(detail.reviews_error.as_deref(), Some("HTTP 502"));
}

#[tokio::test]
async fn a_pull_request_that_is_not_there_is_none_and_other_failures_are_told() {
    let sandbox = Sandbox::new();
    on_github(&sandbox);
    for silent in [
        r#"echo 'no pull requests found for branch "feat"' >&2; exit 1"#,
        "echo 'Could not resolve to a PullRequest with the number of 99.' >&2; exit 1",
    ] {
        let repo = with_gh(&sandbox, silent).await;
        assert!(repo.pull_request_detail(Some(99)).await.unwrap().is_none());
    }
    let repo = with_gh(&sandbox, "echo 'HTTP 502' >&2; exit 1").await;
    let error = repo.pull_request_detail(Some(1)).await.unwrap_err();
    assert_eq!(error.to_string(), "HTTP 502");
    let repo = with_gh(&sandbox, "printf '{'").await;
    assert!(refused(repo.pull_request_detail(Some(1)).await).contains("Unexpected answer"));

    // No remote, or a detached HEAD without a number: nothing to ask `gh` about.
    let local = Sandbox::new();
    let repo = with_gh(&local, "exit 9").await;
    assert!(repo.pull_request_detail(Some(1)).await.unwrap().is_none());
    sandbox.git(["checkout", "-q", "--detach"]);
    let repo = with_gh(&sandbox, "exit 9").await;
    assert!(repo.pull_request_detail(None).await.unwrap().is_none());
}

const LISTED: &str = r#"cat <<'END'
[{"number":3,"title":"Fix é","state":"MERGED","url":"https://github.com/a/b/pull/3","headRefName":"fix","author":{"login":"bob"},"updatedAt":"2026-12-24T10:00:00Z","isDraft":false},
{"number":2,"title":"Wip","state":"OPEN","url":"https://github.com/a/b/pull/2","headRefName":"wip","author":null,"updatedAt":"bad","isDraft":true}]
END"#;

#[tokio::test]
async fn searches_pull_requests_by_text_by_number_and_by_default() {
    let sandbox = Sandbox::new();
    on_github(&sandbox);
    let repo = with_gh(&sandbox, LISTED).await;
    let found = repo.pull_requests_search("fix", 0).await.unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(
        (found[0].state, found[0].author.as_str()),
        (PrState::Merged, "bob")
    );
    assert_eq!(found[0].updated_at, Some(1_798_106_400_000));
    assert_eq!(
        (found[1].state, found[1].author.as_str()),
        (PrState::Draft, "")
    );
    assert_eq!(found[1].updated_at, None);
    let log = std::fs::read_to_string(sandbox.outside("log")).unwrap();
    assert!(
        log.contains("--limit=20|--state=all|--search=fix in:title|"),
        "{log}"
    );

    // Empty means the open ones; the limit is bounded; text cannot become an option.
    std::fs::remove_file(sandbox.outside("log")).unwrap();
    repo.pull_requests_search("  ", 1000).await.unwrap();
    repo.pull_requests_search("--author=x", 5).await.unwrap();
    let log = std::fs::read_to_string(sandbox.outside("log")).unwrap();
    assert!(log.contains("--limit=50|--state=open|"), "{log}");
    assert!(log.contains("|--search=--author=x in:title|"), "{log}");

    // A number, with or without `#`, is looked up directly: `gh` then answers with one object.
    let one = r#"cat <<'END'
{"number":12,"title":"Twelve","state":"OPEN","url":"u","headRefName":"x","author":{"login":"ana"}}
END"#;
    let repo = with_gh(&sandbox, one).await;
    for query in ["12", "#12", " 12 "] {
        let found = repo.pull_requests_search(query, 5).await.unwrap();
        assert_eq!(found.len(), 1, "{query:?}");
        assert_eq!(found[0].number, 12);
    }
    let log = std::fs::read_to_string(sandbox.outside("log")).unwrap();
    assert!(log.contains("pr|view|12|--json|"), "{log}");
}

#[tokio::test]
async fn a_search_without_remote_or_gh_is_empty_or_explained() {
    let local = Sandbox::new();
    let repo = with_gh(&local, "exit 9").await;
    assert!(repo.pull_requests_search("x", 5).await.unwrap().is_empty());
    let sandbox = Sandbox::new();
    on_github(&sandbox);
    let missing = sandbox.repo().await.with_gh(&sandbox.outside("no-gh"));
    assert!(refused(missing.pull_requests_search("x", 5).await).contains("not installed"));
    let signed_out = with_gh(
        &sandbox,
        "echo 'To get started with GitHub CLI, please run: gh auth login' >&2; exit 4",
    )
    .await;
    assert!(refused(signed_out.pull_requests_search("x", 5).await).contains("not signed in"));
}
