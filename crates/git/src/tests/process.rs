use super::*;
use crate::exec::Run;
use std::time::{Duration, Instant};

fn sh(dir: &Path, script: &str) -> Run {
    Run::new(sh_program(), dir).args(["-c", script])
}

#[tokio::test]
async fn a_missing_git_is_told_from_a_missing_folder() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("gone");
    let message = refused(Run::git(&missing).arg("status").stdout().await);
    assert!(message.contains("no longer exists"), "{message}");

    let error = Run::git(dir.path())
        .arg("status")
        .stdout()
        .await
        .unwrap_err();
    assert!(matches!(error, GitError::Failed { .. }), "{error:?}");
    // The program is looked up in the PATH given to the child.
    let error = Run::git(dir.path())
        .env("PATH", dir.path())
        .stdout()
        .await
        .unwrap_err();
    assert!(matches!(error, GitError::NoGit), "{error:?}");
}

#[tokio::test]
async fn large_input_and_output_do_not_block_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let input = vec![b'x'; 3_000_000];
    let output = sh(dir.path(), "exec cat")
        .stdin(input.clone())
        .stdout()
        .await
        .unwrap();
    assert!(output == input);
    // A child that does not read its input is not an error.
    let output = sh(dir.path(), "exit 0").stdin(input).stdout().await;
    assert!(output.unwrap().is_empty());
}

#[tokio::test]
async fn output_stops_at_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let run = |limit| sh(dir.path(), "printf 12345").limit(limit).output();
    let (under, exact, over) = (run(6).await, run(5).await, run(4).await);
    assert!(!under.unwrap().truncated);
    assert!(!exact.unwrap().truncated);
    let over = over.unwrap();
    assert!(over.truncated && over.stdout == b"1234");
    let endless = sh(dir.path(), "yes").limit(1000).output().await;
    assert_eq!(endless.unwrap().stdout.len(), 1000);
}

#[tokio::test]
async fn a_timeout_ends_the_whole_family() {
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let error = sh(dir.path(), "(sleep 1; touch survivor) & sleep 30")
        .timeout(Duration::from_millis(200))
        .stdout()
        .await
        .unwrap_err();
    assert!(matches!(error, GitError::Timeout(_)));
    assert!(started.elapsed() < Duration::from_secs(5));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(!dir.path().join("survivor").exists());
}

/// Git holds the lock of the index while the hook runs.
#[tokio::test]
async fn a_stopped_git_leaves_no_lock() {
    let sandbox = Sandbox::new();
    let hook = sandbox.path.join(".git/hooks/pre-commit");
    script(
        &hook,
        "touch \"$(git rev-parse --git-dir)/started\"; sleep 30",
    );
    sandbox.write("a.txt", "edited");
    let error = Run::git(&sandbox.path)
        .args(["commit", "-qam", "x"])
        .timeout(Duration::from_secs(3))
        .stdout()
        .await
        .unwrap_err();
    assert!(matches!(error, GitError::Timeout(_)));
    assert!(sandbox.has(".git/started"), "the hook ran");
    assert!(!sandbox.has(".git/index.lock"));
    fs::remove_file(hook).unwrap();
    sandbox.commit_all("works again");
}

#[tokio::test]
async fn a_daemon_left_behind_does_not_hold_the_result() {
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let output = sh(dir.path(), "echo done; sleep 20 &")
        .stdout()
        .await
        .unwrap();
    assert_eq!(output, b"done\n");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_child_that_dies_mid_line_is_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    let run = sh(dir.path(), "printf 'half a li'; kill -9 $$");
    let GitError::Failed { message, .. } = run.stdout().await.unwrap_err() else {
        panic!("not a failure");
    };
    assert_eq!(message, "half a li");
    let silent = sh(dir.path(), "exit 3").stdout().await.unwrap_err();
    assert!(silent.to_string().ends_with("failed with exit code 3."));
}

#[tokio::test]
async fn passwords_never_reach_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let error = sh(
        dir.path(),
        "echo 'fatal: https://me:hunter2@h/x' >&2; exit 1",
    )
    .arg("https://me:hunter2@h/x")
    .stdout()
    .await
    .unwrap_err();
    assert!(!format!("{error:?}").contains("hunter2"), "{error:?}");
    assert_eq!(error.to_string(), "https://h/x");
}

#[tokio::test]
async fn progress_lines_never_carry_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = told.clone();
    let (_stop, stopped) = tokio::sync::watch::channel(false);
    let watch = crate::Watch::new(
        move |update| {
            if let crate::Update::Line(line) = update {
                sink.lock().unwrap().push(line.to_owned());
            }
        },
        stopped,
    );
    let script = "printf 'Cloning https://user:secret@host.test/r.git\\r' >&2; \
                  printf 'fatal: https://tok@host.test/x' >&2";
    let output = sh(dir.path(), script)
        .watched(&watch)
        .output()
        .await
        .unwrap();
    let told = told.lock().unwrap().clone();
    assert_eq!(
        told,
        [
            "Cloning https://host.test/r.git",
            "fatal: https://host.test/x"
        ]
    );
    assert!(!output.stderr.contains("secret") && !output.stderr.contains("tok@"));
}
