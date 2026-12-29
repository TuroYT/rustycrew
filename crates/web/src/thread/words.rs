//! What the lines of the agent's work say: one call, a group of calls, a thought.

use crate::paths::file_name;
use crate::ui::Icon;
use rustycrew_i18n::{one, t};
use rustycrew_proto::*;
use std::collections::HashSet;

/// Longest text of a line, which shows a part of it only.
const LONGEST: usize = 300;

fn input<'a>(call: &'a ToolCall, key: &str) -> Option<&'a str> {
    let text = call.input.get(key)?.as_str()?;
    (!text.trim().is_empty()).then_some(text)
}

/// The first `max` characters, without cutting one.
pub fn cut(text: &str, max: usize) -> &str {
    text.char_indices()
        .nth(max)
        .map_or(text, |(end, _)| &text[..end])
}

/// Text on one line.
pub fn flat(text: &str) -> String {
    let words: Vec<&str> = cut(text, LONGEST * 4).split_whitespace().collect();
    cut(&words.join(" "), LONGEST).to_owned()
}

/// A script that makes several tool calls, which Claude Code writes in Code Mode.
pub fn is_script(call: &ToolCall) -> bool {
    call.kind == ToolKind::Other && call.name == "REPL"
}

pub fn icon(call: &ToolCall) -> Icon {
    match call.kind {
        _ if is_script(call) => Icon::CodeXml,
        ToolKind::Command => Icon::Terminal,
        ToolKind::Edit => Icon::SquarePen,
        ToolKind::Read => Icon::Eye,
        ToolKind::Search => Icon::Search,
        ToolKind::Web => Icon::Globe,
        ToolKind::Subagent => Icon::Bot,
        ToolKind::Mcp | ToolKind::Other => Icon::Wrench,
    }
}

/// `a.rs`, or `a.rs, +2 more`.
fn files(call: &ToolCall) -> String {
    match call.changes.as_slice() {
        [] => call.title.clone(),
        [only] => only.path.clone(),
        [first, more @ ..] => t!(
            format!("{} +{} more", first.path, more.len()),
            format!("{} +{} autres", first.path, more.len())
        ),
    }
}

fn creates(call: &ToolCall) -> bool {
    !call.changes.is_empty() && call.changes.iter().all(|c| c.kind == ChangeKind::Added)
}

/// The command without what a shell or an agent puts around it.
pub fn bare_command(command: &str) -> &str {
    let mut text = command.trim();
    if let Some(inner) = inside_shell(text) {
        text = inner;
    }
    while let Some(rest) = without_first_step(text) {
        text = rest;
    }
    text
}

/// What a shell was started for, when that is one command: `git status` of
/// `bash -lc 'git status'`, `pwsh.exe -NoProfile -Command "git status"` or
/// `cmd /c git status`.
fn inside_shell(text: &str) -> Option<&str> {
    let (shell, mut rest) = first_word(text)?;
    let takes: fn(&str) -> Taken = match program_name(shell).to_ascii_lowercase().as_str() {
        "bash" | "sh" | "zsh" => posix_option,
        "powershell" | "pwsh" => powershell_option,
        "cmd" => cmd_option,
        _ => return None,
    };
    loop {
        let (option, after) = first_word(rest)?;
        rest = match takes(&option.to_ascii_lowercase()) {
            Taken::Alone => after,
            Taken::WithValue => first_word(after)?.1,
            Taken::Command => {
                let inner = without_quotes(after);
                // A single dash reads the command from somewhere else.
                return (!inner.is_empty() && inner != "-").then_some(inner);
            }
            Taken::Unknown => return None,
        };
    }
}

/// What an option of a shell stands for.
enum Taken {
    Alone,
    WithValue,
    /// The command is all that follows.
    Command,
    Unknown,
}

fn posix_option(option: &str) -> Taken {
    match option {
        "-l" | "--login" => Taken::Alone,
        "-c" | "-lc" => Taken::Command,
        _ => Taken::Unknown,
    }
}

/// PowerShell takes the start of a name for the whole of it.
fn powershell_option(option: &str) -> Taken {
    let Some(name) = option.strip_prefix('-').filter(|name| !name.is_empty()) else {
        return Taken::Unknown;
    };
    let starts = |least: usize, whole: &str| name.len() >= least && whole.starts_with(name);
    if starts(1, "command") {
        Taken::Command
    } else if starts(3, "noprofile") || starts(3, "nologo") || starts(4, "noninteractive") {
        Taken::Alone
    } else if name == "ep" || starts(2, "executionpolicy") {
        Taken::WithValue
    } else {
        Taken::Unknown
    }
}

