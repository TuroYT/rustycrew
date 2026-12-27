//! Texts for commits and pull requests: the prompt for the writer agent, a clean reading
//! of its answer, and a plain text made from the changed files when there is no writer.

use crate::util::first_chars;
use rustycrew_proto::{rpc::PrText, *};
use std::fmt::Write;

/// How much of a diff the writer sees.
pub const DIFF_BYTES: usize = 24_000;
const SUBJECT_CHARS: usize = 72;
const TITLE_CHARS: usize = 100;
/// What the engine calls a thread nobody wrote in yet.
const UNTITLED: &str = "New thread";
/// Files named in a body or in the status part of a prompt.
const LISTED_FILES: usize = 20;

/// Whether a message begins like one of the prompts here: agents keep those conversations too.
pub fn is_prompt(message: &str) -> bool {
    [
        "Write a git commit message for",
        "Write the title and the description of a pull request",
        "Write a title for a conversation with a coding agent",
        "Write a title for the conversation with a coding agent",
    ]
    .iter()
    .any(|start| message.starts_with(start))
}

pub fn commit_prompt(instructions: &str, files: &[FileStatus], diff: &str) -> String {
    let mut prompt = String::from(
        "Write a git commit message for the changes below. \
         The first line is a summary of at most 72 characters in the imperative mood, without a final period. \
         Add a blank line and a short body only when the reason for the change is not obvious. \
         Do not use any tool. Reply with the message only, without quotes or code fences.\n",
    );
    add_instructions(&mut prompt, instructions);
    let _ = write!(prompt, "\n<files>\n");
    for file in files.iter().take(LISTED_FILES) {
        let _ = writeln!(prompt, "{}", describe(file));
    }
    if files.len() > LISTED_FILES {
        let _ = writeln!(prompt, "and {} more", files.len() - LISTED_FILES);
    }
    let _ = write!(prompt, "</files>\n\n<diff>\n{diff}\n</diff>");
    prompt
}

pub fn pull_request_prompt(
    instructions: &str,
    branch: &str,
    base: &str,
    thread_title: &str,
    diff: &str,
) -> String {
    let mut prompt = format!(
        "Write the title and the description of a pull request that merges `{branch}` into `{base}`. \
         The first line is the title, at most 100 characters, without a final period. \
         Then a blank line, then a description in Markdown: what changed and why, in a few short paragraphs or bullets. \
         Do not use any tool. Reply with the text only, without code fences around it.\n"
    );
    add_instructions(&mut prompt, instructions);
    let _ = write!(
        prompt,
        "\nThe conversation that produced these changes was called “{thread_title}”.\n\n<diff>\n{diff}\n</diff>"
    );
    prompt
}

fn add_instructions(prompt: &mut String, instructions: &str) {
    let instructions = instructions.trim();
    if !instructions.is_empty() {
        let _ = write!(
            prompt,
            "\nFollow these instructions from the user:\n{instructions}\n"
        );
    }
}

/// The message in an answer, or `None` when the agent said nothing usable.
pub fn commit_message(answer: &str) -> Option<String> {
    let text = unwrap_answer(answer);
    let mut lines = text.lines();
    let subject = lines.next().map(clean_subject).filter(|s| !s.is_empty())?;
    let body: Vec<&str> = lines.collect();
    let body = body.join("\n");
    let body = body.trim();
    Some(if body.is_empty() {
        subject
    } else {
        format!("{subject}\n\n{body}")
    })
}

pub fn pull_request_text(answer: &str) -> Option<PrText> {
    let text = unwrap_answer(answer);
    let mut lines = text.lines();
    let title = lines.next()?;
    let title = title.trim().trim_start_matches('#');
    let title = clean_title(title);
    if title.is_empty() {
        return None;
    }
    let body: Vec<&str> = lines.collect();
    let body = body.join("\n");
    let body = body.trim();
    let body = strip_label(body, &["Description:", "Body:"]).trim();
    Some(PrText {
        title: first_chars(&title, TITLE_CHARS).trim().to_owned(),
        body: body.to_owned(),
    })
}

/// The text without a code fence around it and without leading blank lines or a label.
fn unwrap_answer(answer: &str) -> String {
    let mut text = answer.trim();
    if let Some(inner) = text.strip_prefix("```") {
        // The rest of the first line names the language.
        let inner = inner.split_once('\n').map_or("", |(_, rest)| rest);
        text = inner.trim_end().strip_suffix("```").unwrap_or(inner).trim();
    }
    text.to_owned()
}

fn clean_subject(line: &str) -> String {
    let line = strip_label(line.trim(), &["Commit message:", "Subject:", "Title:"]);
    let line = clean_title(line);
    first_chars(&line, SUBJECT_CHARS).trim_end().to_owned()
}

fn clean_title(line: &str) -> String {
    let line = strip_label(line.trim(), &["Title:"]);
    let quotes = ['"', '\'', '`', '“', '”', '«', '»'];
    line.trim()
        .trim_matches(|c| quotes.contains(&c))
        .trim()
        .to_owned()
}

