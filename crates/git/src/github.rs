//! Pull requests through the `gh` command, which holds the GitHub credentials.

use crate::exec::{Run, failure, finish};
use crate::history::split_remote;
use crate::{GitError, Repo, Result, invalid};
use rustycrew_proto::*;
use serde::Deserialize;
use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub(crate) const FIELDS: &str =
    "number,url,title,state,isDraft,baseRefName,headRefName,statusCheckRollup";
/// The exit code of `gh` when it needs a login.
const NOT_SIGNED_IN: i32 = 4;
/// The status is read often, and signing in to `gh` is rare.
const REMEMBERED: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct View {
    number: u64,
    url: String,
    title: String,
    state: String,
    #[serde(default)]
    is_draft: bool,
    base_ref_name: String,
    head_ref_name: String,
    status_check_rollup: Option<Vec<Check>>,
}

/// A check run has a status then a conclusion; an older commit status only has a state.
#[derive(Deserialize)]
struct Check {
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
}

impl Repo {
    /// The pull request whose head is the current branch, through `gh`.
    ///
    /// `None` too when HEAD is detached or when the repository is not on GitHub.
    pub async fn pull_request(&self) -> Result<Option<PullRequest>> {
        if self.current_branch().await?.is_none() || self.remotes().await?.is_empty() {
            return Ok(None);
        }
        let run = self.gh().args(["pr", "view", "--json", FIELDS]);
        let command = run.describe();
        let output = run.output().await.map_err(explain_missing)?;
        let branch = self.current_branch().await?;
        if output.ok() {
            let found = read_view(&output.stdout)?;
            if let Some(branch) = &branch {
                self.remember_pull_request(branch, Some(&found));
            }
            return Ok(Some(found));
        }
        let nothing = [
            "no pull requests found",
            "no git remotes found",
            "none of the git remotes",
        ];
        if nothing.iter().any(|sign| output.stderr.contains(sign)) {
            if let Some(branch) = &branch {
                self.remember_pull_request(branch, None);
            }
            return Ok(None);
        }
        Err(explain(output.code, failure(command, &output)))
    }

    /// Pushes if needed, then opens it against `base`.
    pub async fn pull_request_create(
        &self,
        title: &str,
        body: &str,
        base: &str,
        draft: bool,
    ) -> Result<PullRequest> {
        let title = title.trim().to_owned();
        if title.is_empty() {
            return invalid("The pull request needs a title.");
        }
        let (repo, body, base) = (self.clone(), body.to_owned(), base.to_owned());
        finish(async move { repo.open_pull_request(title, body, base, draft).await }).await
    }

    async fn open_pull_request(
        &self,
        title: String,
        body: String,
        base: String,
        draft: bool,
    ) -> Result<PullRequest> {
        let Some(branch) = self.current_branch().await? else {
            return invalid("HEAD is detached: switch to a branch first.");
        };
        let remotes = self.remotes().await?;
        let base = split_remote(&base, &remotes).1;
        if base == branch {
            return invalid(format!(
                "`{branch}` is the base branch itself: switch to another branch first."
            ));
        }
        // Before the push, so that a missing login leaves nothing half done.
        self.require_login().await?;
        if self.needs_push(&branch).await? {
            self.push().await?;
        }
        // `=` keeps a value starting with a dash from being read as an option.
        let mut run = self
            .gh()
            .args(["pr", "create", "--body-file=-"])
            .arg(format!("--title={title}"))
            .arg(format!("--base={base}"))
            .stdin(body)
            .watched(&self.watch);
        if draft {
            run = run.arg("--draft");
        }
        self.watch.step("Opening the pull request");
        let command = run.describe();
        let output = run.output().await.map_err(explain_missing)?;
        if !output.ok() {
            return Err(explain(output.code, failure(command, &output)));
        }
        let view = match self.pull_request().await {
            Ok(Some(view)) => return Ok(view),
            Ok(None) => "not found".to_owned(),
            Err(error) => error.to_string(),
        };
        tracing::warn!(reason = view, "could not read the new pull request back");
        let printed = String::from_utf8_lossy(&output.stdout);
        let Some((url, number)) = printed.lines().rev().find_map(pull_request_url) else {
            return invalid("The pull request was opened, but `gh` did not give its address.");
        };
        Ok(PullRequest {
            number,
            url,
            title,
            state: if draft { PrState::Draft } else { PrState::Open },
            checks: CheckState::None,
            base: base.to_owned(),
            head: branch,
        })
    }

