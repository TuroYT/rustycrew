//! `rustycrew import-t3-code`: works with the server, or on its database when it is stopped.

use crate::{HomeArgs, client::Client, devices::open_data};
use clap::Args;
use rustycrew_proto::{
    ImportChange, ImportLine, ImportPlan, ImportResult, ImportState, UntrustedFolder,
    rpc::{ImportApply, ImportPreview, Rpc},
};
use rustycrew_server::{App, Config, Shared, api, auth, config::HomeLock, hub::ClientId};
use std::{fmt::Write, path::Path, process::ExitCode};

#[derive(Debug, Args)]
pub struct ImportArgs {
    /// Import. Without it, only shows what would change
    #[arg(long)]
    pub yes: bool,
    /// Also add the folders that become projects: their files can then start programs
    #[arg(long, requires = "yes")]
    pub trust_folders: bool,
    /// Folder of T3 Code [default: T3CODE_HOME, then ~/.t3]
    #[arg(long, value_name = "FOLDER")]
    pub folder: Option<std::path::PathBuf>,
    #[command(flatten)]
    home: HomeArgs,
}

pub async fn run(args: ImportArgs) -> anyhow::Result<ExitCode> {
    // The server has another working folder.
    let folder = args.folder.map(std::path::absolute).transpose()?;
    let folder = folder.map(|folder| folder.to_string_lossy().into_owned());
    let server = Server::open(&args.home.resolve()?).await?;
    let plan = server
        .call(ImportPreview {
            folder: folder.clone(),
        })
        .await?;
    let mut lines = wanted(&plan);
    let mut trust = untrusted(&plan, &lines);
    if !args.yes {
        print!("{}", preview(&plan));
        println!("{}", next_step(lines.len()));
        if !trust.is_empty() {
            print!("{}", trust_step(&trust));
        }
        return Ok(ExitCode::SUCCESS);
    }
    if !args.trust_folders && !trust.is_empty() {
        print!("{}", trust_step(&trust));
        trust.clear();
        lines.retain(|id| {
            let mut all = plan.lines();
            !all.any(|line| line.id == *id && line.untrusted.is_some())
        });
    }
    if lines.is_empty() {
        println!("There is nothing to import.");
        return Ok(ExitCode::SUCCESS);
    }
    let result = server
        .call(ImportApply {
            folder,
            lines,
            trust,
        })
        .await?;
    print!("{}", outcome(&result));
    Ok(if result.failed.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

enum Server {
    Running(Client),
    Stopped {
        app: Shared,
        /// Keeps a server from starting meanwhile.
        _lock: HomeLock,
    },
}

impl Server {
    async fn open(home: &Path) -> anyhow::Result<Self> {
        if let Some(client) = Client::connect(home).await? {
            return Ok(Self::Running(client));
        }
        let (store, _lock) = open_data(home)?;
        let config = Config::new(home.to_owned(), ([127, 0, 0, 1], 0).into());
        let app = App::offline(config, store)?;
        Ok(Self::Stopped { app, _lock })
    }

    async fn call<R: Rpc>(&self, call: R) -> anyhow::Result<R::Output> {
        match self {
            Self::Running(client) => client.call(call).await,
            Self::Stopped { app, .. } => {
                let device = auth::local_device();
                let reply = api::dispatch(app, ClientId(0), &device, call.into_call()).await;
                let reply = reply.map_err(|error| anyhow::anyhow!(error.message))?;
                Ok(serde_json::from_value(reply)?)
            }
        }
    }
}

/// What the preview of the app has ticked at first, but for what a browser keeps.
fn wanted(plan: &ImportPlan) -> Vec<String> {
    let lines = plan
        .lines()
        .filter(|line| line.wanted && line.pref.is_none());
    lines.map(|line| line.id.clone()).collect()
}

/// The folders among `lines` that become projects.
fn untrusted(plan: &ImportPlan, lines: &[String]) -> Vec<UntrustedFolder> {
    let chosen = plan.lines().filter(|line| lines.contains(&line.id));
    chosen.filter_map(|line| line.untrusted.clone()).collect()
}

fn trust_step(folders: &[UntrustedFolder]) -> String {
    let mut text = String::from(
        "These folders are only added with --yes --trust-folders. Files in them can then start programs, so check where they come from:\n",
    );
    for folder in folders {
        let _ = writeln!(text, "  {}", plain(&folder.path));
        if let Some(repository) = &folder.repository {
            let repository = plain(repository);
            let _ = writeln!(
                text,
                "    git uses a repository outside of it: {repository}"
            );
        }
    }
    text
}

fn next_step(count: usize) -> String {
    match count {
        0 => "There is nothing to import.".into(),
        1 => "Nothing was changed. Add --yes to import the item marked with +.".into(),
        n => format!("Nothing was changed. Add --yes to import the {n} items marked with +."),
    }
}

fn preview(plan: &ImportPlan) -> String {
    let mut text = format!("T3 Code in {}\n", plan.folder);
    for group in &plan.groups {
        let _ = write!(text, "\n{}\n", group.area.label());
        // One line says enough about what is here already.
        let same = |line: &&ImportLine| line.state == ImportState::Same;
        let (own, others): (Vec<_>, Vec<_>) = group
            .lines
            .iter()
            .filter(|line| !same(line))
            .partition(|line| line.pref.is_some());
        others
            .into_iter()
            .for_each(|line| describe(&mut text, line));
        if let count @ 1.. = group.lines.iter().filter(same).count() {
            let _ = writeln!(text, "  = {count} already the same");
        }
        if !own.is_empty() {
            let titles: Vec<_> = own.iter().map(|line| line.title.as_str()).collect();
            let _ = writeln!(
                text,
                "  * kept by each browser, import them in Settings > General: {}",
                titles.join(", ")
            );
        }
    }
    let notes = plan.notes.iter().cloned();
    let left_out = (!plan.left_out.is_empty())
        .then(|| format!("Not in RustyCrew: {}.", plan.left_out.join(", ")));
    let sessions = "Conversations are not part of this: the app lists those of Claude Code and Codex under past sessions.";
    text.push('\n');
    for note in notes.chain(left_out).chain([sessions.to_owned()]) {
        let _ = writeln!(text, "{note}");
    }
    text.push('\n');
    text
}

/// A name or a command comes from a file: it must not move the cursor or change colours.
fn plain(text: &str) -> String {
    let shown = text.chars().map(|c| if c.is_control() { ' ' } else { c });
    shown.collect()
}

fn describe(text: &mut String, line: &ImportLine) {
    let (mark, state) = match (line.state, line.wanted) {
        (ImportState::Blocked, _) => ('-', "cannot be imported"),
        (ImportState::Same, _) => ('=', "already the same"),
        (_, false) => (' ', "not chosen by you in T3 Code, only in the app"),
        (ImportState::New, true) => ('+', "new"),
        (ImportState::Change, true) => ('+', "changes"),
    };
    let _ = writeln!(text, "  {mark} {} ({state})", plain(&line.title));
    describe_values(text, line);
}

fn describe_values(text: &mut String, line: &ImportLine) {
    for ImportChange { label, from, to } in &line.changes {
        let label = if label.is_empty() {
            String::new()
        } else {
            format!("{}: ", plain(label))
        };
        let from = from
            .as_ref()
            .map_or(String::new(), |from| format!("{} -> ", plain(from)));
        let _ = writeln!(text, "      {label}{from}{}", plain(to));
    }
    for note in &line.notes {
        let _ = writeln!(text, "      {}", plain(note));
    }
}

fn outcome(result: &ImportResult) -> String {
    let mut text = String::new();
    for (title, lines) in [("Imported", &result.done), ("Not imported", &result.failed)] {
        if lines.is_empty() {
            continue;
        }
        let _ = writeln!(text, "{title}:");
        for line in lines {
            let _ = writeln!(text, "  {}", plain(&line.title));
            describe_values(&mut text, line);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{ImportArea, ImportGroup, ImportPref};

    fn line(id: &str, state: ImportState, wanted: bool) -> ImportLine {
        ImportLine {
            id: id.into(),
            title: id.to_uppercase(),
            state,
            changes: vec![ImportChange {
                label: "Program".into(),
                from: Some("a".into()),
                to: "b\u{1b}[31m --x".into(),
            }],
            notes: Vec::new(),
            wanted,
            pref: None,
            untrusted: None,
        }
    }

    #[test]
    fn the_folders_to_trust_come_with_the_repository_outside() {
        let folder = |path: &str, repository: Option<&str>| UntrustedFolder {
            path: path.into(),
            repository: repository.map(str::to_owned),
        };
        let text = trust_step(&[folder("/a", None), folder("/b/c", Some("/b"))]);
        let told = "  /a\n  /b/c\n    git uses a repository outside of it: /b\n";
        assert!(text.ends_with(told), "{text}");
    }

    #[test]
    fn the_preview_marks_what_yes_imports() {
        let pref = ImportLine {
            pref: Some(ImportPref {
                key: "contrast".into(),
                value: 120.into(),
            }),
            ..line("contrast", ImportState::Change, true)
        };
        let plan = ImportPlan {
            folder: "/home/ada/.t3".into(),
            groups: vec![ImportGroup {
                area: ImportArea::Settings,
                lines: vec![
                    line("new", ImportState::New, true),
                    line("default", ImportState::New, false),
                    line("same", ImportState::Same, false),
                    line("bad", ImportState::Blocked, false),
                    pref,
                ],
            }],
            ..ImportPlan::default()
        };
        assert_eq!(wanted(&plan), ["new"]);
        let text = preview(&plan);
        assert_eq!(text.matches("  + ").count(), 1);
        assert!(text.contains("+ NEW (new)\n      Program: a -> b [31m --x\n"));
        assert!(text.contains("= 1 already the same") && !text.contains("SAME"));
        assert!(text.contains("- BAD (cannot be imported)"));
        assert!(text.contains("Settings > General: CONTRAST"));
        assert!(!text.contains('\u{1b}'));
        assert!(next_step(0).contains("nothing"));
    }

    #[tokio::test]
    async fn it_works_with_the_server_stopped() {
        let home = tempfile::tempdir().unwrap();
        assert!(Server::open(home.path()).await.is_err(), "no data yet");
        let config = Config::new(home.path().to_owned(), ([127, 0, 0, 1], 0).into());
        rustycrew_store::Store::open(&config.database()).unwrap();
        let theirs = tempfile::tempdir().unwrap();
        let data = theirs.path().join("userdata");
        std::fs::create_dir(&data).unwrap();
        std::fs::write(data.join("settings.json"), r#"{"branchNamePrefix": "ada"}"#).unwrap();
        let folder = Some(theirs.path().to_str().unwrap().to_owned());
        let server = Server::open(home.path()).await.unwrap();
        let ask = || ImportPreview {
            folder: folder.clone(),
        };
        let lines = wanted(&server.call(ask()).await.unwrap());
        assert_eq!(lines, ["setting:branch-prefix"]);
        let apply = ImportApply {
            folder: folder.clone(),
            lines,
            trust: Vec::new(),
        };
        let result = server.call(apply).await.unwrap();
        assert_eq!((result.done.len(), result.failed.len()), (1, 0));
        assert!(outcome(&result).starts_with("Imported:\n"));
        assert!(wanted(&server.call(ask()).await.unwrap()).is_empty());
    }
}