fn cmd_option(option: &str) -> Taken {
    match option {
        "/d" | "/s" | "/q" => Taken::Alone,
        "/c" => Taken::Command,
        _ => Taken::Unknown,
    }
}

/// The first word, without the quotes that hold one with spaces together, and what follows.
fn first_word(text: &str) -> Option<(&str, &str)> {
    let quoted = ['\'', '"']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.split_once(quote));
    let (word, rest) = match quoted {
        Some(parts) => parts,
        None => text.split_once(char::is_whitespace)?,
    };
    Some((word, rest.trim_start()))
}

fn without_quotes(text: &str) -> &str {
    ['\'', '"']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(text)
        .trim()
}

/// What follows `cd somewhere &&` or `NAME=value`, if there is something.
fn without_first_step(text: &str) -> Option<&str> {
    let (first, rest) = text.split_once(char::is_whitespace)?;
    let rest = if first == "cd" {
        let end = rest.find(['&', ';', '\n'])?;
        rest[end..].trim_start_matches(['&', ';'])
    } else {
        let (name, value) = first.split_once('=')?;
        let is_name = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if name.is_empty() || !is_name || value.contains(['\'', '"', '$', '(']) {
            return None;
        }
        rest
    };
    let rest = rest.trim();
    (!rest.is_empty()).then_some(rest)
}

/// `python` of `/usr/bin/python`, `C:\Python\python.exe` or `.\venv\python.exe`.
fn program_name(word: &str) -> &str {
    let name = match word.strip_prefix(r".\") {
        Some(inside) => inside.rsplit(['/', '\\']).next().unwrap_or(inside),
        None => file_name(word),
    };
    let ending = name.len().checked_sub(4).and_then(|at| name.get(at..));
    match ending {
        Some(ending) if ending.eq_ignore_ascii_case(".exe") => &name[..name.len() - 4],
        _ => name,
    }
}

/// The first program of a command that says something about it.
pub fn program(command: &str) -> Option<&str> {
    const DULL: [&str; 13] = [
        "cd",
        "env",
        "bash",
        "sh",
        "zsh",
        "echo",
        "date",
        "mkdir",
        "printf",
        "pwd",
        "export",
        "set",
        "Set-Location",
    ];
    let steps = bare_command(command).split(['\n', ';', '&', '|']);
    steps
        .filter_map(|step| {
            let mut words = step.split_whitespace();
            let word = words.find(|word| {
                !word.contains('=') && !matches!(*word, "env" | "sudo" | "time" | "nohup")
            })?;
            Some(program_name(word))
        })
        .find(|word| !DULL.contains(word) && word.starts_with(|c: char| c.is_ascii_alphanumeric()))
}

/// What a call did, or was about to do.
pub fn done(call: &ToolCall) -> String {
    let stopped = call.status == ToolStatus::Cancelled;
    let text = match call.kind {
        _ if is_script(call) => input(call, "description")
            .unwrap_or(t!("Ran a script", "Script exécuté"))
            .to_owned(),
        ToolKind::Command => input(call, "description")
            .unwrap_or_else(|| bare_command(input(call, "command").unwrap_or(&call.title)))
            .to_owned(),
        ToolKind::Edit if call.status == ToolStatus::Failed => {
            t!(
                format!("Failed to edit {}", files(call)),
                format!("Échec de la modification de {}", files(call))
            )
        }
        ToolKind::Edit if creates(call) => t!(
            format!("Created {}", files(call)),
            format!("Créé : {}", files(call))
        ),
        ToolKind::Edit => t!(
            format!("Edited {}", files(call)),
            format!("Modifié : {}", files(call))
        ),
        ToolKind::Read => t!(
            format!("Read {}", call.title),
            format!("Lu : {}", call.title)
        ),
        ToolKind::Search if is_file_search(call) => t!(
            format!("Searched files {}", call.title),
            format!("Fichiers cherchés : {}", call.title)
        ),
        ToolKind::Search => t!(
            format!("Searched {}", call.title),
            format!("Recherché : {}", call.title)
        ),
        ToolKind::Web => match input(call, "query") {
            Some(query) => t!(
                format!("Web search {query}"),
                format!("Recherche web {query}")
            ),
            None => call.title.clone(),
        },
        // not translated
        ToolKind::Other if call.title.starts_with("Skill ") => {
            // The title as the agent sends it, not translated.
            call.title.replacen("Skill ", t!("Skill: ", "Skill : "), 1)
        }
        ToolKind::Mcp | ToolKind::Other | ToolKind::Subagent => call.title.clone(),
    };
    let text = flat(&text);
    if stopped {
        t!(format!("Stopped · {text}"), format!("Arrêté · {text}"))
    } else {
        text
    }
}