fn strip_label<'a>(text: &'a str, labels: &[&str]) -> &'a str {
    for label in labels {
        let head = text.get(..label.len());
        if head.is_some_and(|head| head.eq_ignore_ascii_case(label)) {
            return text[label.len()..].trim_start();
        }
    }
    text
}

fn describe(file: &FileStatus) -> String {
    let what = match file.kind {
        ChangeKind::Added => "added",
        ChangeKind::Modified => "modified",
        ChangeKind::Deleted => "deleted",
        ChangeKind::Renamed => "renamed",
    };
    match &file.old_path {
        Some(old) => format!("{what}: {old} -> {}", file.path),
        None => format!("{what}: {}", file.path),
    }
}

/// A commit message made only of what changed.
pub fn heuristic_commit(files: &[FileStatus]) -> String {
    let subject = match files {
        [] => "Update files".to_owned(),
        [file] => match (&file.old_path, file.kind) {
            (Some(old), _) => format!("Rename {old} to {}", file.path),
            (None, ChangeKind::Added) => format!("Add {}", file.path),
            (None, ChangeKind::Deleted) => format!("Remove {}", file.path),
            (None, _) => format!("Update {}", file.path),
        },
        many => many_files(many),
    };
    let subject = first_chars(&subject, SUBJECT_CHARS).trim_end().to_owned();
    if files.len() < 2 {
        return subject;
    }
    let mut body = String::new();
    for file in files.iter().take(LISTED_FILES) {
        let _ = writeln!(body, "- {}", describe(file));
    }
    if files.len() > LISTED_FILES {
        let _ = writeln!(body, "- and {} more", files.len() - LISTED_FILES);
    }
    format!("{subject}\n\n{}", body.trim_end())
}

fn many_files(files: &[FileStatus]) -> String {
    let count = files.len();
    let same = files.iter().all(|file| file.kind == files[0].kind);
    let verb = match files[0].kind {
        ChangeKind::Added if same => "Add",
        ChangeKind::Deleted if same => "Remove",
        _ => "Update",
    };
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    match common_folder(&paths) {
        Some(folder) => format!("{verb} {count} files in {folder}"),
        None => format!("{verb} {count} files"),
    }
}

/// The folder every path is in, when there is one.
fn common_folder<'a>(paths: &[&'a str]) -> Option<&'a str> {
    let first = paths.first()?;
    let mut end = first.rfind('/')?;
    let mut prefix = &first[..end];
    for path in &paths[1..] {
        while !(path.starts_with(prefix) && path[prefix.len()..].starts_with('/')) {
            end = prefix.rfind('/')?;
            prefix = &prefix[..end];
        }
    }
    Some(prefix)
}

/// A title and description made of the branch and the files it changes.
pub fn heuristic_pull_request(thread_title: &str, branch: &str, diff: &Diff) -> PrText {
    let title = thread_title.trim();
    let title = if title.is_empty() || title == UNTITLED {
        title_from_branch(branch)
    } else {
        title.to_owned()
    };
    let (files, added, removed) = diff.totals();
    let mut body = String::new();
    if files == 0 {
        body.push_str("No file changes yet.");
    } else {
        let _ = writeln!(
            body,
            "## Changes\n\n{files} {} changed, +{added} −{removed}.\n",
            if files == 1 { "file" } else { "files" }
        );
        for file in diff.files.iter().take(LISTED_FILES) {
            let _ = writeln!(
                body,
                "- `{}` (+{} −{})",
                file.path, file.additions, file.deletions
            );
        }
        if diff.files.len() > LISTED_FILES {
            let _ = writeln!(body, "- and {} more", diff.files.len() - LISTED_FILES);
        }
    }
    PrText {
        title: first_chars(&title, TITLE_CHARS).trim_end().to_owned(),
        body: body.trim_end().to_owned(),
    }
}