    /// Whether the remote lacks something, from what the last fetch or push said.
    async fn needs_push(&self, branch: &str) -> Result<bool> {
        let Some(remote) = self.push_remote(branch).await? else {
            return Ok(true);
        };
        let there = self
            .commit_id(&format!("refs/remotes/{remote}/{branch}"))
            .await?;
        Ok(there.is_none() || there != self.head().await?)
    }

    async fn require_login(&self) -> Result<()> {
        let host = match self.current_branch().await? {
            Some(branch) => self.github_host(&branch, &self.remotes().await?).await?,
            None => None,
        };
        let Some(host) = host else {
            return invalid("This repository has no remote on GitHub.");
        };
        if signed_in(&self.gh, &host).await? {
            Ok(())
        } else if host == "github.com" {
            Err(not_signed_in())
        } else {
            invalid(format!(
                "`gh` has no login for {host}. If it is a GitHub server, run `gh auth login --hostname {host}` on the server."
            ))
        }
    }

    /// Never fails because of `gh`: the button is just not offered.
    pub(crate) async fn can_open_pr(&self, branch: &str, remotes: &[String]) -> Result<bool> {
        type Known = HashMap<(OsString, String), (Instant, bool)>;
        static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);

        let Some(host) = self.github_host(branch, remotes).await? else {
            return Ok(false);
        };
        let key = (self.gh.clone(), host);
        let known = KNOWN
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .copied();
        if let Some((at, usable)) = known
            && at.elapsed() < REMEMBERED
        {
            return Ok(usable);
        }
        let usable = signed_in(&self.gh, &key.1).await.unwrap_or(false);
        KNOWN
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, (Instant::now(), usable));
        Ok(usable)
    }

    /// The host of the remote the branch goes to; `gh` then says whether it knows it.
    async fn github_host(&self, branch: &str, remotes: &[String]) -> Result<Option<String>> {
        let Some(remote) = self.push_remote(branch).await? else {
            return Ok(None);
        };
        let url = if remotes.contains(&remote) {
            self.git()
                .args(["remote", "get-url", "--push", "--", &remote])
                .line()
                .await?
        } else {
            remote
        };
        let Some((host, over_ssh)) = host_of(&url) else {
            return Ok(None);
        };
        if !over_ssh || host == "github.com" {
            return Ok(Some(host));
        }
        Ok(Some(self.real_ssh_host(&host).await.unwrap_or(host)))
    }

    /// Resolves an alias of `~/.ssh/config`, common with several GitHub accounts.
    async fn real_ssh_host(&self, alias: &str) -> Option<String> {
        let output = Run::new("ssh", &self.root)
            .args(["-G", "--", alias])
            .stdout()
            .await
            .ok()?;
        let host = String::from_utf8_lossy(&output)
            .lines()
            .find_map(|line| line.strip_prefix("hostname ").map(str::to_owned))?;
        // SSH over the HTTPS port.
        Some(if host == "ssh.github.com" {
            "github.com".into()
        } else {
            host
        })
    }

    pub(crate) fn gh(&self) -> Run {
        Run::new(&self.gh, &self.root)
    }
}

/// Looks for a stored login, without using the network.
async fn signed_in(gh: &OsString, host: &str) -> Result<bool> {
    let output = Run::new(gh, &std::env::temp_dir())
        .args(["auth", "token", "--hostname", host])
        .output()
        .await
        .map_err(explain_missing)?;
    Ok(output.ok())
}

/// The host of a remote address, and whether it goes through SSH. `None` for a local path.
pub(crate) fn host_of(url: &str) -> Option<(String, bool)> {
    let (over_ssh, authority) = match url.split_once("://") {
        Some(("file", _)) => return None,
        Some((scheme, rest)) => (scheme.ends_with("ssh"), rest.split('/').next()?),
        None => {
            let (host, _) = url.split_once(':')?;
            // `C:\folder` is a path for git on Windows.
            if host.contains('/') || (cfg!(windows) && host.len() == 1) {
                return None;
            }
            (true, host)
        }
    };
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?.to_ascii_lowercase();
    (!host.is_empty() && !host.starts_with('-')).then_some((host, over_ssh))
}

fn pull_request_url(line: &str) -> Option<(String, u64)> {
    let url = line.trim();
    let number = url
        .starts_with("https://")
        .then(|| url.rsplit_once("/pull/"))??;
    Some((url.to_owned(), number.1.parse().ok()?))
}

