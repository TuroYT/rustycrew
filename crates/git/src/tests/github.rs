use super::*;

/// A stand-in for `gh` that logs its arguments and runs `body`.
async fn with_gh(sandbox: &Sandbox, body: &str) -> Repo {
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

fn on_github(sandbox: &Sandbox) {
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

const VIEW: &str = r#"cat <<'END'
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