/// What a call is doing. Reads and searches are over before their verb matters.
pub fn live(call: &ToolCall) -> String {
    match call.kind {
        _ if is_script(call) => match input(call, "description") {
            Some(description) => flat(&t!(
                format!("Running · {description}"),
                format!("En cours · {description}")
            )),
            None => t!("Running a script", "Exécution d’un script").to_owned(),
        },
        ToolKind::Command => {
            if let Some(description) = input(call, "description") {
                return flat(&t!(
                    format!("Running · {description}"),
                    format!("En cours · {description}")
                ));
            }
            match program(input(call, "command").unwrap_or(&call.title)) {
                Some(program) => t!(
                    format!("Running {program}"),
                    format!("Exécution de {program}")
                ),
                None => t!("Running command", "Exécution d’une commande").to_owned(),
            }
        }
        ToolKind::Edit if creates(call) => t!(
            format!("Creating {}", files(call)),
            format!("Création de {}", files(call))
        ),
        ToolKind::Edit => t!(
            format!("Editing {}", files(call)),
            format!("Modification de {}", files(call))
        ),
        _ => done(call),
    }
}

fn is_file_search(call: &ToolCall) -> bool {
    matches!(call.name.as_str(), "Glob" | "LS" | "list_files")
}

/// What the line of a group needs to know of a call, without its input and patches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deed {
    sort: Sort,
    pub icon: Icon,
    pub status: ToolStatus,
    /// Files read or edited.
    files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Sort {
    Script,
    Command,
    Edit,
    Read,
    Code,
    Files,
    Web,
    Server(String),
    Other,
}

impl Sort {
    /// What matters most comes first.
    fn rank(&self) -> usize {
        match self {
            Self::Server(_) => 0,
            Self::Script | Self::Command | Self::Edit => 1,
            Self::Read | Self::Code | Self::Files | Self::Web => 2,
            Self::Other => 3,
        }
    }
}

impl Deed {
    pub fn of(call: &ToolCall) -> Self {
        let sort = match call.kind {
            _ if is_script(call) => Sort::Script,
            ToolKind::Command => Sort::Command,
            ToolKind::Edit => Sort::Edit,
            ToolKind::Read => Sort::Read,
            ToolKind::Search if is_file_search(call) => Sort::Files,
            ToolKind::Search => Sort::Code,
            ToolKind::Web => Sort::Web,
            ToolKind::Mcp => {
                let server = call
                    .name
                    .strip_prefix("mcp__")
                    .and_then(|name| name.split_once("__"));
                match server {
                    Some((server, _)) => Sort::Server(server.to_owned()),
                    None => Sort::Other,
                }
            }
            ToolKind::Subagent | ToolKind::Other => Sort::Other,
        };
        let files = match call.kind {
            ToolKind::Edit if !call.changes.is_empty() => {
                call.changes.iter().map(|c| c.path.clone()).collect()
            }
            ToolKind::Edit | ToolKind::Read => vec![call.title.clone()],
            _ => Vec::new(),
        };
        Self {
            sort,
            icon: icon(call),
            status: call.status,
            files,
        }
    }
}

fn count(n: usize, singular: &str, plural: &str) -> String {
    let noun = if one(n) { singular } else { plural };
    format!("{n} {noun}")
}