pub(crate) fn read_view(json: &[u8]) -> Result<PullRequest> {
    let view: View = serde_json::from_slice(json)
        .map_err(|error| GitError::Invalid(format!("Unexpected answer from `gh`: {error}")))?;
    Ok(PullRequest {
        number: view.number,
        url: view.url,
        title: view.title,
        state: match view.state.as_str() {
            "MERGED" => PrState::Merged,
            "CLOSED" => PrState::Closed,
            _ if view.is_draft => PrState::Draft,
            _ => PrState::Open,
        },
        checks: check_state(&view.status_check_rollup.unwrap_or_default()),
        base: view.base_ref_name,
        head: view.head_ref_name,
    })
}

/// One failure is enough to fail, and one check still running to wait.
fn check_state(checks: &[Check]) -> CheckState {
    let mut state = CheckState::None;
    for check in checks {
        let running = check
            .status
            .as_deref()
            .is_some_and(|status| status != "COMPLETED");
        let result = check
            .conclusion
            .as_deref()
            .filter(|conclusion| !conclusion.is_empty())
            .or(check.state.as_deref());
        match result {
            _ if running => state = CheckState::Pending,
            Some("SUCCESS" | "NEUTRAL" | "SKIPPED") => {
                if state == CheckState::None {
                    state = CheckState::Passing;
                }
            }
            None | Some("PENDING" | "EXPECTED") => state = CheckState::Pending,
            Some(_) => return CheckState::Failing,
        }
    }
    state
}

pub(crate) fn explain_missing(error: GitError) -> GitError {
    match error {
        GitError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => GitError::Invalid(
            "The GitHub command `gh` is not installed on the server. Get it from https://cli.github.com, then run `gh auth login`.".into(),
        ),
        error => error,
    }
}

pub(crate) fn explain(code: Option<i32>, error: GitError) -> GitError {
    let signed_out = code == Some(NOT_SIGNED_IN)
        || matches!(&error, GitError::Failed { message, .. }
            if message.contains("gh auth login") || message.contains("HTTP 401"));
    if signed_out { not_signed_in() } else { error }
}

fn not_signed_in() -> GitError {
    GitError::Invalid(
        "The GitHub command `gh` is not signed in. Run `gh auth login` on the server.".into(),
    )
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn hosts() {
        for (url, expected) in [
            ("https://github.com/a/b", Some(("github.com", false))),
            ("https://u:p@GitHub.com:443/a", Some(("github.com", false))),
            ("git@github.com:a/b.git", Some(("github.com", true))),
            ("ssh://git@h.com:22/a", Some(("h.com", true))),
            ("git+ssh://h.com/a", Some(("h.com", true))),
            ("work:a/b", Some(("work", true))),
            ("/srv/a:b", None),
            ("../x", None),
            ("file:///srv/a", None),
            ("", None),
            ("-oProxyCommand=x:y", None),
        ] {
            let host = host_of(url);
            let host = host.as_ref().map(|(host, ssh)| (host.as_str(), *ssh));
            assert_eq!(host, expected, "{url}");
        }
    }

    #[test]
    fn checks_add_up() {
        let state = |json: &str| check_state(&serde_json::from_str::<Vec<Check>>(json).unwrap());
        let passed = r#"{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"}"#;
        let running = r#"{"status":"IN_PROGRESS","conclusion":""}"#;
        let failed = r#"{"status":"COMPLETED","conclusion":"TIMED_OUT"}"#;
        let old = r#"{"__typename":"StatusContext","state":"PENDING"}"#;
        assert_eq!(state("[]"), CheckState::None);
        assert_eq!(state(&format!("[{passed}]")), CheckState::Passing);
        assert_eq!(state(&format!("[{running},{passed}]")), CheckState::Pending);
        assert_eq!(state(&format!("[{passed},{old}]")), CheckState::Pending);
        assert_eq!(
            state(&format!("[{running},{failed},{passed}]")),
            CheckState::Failing
        );
    }

    #[test]
    fn urls_of_pull_requests() {
        assert_eq!(
            pull_request_url(" https://github.com/a/b/pull/12\n"),
            Some(("https://github.com/a/b/pull/12".into(), 12))
        );
        assert_eq!(pull_request_url("https://github.com/a/b/pull/x"), None);
        assert_eq!(pull_request_url("Creating pull request"), None);
    }
}
