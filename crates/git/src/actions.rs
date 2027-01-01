//! What a person decides about a pull request: merge, comment, review, or take its branch.
//!
//! Only called for an explicit request. The API is asked directly where `gh pr` would also
//! change branches here, or merge later on its own.

use crate::conversation::place_of;
use crate::exec::{SLOW, failure, finish};
use crate::github::{FIELDS as VIEW, explain, explain_missing, read_view};
use crate::pulls::{is_missing, parse, state_of};
use crate::{Repo, Result, invalid};
use rustycrew_proto::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

const FIELDS: &str = "number,url,state,isDraft,headRefOid";
const MOVED: &str =
    "New commits arrived since you looked at this pull request. Read them, then try again.";

/// What an action has to know about its pull request right before it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    number: u64,
    url: String,
    state: String,
    #[serde(default)]
    is_draft: bool,
    head_ref_oid: String,
}

impl Target {
    fn state(&self) -> PrState {
        state_of(&self.state, self.is_draft)
    }

    fn refuse_if_moved(&self, seen: &str) -> Result<()> {
        if seen.is_empty() || seen != self.head_ref_oid {
            return invalid(MOVED);
        }
        Ok(())
    }
}

/// A text for GitHub. Spaces alone are no text.
fn checked(body: &str) -> Result<&str> {
    let body = body.trim();
    if body.chars().count() > MAX_PR_TEXT {
        return invalid(format!(
            "GitHub takes {MAX_PR_TEXT} characters at most. Shorten the text."
        ));
    }
    Ok(body)
}

impl Repo {
    async fn target(&self, number: u64) -> Result<Target> {
        let run = self
            .gh()
            .args(["pr", "view", &number.to_string(), "--json", FIELDS]);
        let command = run.describe();
        let output = run.output().await.map_err(explain_missing)?;
        if output.ok() {
            let target: Target = parse(&output.stdout)?;
            if target.number != number {
                return invalid("`gh` answered about another pull request.");
            }
            return Ok(target);
        }
        if is_missing(&output.stderr) {
            return invalid(format!("The pull request #{number} was not found."));
        }
        Err(explain(output.code, failure(command, &output)))
    }

    /// Sends `body` to `repos/<owner>/<name>/<path>`.
    async fn tell_github(
        &self,
        target: &Target,
        method: &str,
        path: &str,
        body: &Value,
    ) -> Result<Vec<u8>> {
        let Some([host, owner, name]) = place_of(&target.url) else {
            return invalid(format!(
                "{} is not the address of a pull request.",
                target.url
            ));
        };
        let run = self
            .gh()
            .args(["api", "--method", method, "--hostname", host])
            .arg(format!("repos/{owner}/{name}/{path}"))
            .args(["--input", "-"])
            .stdin(body.to_string());
        let command = run.describe();
        let output = run.output().await.map_err(explain_missing)?;
        if output.ok() {
            return Ok(output.stdout);
        }
        Err(explain(output.code, failure(command, &output)))
    }

    /// The pull request with this number, whatever branch is checked out.
    pub async fn pull_request_numbered(&self, number: u64) -> Result<PullRequest> {
        let run = self
            .gh()
            .args(["pr", "view", &number.to_string(), "--json", VIEW]);
        let command = run.describe();
        let output = run.output().await.map_err(explain_missing)?;
        if output.ok() {
            return read_view(&output.stdout);
        }
        if is_missing(&output.stderr) {
            return invalid(format!("The pull request #{number} was not found."));
        }
        Err(explain(output.code, failure(command, &output)))
    }

