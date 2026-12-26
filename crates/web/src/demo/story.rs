//! Files and git of the projects the crew works on. They hold what the agents changed, and
//! nothing that contradicts it.

use super::crew::{self, Beat};
use super::*;

/// Where a line of a patch ends up, for a file nobody else describes.
const NOTE: &str = "The demo has only the lines that an agent changed.";

const LEDGER: &str = "# Ledger\n\nReads the statements of your bank and keeps the books.\n\n- CAMT.053 files of four banks, and CSV\n- one booking for each entry\n- reports for VAT and for the year\n\n```sh\ncargo run -- import statements/\n```\n";
const ATLAS: &str = "# Atlas\n\nDraws maps on the GPU, also without a connection.\n\n```sh\ncargo run --release --example first-frame\n```\n";
const HOMEPAGE: &str =
    "# Homepage\n\nOne page, `index.html`. The letters come from `letters.py`.\n";

/// The files of a project, in order.
pub fn files(project: &ProjectId) -> Vec<String> {
    let mut files: Vec<String> = crew::beats_of(project).filter_map(path_of).collect();
    files.push("README.md".into());
    files.push(match project.as_str() {
        "homepage" => "letters.py".into(),
        _ => "Cargo.toml".into(),
    });
    files.sort();
    files.dedup();
    files
}

fn path_of(beat: &Beat) -> Option<String> {
    match beat {
        Beat::Edit(path, _) | Beat::Change(path, ..) | Beat::Read(path) => Some(path.clone()),
        _ => None,
    }
}

/// The text of a file: the changed lines, where the patch says they are.
pub fn text(project: &ProjectId, path: &str) -> String {
    match (project.as_str(), path) {
        ("ledger", "README.md") => return LEDGER.into(),
        ("atlas", "README.md") => return ATLAS.into(),
        ("homepage", "README.md") => return HOMEPAGE.into(),
        ("ledger", "Cargo.toml") => {
            return "[package]\nname = \"ledger\"\nversion = \"0.4.0\"\nedition = \"2024\"\n"
                .into();
        }
        _ => {}
    }
    let note = match path.rsplit('.').next() {
        Some("toml" | "py") => format!("# {NOTE}"),
        Some("html" | "xml" | "md") => format!("<!-- {NOTE} -->"),
        _ => format!("// {NOTE}"),
    };
    let patch = crew::beats_of(project).find_map(|beat| match beat {
        Beat::Edit(known, patch) | Beat::Change(known, patch, _) if known == path => Some(patch),
        _ => None,
    });
    let Some(patch) = patch else {
        return note + "\n";
    };
    let mut lines: Vec<String> = Vec::new();
    for hunk in crew::read_patch(path, patch).hunks {
        lines.resize(hunk.new_start.saturating_sub(1) as usize, String::new());
        let kept = hunk.lines.into_iter();
        lines.extend(kept.filter(|line| line.new.is_some()).map(|line| line.text));
    }
    if let Some(first) = lines.first_mut().filter(|line| line.is_empty()) {
        *first = note;
    }
    lines.join("\n") + "\n"
}

impl Demo {
    /// What the agent of this thread says last, which is what it did.
    fn summary(&self, id: &ThreadId) -> String {
        let views = self.views.borrow();
        let items = views.get(id).into_iter().flat_map(|view| view.items.iter());
        let said = items.rev().find_map(|item| match &item.body {
            ItemBody::Assistant { text, .. } if !text.is_empty() => Some(text.clone()),
            _ => None,
        });
        said.unwrap_or_default()
    }

    pub(super) fn story_draft(&self, id: &ThreadId) -> Result<PrText, RpcError> {
        Ok(PrText {
            title: self.thread(id)?.title,
            body: self.summary(id),
        })
    }

    pub(super) fn story_pull_request(&self, now: Millis, thread: &Thread) -> Option<PrDetail> {
        let pr = thread.pull_request.clone()?;
        let (files, additions, deletions) = self.crew_diff(&thread.id).unwrap_or_default().totals();
        Some(PrDetail {
            body: self.summary(&thread.id),
            labels: Vec::new(),
            reviewers: Vec::new(),
            review: ReviewDecision::None,
            comments: Vec::new(),
            files,
            additions,
            deletions,
            ..repo::pull_request_detail(now, pr)
        })
    }

    /// The branch before anything was committed. Changed files join in [`Self::story_changes`].
    pub(super) fn story_status(thread: &Thread) -> GitStatus {
        GitStatus {
            ahead: 0,
            ahead_of_default: 0,
            files: Vec::new(),
            ..repo::git_status(thread)
        }
    }

    /// Adds the files that changed since the last look. What was committed stays away.
    pub(super) fn story_changes(&self, id: &ThreadId, git: &mut GitStatus) {
        for file in self.crew_diff(id).unwrap_or_default().files {
            if self.stage.is_new_change(id, &file.path) {
                git.files.push(FileStatus {
                    untracked: file.kind == ChangeKind::Added,
                    path: file.path,
                    old_path: None,
                    kind: file.kind,
                    conflicted: false,
                });
            }
        }
    }

    pub(super) fn story_branches(
        &self,
        now: Millis,
        project: &ProjectId,
        query: &str,
    ) -> BranchPage {
        let open = self.app.router.thread_untracked();
        let branch = |name: String, current| Branch {
            default: name == "main",
            name,
            remote: false,
            current,
            checked_out_at: None,
            committed_at: now - data::DAY,
            pr: None,
        };
        let mut branches = vec![branch("main".into(), open.is_none())];
        for thread in self
            .threads()
            .into_iter()
            .filter(|t| t.project_id == *project)
        {
            let current = open.as_ref() == Some(&thread.id);
            if let Some(name) = thread.workspace.branch.filter(|name| name != "main") {
                branches.push(branch(name, current));
            }
        }
        branches.retain(|branch| branch.name.contains(query.trim()));
        BranchPage {
            total: branches.len() as u32,
            branches,
            next_cursor: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_file_has_its_lines_where_the_patch_says() {
        let text = text(&"ledger".into(), "src/store.rs");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], format!("// {NOTE}"));
        assert_eq!(lines[7], "const MIGRATIONS: &[&str] = &[");
        assert!(!text.contains("2024"), "that is what was removed");
    }

    #[test]
    fn a_new_file_has_no_note_over_its_first_line() {
        let text = text(&"atlas".into(), "src/tiles/pack.rs");
        assert!(text.starts_with("pub struct Pack {\n"), "{text}");
    }

    #[test]
    fn every_project_lists_what_its_agents_touch() {
        let ledger = files(&"ledger".into());
        for path in ["Cargo.toml", "README.md", "src/store.rs", "CHANGELOG.md"] {
            assert!(ledger.iter().any(|file| file == path), "{path}");
        }
        assert!(!ledger.iter().any(|file| file.contains("tiles")));
        assert_eq!(
            files(&"homepage".into()),
            ["README.md", "index.html", "letters.py"]
        );
        assert_eq!(files(&"elsewhere".into()), ["Cargo.toml", "README.md"]);
    }
}