/// The deeds of one sort in a few words.
fn clause(sort: &Sort, deeds: &[&Deed]) -> String {
    let times = deeds.len();
    let files = || {
        let files: HashSet<&String> = deeds.iter().flat_map(|deed| &deed.files).collect();
        files.len()
    };
    match sort {
        // In French the noun comes first, and what was done to it agrees with it.
        Sort::Script => t!(
            format!("Ran {}", count(times, "script", "scripts")),
            count(times, "script exécuté", "scripts exécutés")
        ),
        Sort::Command => t!(
            format!("Ran {}", count(times, "command", "commands")),
            count(times, "commande exécutée", "commandes exécutées")
        ),
        Sort::Edit => t!(
            format!("Changed {}", count(files(), "file", "files")),
            count(files(), "fichier modifié", "fichiers modifiés")
        ),
        Sort::Read => t!(
            format!("Read {}", count(files(), "file", "files")),
            count(files(), "fichier lu", "fichiers lus")
        ),
        Sort::Code if times == 1 => t!("Searched code", "Recherche dans le code").to_owned(),
        Sort::Code => t!(
            format!("Searched code {times} times"),
            format!("{times} recherches dans le code")
        ),
        Sort::Files => t!("Searched files", "Recherche de fichiers").to_owned(),
        Sort::Web if times == 1 => t!("Searched the web", "Recherche sur le web").to_owned(),
        Sort::Web => t!(
            format!("Searched the web {times} times"),
            format!("{times} recherches sur le web")
        ),
        Sort::Server(name) => t!(format!("Used {name}"), format!("Utilisation de {name}")),
        Sort::Other => t!(
            format!("Used {}", count(times, "tool", "tools")),
            count(times, "outil utilisé", "outils utilisés")
        ),
    }
}

/// What a group did in one line: `Ran 4 commands and changed 2 files`. Two things at most
/// are named, in the order they came.
pub fn summary(deeds: &[Deed], thoughts: usize) -> String {
    if deeds.is_empty() {
        return match thoughts {
            0 | 1 => t!("Thought", "Réflexion").to_owned(),
            n => t!(format!("Thought (×{n})"), format!("Réflexion (×{n})")),
        };
    }
    let mut sorts: Vec<(&Sort, Vec<&Deed>)> = Vec::new();
    for deed in deeds {
        match sorts.iter_mut().find(|(sort, _)| **sort == deed.sort) {
            Some((_, same)) => same.push(deed),
            None => sorts.push((&deed.sort, vec![deed])),
        }
    }
    let mut order: Vec<usize> = (0..sorts.len()).collect();
    order.sort_by_key(|at| sorts[*at].0.rank());
    let mut named: Vec<usize> = order.into_iter().take(2).collect();
    named.sort_unstable();
    let mut clauses: Vec<String> = named
        .iter()
        .map(|at| clause(sorts[*at].0, &sorts[*at].1))
        .collect();
    let told: usize = named.iter().map(|at| sorts[*at].1.len()).sum();
    if deeds.len() > told {
        let n = deeds.len() - told;
        clauses.push(t!(
            format!("Performed {}", count(n, "other action", "other actions")),
            count(n, "autre action", "autres actions")
        ));
    }
    for clause in clauses.iter_mut().skip(1) {
        *clause = decapitalise(clause);
    }
    match clauses.as_slice() {
        [first, second] => t!(
            format!("{first} and {second}"),
            format!("{first} et {second}")
        ),
        [first, second, last] => t!(
            format!("{first}, {second}, and {last}"),
            format!("{first}, {second} et {last}")
        ),
        clauses => clauses.concat(),
    }
}

/// The icon of a group: that of its calls when they are alike.
pub fn group_icon(deeds: &[Deed]) -> Icon {
    match deeds.split_first() {
        None => Icon::Brain,
        Some((first, rest)) if rest.iter().all(|deed| deed.icon == first.icon) => first.icon,
        Some(_) => Icon::Hammer,
    }
}