/// `crew/fix-login-bug` becomes `Fix login bug`.
fn title_from_branch(branch: &str) -> String {
    let name = branch.rsplit('/').next().unwrap_or(branch);
    let words = name.replace(['-', '_'], " ");
    let words = words.trim();
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Update".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, kind: ChangeKind) -> FileStatus {
        FileStatus {
            path: path.into(),
            old_path: None,
            kind,
            untracked: false,
            conflicted: false,
        }
    }

    #[test]
    fn answers_are_cleaned_whatever_the_agent_adds() {
        let clean = |answer: &str| commit_message(answer);
        assert_eq!(clean("Fix the login bug"), Some("Fix the login bug".into()));
        assert_eq!(clean("\n\n  \"Fix it\"  \n"), Some("Fix it".into()));
        assert_eq!(clean("Commit message: Fix it"), Some("Fix it".into()));
        assert_eq!(
            clean("```\nFix it\n\nBecause.\n```"),
            Some("Fix it\n\nBecause.".into())
        );
        assert_eq!(clean("```text\nFix it\n```"), Some("Fix it".into()));
        assert_eq!(
            clean("Fix it\nsecond\nthird"),
            Some("Fix it\n\nsecond\nthird".into())
        );
        assert_eq!(clean(""), None);
        assert_eq!(clean("   \n  "), None);
        assert_eq!(clean("\"\""), None);
        assert_eq!(clean("```\n```"), None);
    }

    #[test]
    fn a_subject_is_cut_between_characters() {
        let long = "é".repeat(SUBJECT_CHARS + 5);
        let subject = commit_message(&long).unwrap();
        assert_eq!(subject.chars().count(), SUBJECT_CHARS);
        let exact = "é".repeat(SUBJECT_CHARS);
        assert_eq!(commit_message(&exact).unwrap(), exact);
        // A 4-byte character exactly on the cut.
        let emoji = format!("{}😀tail", "a".repeat(SUBJECT_CHARS - 1));
        assert!(commit_message(&emoji).unwrap().ends_with('😀'));
    }

    #[test]
    fn pull_request_answers_split_into_title_and_body() {
        let text = pull_request_text("# Add dark mode\n\nBody: Adds a switch.\n\n- one").unwrap();
        assert_eq!(text.title, "Add dark mode");
        assert_eq!(text.body, "Adds a switch.\n\n- one");
        let text = pull_request_text("Title: Add dark mode").unwrap();
        assert_eq!(
            (text.title.as_str(), text.body.as_str()),
            ("Add dark mode", "")
        );
        assert_eq!(pull_request_text("  \n "), None);
        let long = pull_request_text(&"ü".repeat(TITLE_CHARS + 9)).unwrap();
        assert_eq!(long.title.chars().count(), TITLE_CHARS);
    }

    #[test]
    fn one_file_gets_a_message_naming_it() {
        let one = |kind, path: &str| heuristic_commit(&[file(path, kind)]);
        assert_eq!(one(ChangeKind::Added, "src/a.rs"), "Add src/a.rs");
        assert_eq!(one(ChangeKind::Deleted, "src/a.rs"), "Remove src/a.rs");
        assert_eq!(one(ChangeKind::Modified, "src/a.rs"), "Update src/a.rs");
        let mut renamed = file("new.rs", ChangeKind::Renamed);
        renamed.old_path = Some("old.rs".into());
        assert_eq!(heuristic_commit(&[renamed]), "Rename old.rs to new.rs");
        assert_eq!(heuristic_commit(&[]), "Update files");
    }

    #[test]
    fn many_files_are_summed_up_with_their_folder() {
        let files = [
            file("src/api/a.rs", ChangeKind::Modified),
            file("src/api/b.rs", ChangeKind::Modified),
            file("src/api/deep/c.rs", ChangeKind::Added),
        ];
        let message = heuristic_commit(&files);
        assert!(
            message.starts_with("Update 3 files in src/api\n\n- "),
            "{message}"
        );
        let apart = [
            file("a.rs", ChangeKind::Added),
            file("b/c.rs", ChangeKind::Added),
        ];
        assert!(heuristic_commit(&apart).starts_with("Add 2 files\n"));
        // The folder must end at a boundary: `src/ap` is not a folder of `src/api`.
        let near = [
            file("src/api/a.rs", ChangeKind::Deleted),
            file("src/apple/b.rs", ChangeKind::Deleted),
        ];
        assert!(heuristic_commit(&near).starts_with("Remove 2 files in src\n"));
        let many: Vec<_> = (0..LISTED_FILES + 5)
            .map(|n| file(&format!("f{n}.rs"), ChangeKind::Modified))
            .collect();
        let message = heuristic_commit(&many);
        assert!(message.ends_with("- and 5 more"), "{message}");
        assert!(message.lines().count() < 30);
    }

    #[test]
    fn pull_requests_without_a_writer_use_the_title_or_the_branch() {
        let diff = Diff {
            files: vec![FileDiff {
                path: "a.rs".into(),
                old_path: None,
                kind: ChangeKind::Modified,
                binary: false,
                additions: 3,
                deletions: 1,
                hunks: Vec::new(),
                truncated: false,
            }],
        };
        let named = heuristic_pull_request("Add dark mode", "crew/x", &diff);
        assert_eq!(named.title, "Add dark mode");
        assert!(
            named.body.contains("1 file changed, +3 −1"),
            "{}",
            named.body
        );
        assert!(named.body.contains("`a.rs` (+3 −1)"));
        let unnamed = heuristic_pull_request(UNTITLED, "crew/fix-login_bug", &Diff::default());
        assert_eq!(unnamed.title, "Fix login bug");
        assert_eq!(unnamed.body, "No file changes yet.");
        assert_eq!(
            heuristic_pull_request("", "", &Diff::default()).title,
            "Update"
        );
    }

    #[test]
    fn prompts_carry_instructions_only_when_there_are_some() {
        let with = commit_prompt("Use French.", &[file("a", ChangeKind::Added)], "diff");
        assert!(with.contains("Use French.") && with.contains("added: a"));
        assert!(!commit_prompt("  ", &[], "diff").contains("instructions"));
        assert!(pull_request_prompt("", "b", "main", "T", "d").contains("`b` into `main`"));
        assert!(is_prompt(&commit_prompt("", &[], "diff")));
        assert!(is_prompt(&pull_request_prompt("", "b", "main", "T", "d")));
        assert!(!is_prompt("Write a git"));
    }
}