    /// Merges it now, if `head` is still its newest commit. Leaves every branch as it is.
    pub async fn pull_request_merge(
        &self,
        number: u64,
        method: MergeMethod,
        head: &str,
    ) -> Result<()> {
        #[derive(Deserialize)]
        struct Answer {
            #[serde(default)]
            merged: bool,
        }

        let method = match method {
            MergeMethod::Merge => "merge",
            MergeMethod::Squash => "squash",
            MergeMethod::Rebase => "rebase",
            MergeMethod::Unknown => return invalid("Choose how to merge the pull request."),
        };
        let (repo, head) = (self.clone(), head.to_owned());
        finish(async move {
            let target = repo.target(number).await?;
            match target.state() {
                PrState::Merged => return invalid("This pull request is already merged."),
                PrState::Closed => {
                    return invalid("This pull request is closed. Open it again on GitHub first.");
                }
                PrState::Draft => {
                    return invalid(
                        "This pull request is a draft. Mark it as ready on GitHub first.",
                    );
                }
                _ => target.refuse_if_moved(&head)?,
            }
            let path = format!("pulls/{number}/merge");
            // GitHub compares the commit again, for a push that lands right now.
            let body = json!({ "merge_method": method, "sha": head });
            let answer = repo.tell_github(&target, "PUT", &path, &body).await?;
            if !parse::<Answer>(&answer)?.merged {
                return invalid("GitHub did not merge the pull request.");
            }
            Ok(())
        })
        .await
    }

    pub async fn pull_request_comment(&self, number: u64, body: &str) -> Result<()> {
        let body = checked(body)?;
        if body.is_empty() {
            return invalid("Write a comment first.");
        }
        let (repo, body) = (self.clone(), json!({ "body": body }));
        finish(async move {
            let target = repo.target(number).await?;
            let path = format!("issues/{number}/comments");
            repo.tell_github(&target, "POST", &path, &body).await?;
            Ok(())
        })
        .await
    }

    /// Reviews the commit `head`, if it is still the newest one.
    pub async fn pull_request_review(
        &self,
        number: u64,
        verdict: PrVerdict,
        body: &str,
        head: &str,
    ) -> Result<()> {
        let body = checked(body)?;
        let event = match verdict {
            PrVerdict::Approve => "APPROVE",
            PrVerdict::RequestChanges if body.is_empty() => {
                return invalid("Say what has to change first.");
            }
            PrVerdict::RequestChanges => "REQUEST_CHANGES",
            PrVerdict::Unknown => return invalid("Choose what the review says."),
        };
        let review = json!({ "event": event, "body": body, "commit_id": head });
        let (repo, head) = (self.clone(), head.to_owned());
        finish(async move {
            let target = repo.target(number).await?;
            if matches!(target.state(), PrState::Merged | PrState::Closed) {
                return invalid("This pull request is no longer open, so it cannot be reviewed.");
            }
            target.refuse_if_moved(&head)?;
            let path = format!("pulls/{number}/reviews");
            repo.tell_github(&target, "POST", &path, &review).await?;
            Ok(())
        })
        .await
    }

    /// Switches this folder to the branch of a pull request, and brings it up to date. Refused
    /// with uncommitted changes: they would follow to a branch they do not belong to.
    pub async fn pull_request_checkout(&self, number: u64) -> Result<()> {
        let repo = self.clone();
        finish(async move {
            let lock = crate::checkpoint::tree_lock(&repo.top);
            let _alone = lock.write().await;
            if let Some(action) = repo.unfinished().await {
                return invalid(format!("A {action} is in progress here. Finish it first."));
            }
            if !repo.changes().await?.entries.is_empty() {
                return invalid(
                    "This folder has uncommitted changes. Commit or discard them, then try again.",
                );
            }
            repo.watch.step("Checking out the pull request");
            let run = repo
                .gh()
                .args(["pr", "checkout", &number.to_string()])
                .without_hooks(&repo.git_dir)
                .timeout(SLOW)
                .watched(&repo.watch);
            let command = run.describe();
            let output = run.output().await.map_err(explain_missing)?;
            if output.ok() {
                return Ok(());
            }
            if is_missing(&output.stderr) {
                return invalid(format!("The pull request #{number} was not found."));
            }
            Err(explain(output.code, failure(command, &output)))
        })
        .await
    }

    /// A new worktree at `path` on the branch of a pull request. Nothing stays when it fails.
    pub async fn pull_request_worktree(&self, path: &Path, number: u64) -> Result<Self> {
        let (repo, path) = (self.clone(), self.root.join(path));
        finish(async move {
            let worktree = repo.worktree_add_detached(&path).await?;
            if let Err(error) = worktree.pull_request_checkout(number).await {
                if let Err(left) = repo.worktree_remove(&path, true).await {
                    tracing::warn!(%left, "could not remove the worktree of a failed checkout");
                }
                return Err(error);
            }
            Ok(worktree)
        })
        .await
    }
}