fn decapitalise(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

/// What a thought is about: its latest bold heading, or its first sentence.
pub fn thought(text: &str) -> String {
    let heading = text.lines().rev().find_map(|line| {
        let line = line.trim();
        let title = line
            .strip_prefix("**")
            .and_then(|rest| rest.split_once("**"))
            .map(|(title, _)| title)
            .or_else(|| {
                Some(line.trim_start_matches('#')).filter(|rest| rest.len() < line.len())
            })?;
        (!title.trim().is_empty()).then(|| title.trim())
    });
    flat(&unmarked(heading.unwrap_or_else(|| first_sentence(text))))
}

fn first_sentence(text: &str) -> &str {
    let text = text.trim();
    let end = text.char_indices().find_map(|(at, c)| {
        let after = &text[at + c.len_utf8()..];
        let ends = matches!(c, '.' | '?' | '!') && after.starts_with(char::is_whitespace);
        (ends || matches!(c, '。' | '？' | '！')).then_some(at + c.len_utf8())
    });
    end.map_or(text, |end| &text[..end])
}

fn unmarked(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(name: &str, kind: ToolKind, title: &str) -> ToolCall {
        ToolCall {
            status: ToolStatus::Completed,
            ..ToolCall::new(name, kind, title)
        }
    }

    fn change(path: &str, kind: ChangeKind) -> FileChange {
        FileChange {
            path: path.into(),
            kind,
            patch: None,
        }
    }

    #[test]
    fn commands_lose_their_wrapping() {
        for (command, bare, name) in [
            ("ls -la", "ls -la", Some("ls")),
            ("bash -lc 'cargo test'", "cargo test", Some("cargo")),
            ("/bin/sh -c \"npm i\"", "npm i", Some("npm")),
            ("cd /a/é && cargo check", "cargo check", Some("cargo")),
            ("cd a; make", "make", Some("make")),
            ("RUST_LOG=debug X=1 ./run.sh", "./run.sh", Some("run.sh")),
            ("cd /tmp", "cd /tmp", None),
            ("A=1", "A=1", None),
            ("", "", None),
            ("echo é | tee x", "echo é | tee x", Some("tee")),
            (
                "mkdir -p a && /usr/bin/python3 x",
                "mkdir -p a && /usr/bin/python3 x",
                Some("python3"),
            ),
            ("sudo pacman -Syu", "sudo pacman -Syu", Some("pacman")),
            ("A='b c' run", "A='b c' run", None),
            (r"C:\bin\Rg.EXE é", r"C:\bin\Rg.EXE é", Some("Rg")),
            (r".\a\run.ps1", r".\a\run.ps1", Some("run.ps1")),
            ("é.exe", "é.exe", None),
            ("/usr/bin/bash -lc 'ls é'", "ls é", Some("ls")),
            ("bash -c ''", "bash -c ''", None),
            ("bash run.sh", "bash run.sh", None),
            (
                r#""C:\Program Files\PowerShell\7\pwsh.exe" -Command "Get-Date -Format 'yyyy'""#,
                "Get-Date -Format 'yyyy'",
                Some("Get-Date"),
            ),
            (
                "powershell.exe -NoProfile -ExecutionPolicy Bypass -Command 'cargo é'",
                "cargo é",
                Some("cargo"),
            ),
            (
                "PowerShell -NoP -ep bypass -c git status",
                "git status",
                Some("git"),
            ),
            (
                r"pwsh -c 'Set-Location C:\a; git log'",
                r"Set-Location C:\a; git log",
                Some("git"),
            ),
            ("pwsh -Command -", "pwsh -Command -", Some("pwsh")),
            ("pwsh -File a.ps1", "pwsh -File a.ps1", Some("pwsh")),
            ("pwsh", "pwsh", Some("pwsh")),
            (r#"cmd.exe /d /s /c "npm test""#, "npm test", Some("npm")),
            ("cmd /c dir", "dir", Some("dir")),
            ("cmd /k dir", "cmd /k dir", Some("cmd")),
        ] {
            assert_eq!(bare_command(command), bare, "{command}");
            if !command.starts_with("A='") {
                assert_eq!(program(command), name, "{command}");
            }
        }
    }

    #[test]
    fn a_line_says_what_was_done() {
        let mut run = call("Bash", ToolKind::Command, "cd a && cargo test");
        assert_eq!(done(&run), "cargo test");
        assert_eq!(live(&run), "Running cargo");
        run.input = json!({ "command": "cargo test", "description": "Run the tests" });
        assert_eq!(done(&run), "Run the tests");
        assert_eq!(live(&run), "Running · Run the tests");
        run.status = ToolStatus::Cancelled;
        assert_eq!(done(&run), "Stopped · Run the tests");
        run.input = json!({ "command": "echo" });
        assert_eq!(live(&run), "Running command");

        let mut edit = call("Edit", ToolKind::Edit, "a.rs");
        assert_eq!(done(&edit), "Edited a.rs");
        edit.changes = vec![change("é.rs", ChangeKind::Added)];
        assert_eq!(done(&edit), "Created é.rs");
        assert_eq!(live(&edit), "Creating é.rs");
        edit.changes.push(change("b.rs", ChangeKind::Modified));
        assert_eq!(done(&edit), "Edited é.rs +1 more");
        edit.status = ToolStatus::Failed;
        assert_eq!(done(&edit), "Failed to edit é.rs +1 more");

        let read = call("Read", ToolKind::Read, "a.rs");
        assert_eq!(live(&read), "Read a.rs");
        let glob = call("Glob", ToolKind::Search, "*.rs in src");
        assert_eq!(done(&glob), "Searched files *.rs in src");
        let skill = call("Skill", ToolKind::Other, "Skill review");
        assert_eq!(done(&skill), "Skill: review");
        let mut web = call("WebSearch", ToolKind::Web, "é");
        web.input = json!({ "query": "é" });
        assert_eq!(done(&web), "Web search é");

        let mut script = call("REPL", ToolKind::Other, "Run a script");
        assert_eq!(done(&script), "Ran a script");
        assert_eq!(live(&script), "Running a script");
        assert_eq!(icon(&script), Icon::CodeXml);
        script.input = json!({ "code": "1", "description": "Count the\nlines" });
        assert_eq!(done(&script), "Count the lines");
        assert_eq!(live(&script), "Running · Count the lines");
        script.status = ToolStatus::Cancelled;
        assert_eq!(done(&script), "Stopped · Count the lines");
        let other = call("REPL", ToolKind::Mcp, "repl: run");
        assert!(!is_script(&other), "a tool of a server may have this name");
    }

    #[test]
    fn a_group_names_two_things_at_most() {
        let deed = |name, kind, title| Deed::of(&call(name, kind, title));
        let run = || deed("Bash", ToolKind::Command, "ls");
        let read = |path| deed("Read", ToolKind::Read, path);
        let edit = |path| deed("Edit", ToolKind::Edit, path);
        let grep = || deed("Grep", ToolKind::Search, "x");
        for (deeds, expected) in [
            (vec![run()], "Ran 1 command"),
            (vec![read("a"), read("a"), read("b")], "Read 2 files"),
            (
                vec![edit("a"), run(), run()],
                "Changed 1 file and ran 2 commands",
            ),
            (
                vec![grep(), run(), read("a"), edit("b")],
                "Ran 1 command, changed 1 file, and performed 2 other actions",
            ),
            (vec![grep(), grep()], "Searched code 2 times"),
            (vec![grep(), run()], "Searched code and ran 1 command"),
            (
                vec![run(), deed("mcp__git__log", ToolKind::Mcp, "git: log")],
                "Ran 1 command and used git",
            ),
            (vec![deed("X", ToolKind::Other, "x")], "Used 1 tool"),
            (
                vec![deed("REPL", ToolKind::Other, "x"), read("a"), read("b")],
                "Ran 1 script and read 2 files",
            ),
        ] {
            assert_eq!(summary(&deeds, 3), expected);
        }
        assert_eq!(summary(&[], 1), "Thought");
        assert_eq!(summary(&[], 2), "Thought (×2)");
        assert_eq!(group_icon(&[]), Icon::Brain);
        assert_eq!(group_icon(&[run(), run()]), Icon::Terminal);
        assert_eq!(group_icon(&[run(), grep()]), Icon::Hammer);
    }

    #[test]
    fn a_thought_shows_its_latest_heading_or_first_sentence() {
        for (text, expected) in [
            ("", ""),
            ("**Reading**\nSome text.\n**Writing é** now", "Writing é"),
            ("# Plan\nmore", "Plan"),
            ("I look. Then I act.", "I look."),
            ("Version 1.2 is `out`! Good", "Version 1.2 is out!"),
            ("没有。后面", "没有。"),
            ("no end", "no end"),
            ("****\nBody. x", "Body."),
        ] {
            assert_eq!(thought(text), expected, "{text}");
        }
        assert_eq!(thought(&"é".repeat(5000)).chars().count(), LONGEST);
    }

    #[test]
    fn texts_are_cut_between_characters() {
        assert_eq!(cut("é🦀a", 2), "é🦀");
        assert_eq!(cut("é🦀a", 3), "é🦀a");
        assert_eq!(cut("", 0), "");
        assert_eq!(flat(" a\n\té  b "), "a é b");
    }
}
