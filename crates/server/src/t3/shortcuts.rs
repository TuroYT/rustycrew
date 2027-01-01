//! The keyboard shortcuts of T3 Code as rules of RustyCrew.
//!
//! Its file lists the rules it comes with too. Those say nothing about the user, so they are
//! only proposed where RustyCrew has no such rule.

use super::{Pick, blocked, change, line, text};
use crate::api::settings::{MAX_KEYBINDINGS, is_rule};
use rustycrew_proto::{
    ImportLine, ImportState, Keybinding, Settings, keys,
    shortcuts::{Chord, When, changes, check_chord, defaults, overlap, spec},
};
use serde_json::Value;

/// More than T3 Code keeps.
const MAX_RULES: usize = 512;
/// Names in the conditions of T3 Code, and what they are here. No shortcut depends on whether a
/// web page is open.
const NAMES: [(&str, &str); 2] = [("previewFocus", "browserFocus"), ("previewOpen", "false")];

/// What each command is called here. `thread.jump.N` is the same in both.
const COMMANDS: &[(&str, &str)] = &[
    ("sidebar.toggle", "sidebar.toggle"),
    ("workspace.focusNext", "area.next"),
    ("workspace.focusPrevious", "area.previous"),
    ("navigation.back", "nav.back"),
    ("navigation.forward", "nav.forward"),
    ("terminal.toggle", "drawer.toggle"),
    ("terminal.split", "terminal.split"),
    ("terminal.splitVertical", "terminal.split_vertical"),
    ("terminal.new", "terminal.new"),
    ("terminal.close", "terminal.close"),
    ("terminal.next", "terminal.next"),
    ("terminal.previous", "terminal.previous"),
    ("rightPanel.toggle", "panel.toggle"),
    ("rightPanel.toggleMaximized", "panel.maximize"),
    ("rightPanel.new", "panel.new"),
    ("rightPanel.close", "panel.close"),
    ("view.reopenClosed", "panel.reopen"),
    ("threadPanel.toggle", "details.toggle"),
    ("diff.toggle", "panel.diff"),
    ("commandPalette.toggle", "palette.open"),
    ("filePicker.toggle", "files.go"),
    ("projectSearch.toggle", "project.search"),
    ("usage.open", "usage.open"),
    ("usage.cost", "usage.cost"),
    ("usage.tokens", "usage.tokens"),
    ("usage.limits", "usage.limits"),
    ("usage.period.day", "usage.day"),
    ("usage.period.week", "usage.week"),
    ("usage.period.month", "usage.month"),
    ("usage.period.quarter", "usage.quarter"),
    ("theme.select", "theme.choose"),
    ("appearance.cycle", "theme.next"),
    ("composer.stash", "composer.stash"),
    ("composer.dictation", "composer.dictate"),
    ("composer.sendAlternate", "composer.send_other"),
    ("composer.sendBackground", "composer.send_background"),
    ("composer.sendAndNewThread", "composer.send_and_new"),
    ("composer.sendAndNextThread", "composer.send_and_next"),
    ("composer.effort", "composer.effort"),
    ("composer.decreaseEffort", "composer.effort_lower"),
    ("composer.increaseEffort", "composer.effort_raise"),
    ("composer.mode", "composer.permissions"),
    ("composer.workspace", "composer.workspace"),
    ("composer.branch", "composer.branch"),
    ("composer.previousWorktree", "composer.previous_worktree"),
    ("modelPicker.toggle", "composer.model"),
    ("chat.new", "thread.new"),
    ("chat.newLocal", "thread.new_here"),
    ("chat.newWithoutProject", "thread.new_without_project"),
    ("chat.find", "thread.find"),
    ("editor.openFavorite", "thread.open_editor"),
    ("pullRequest.copyNumber", "thread.copy_pr"),
    ("thread.copyReference", "thread.copy_link"),
    ("thread.stop", "thread.stop"),
    ("thread.previous", "thread.previous"),
    ("thread.next", "thread.next"),
    ("thread.settle", "thread.settle"),
    ("thread.pin", "thread.pin"),
    ("thread.undo", "thread.undo"),
    ("thread.steerQueuedMessage", "queue.steer"),
    ("thread.editQueuedMessage", "queue.edit"),
];

/// Rules that T3 Code comes with and that RustyCrew does not have word for word.
const THEIR_DEFAULTS: &[(&str, &str, &str)] = &[
    ("mod+b", "sidebar.toggle", ""),
    ("mod+f6", "workspace.focusNext", ""),
    ("mod+shift+f6", "workspace.focusPrevious", ""),
    ("mod+alt+e", "rightPanel.toggleMaximized", ""),
    ("mod+shift+b", "threadPanel.toggle", "!terminalFocus"),
    ("ctrl+alt+[", "terminal.previous", "terminalFocus && !isMac"),
    ("ctrl+alt+]", "terminal.next", "terminalFocus && !isMac"),
    (
        "meta+shift+[",
        "terminal.previous",
        "terminalFocus && isMac",
    ),
    ("meta+shift+]", "terminal.next", "terminalFocus && isMac"),
    ("mod+w", "rightPanel.close", "!terminalFocus"),
    ("mod+shift+t", "view.reopenClosed", ""),
    ("mod+k", "commandPalette.toggle", "!terminalFocus"),
    (
        "escape",
        "thread.stop",
        "!terminalFocus && !previewFocus && (!editableFocus || (composerFocus && composerEmpty))",
    ),
    (
        "mod+shift+enter",
        "thread.steerQueuedMessage",
        "!terminalFocus",
    ),
    (
        "ctrl+enter",
        "thread.steerQueuedMessage",
        "!terminalFocus && (!editableFocus || composerFocus) && (isMac || !composerFocus || composerEmpty)",
    ),
    ("alt+arrowup", "thread.editQueuedMessage", "composerFocus"),
    (
        "mod+enter",
        "composer.sendAlternate",
        "composerFocus && turnRunning",
    ),
    (
        "mod+enter",
        "composer.sendBackground",
        "composerFocus && draftThreadRoute",
    ),
    (
        "mod+alt+enter",
        "composer.sendBackground",
        "composerFocus && draftThreadRoute",
    ),
    (
        "mod+alt+enter",
        "composer.sendAndNewThread",
        "composerFocus && !draftThreadRoute",
    ),
    (
        "mod+enter",
        "composer.sendAndNextThread",
        "composerFocus && !draftThreadRoute && !turnRunning",
    ),
    ("mod+shift+d", "composer.dictation", "!terminalFocus"),
    ("mod+f", "chat.find", "!terminalFocus && !previewFocus"),
    (
        "ctrl+shift+,",
        "composer.decreaseEffort",
        "!terminalFocus && !previewFocus && (!editableFocus || composerFocus)",
    ),
    (
        "ctrl+shift+.",
        "composer.increaseEffort",
        "!terminalFocus && !previewFocus && (!editableFocus || composerFocus)",
    ),
    ("mod+o", "editor.openFavorite", ""),
    ("mod+shift+[", "thread.previous", ""),
    ("mod+shift+]", "thread.next", ""),
    ("ctrl+tab", "thread.next", "isDesktop"),
    ("ctrl+shift+tab", "thread.previous", "isDesktop"),
    ("mod+z", "thread.undo", "!terminalFocus && !editableFocus"),
    ("c", "usage.cost", "usagePageOpen"),
    ("t", "usage.tokens", "usagePageOpen"),
    ("l", "usage.limits", "usagePageOpen"),
];

fn command_of(theirs: &str) -> Option<&str> {
    let same = |command: &str| command.starts_with("thread.jump.") && spec(command).is_some();
    let known = COMMANDS.iter().find(|(command, _)| *command == theirs);
    known
        .map(|(_, ours)| *ours)
        .or_else(|| same(theirs).then_some(theirs))
}

/// `mod++` is Ctrl and the plus key in T3 Code.
fn chord(key: &str) -> Result<Chord, String> {
    let key = key.trim();
    let named = match key.strip_suffix("++") {
        Some(before) => format!("{before}+plus"),
        None if key == "+" => "plus".into(),
        None => key.to_owned(),
    };
    named
        .parse::<Chord>()
        .map_err(|error| format!("{error}: T3 Code has “{key}”."))
}

fn condition(when: &str) -> Result<When, String> {
    let mut known = when.to_owned();
    for (theirs, ours) in NAMES {
        known = known.replace(theirs, ours);
    }
    let when = known
        .parse::<When>()
        .map_err(|error| format!("Its condition cannot be read: {error}."))?
        .without(&[]);
    if when.is_never() {
        return Err("It only works while the browser of T3 Code is open.".into());
    }
    Ok(when)
}

fn is_their_default(chord: &Chord, command: &str, when: &When) -> bool {
    if command.starts_with("thread.jump.") {
        return when.to_string() == "!modelPickerOpen && isDesktop";
    }
    THEIR_DEFAULTS.iter().any(|(key, of, default)| {
        *of == command
            && key.parse().as_ref() == Ok(chord)
            && condition(default).as_ref() == Ok(when)
    })
}

fn same_rule(a: &Keybinding, chord: &Chord, command: &str) -> bool {
    a.command == command && a.key.parse().as_ref() == Ok(chord)
}

fn when_of(rule: &Keybinding) -> When {
    let when: Result<When, _> = rule.when.as_deref().unwrap_or("").parse();
    when.map_or(When::Always, |when| when.without(&[]))
}

/// The other commands that these keys run in the same place.
fn also(rules: &[Keybinding], chord: &Chord, command: &str, when: &When) -> Vec<&'static str> {
    let mut titles: Vec<&'static str> = rules
        .iter()
        .filter(|rule| {
            rule.command != command
                && rule.key.parse().as_ref() == Ok(chord)
                && overlap(when, &when_of(rule))
        })
        .filter_map(|rule| Some(spec(&rule.command)?.title.en))
        .collect();
    titles.dedup();
    titles
}

/// Adds the chosen rules after those that are there, so that they win.
pub fn apply(next: &mut Settings, rules: &[Value], pick: Pick<'_>) -> Vec<ImportLine> {
    let mut lines: Vec<ImportLine> = Vec::new();
    for rule in rules.iter().take(MAX_RULES) {
        let part = |name: &str| rule.get(name).and_then(text).unwrap_or_default();
        let (key, theirs, when) = (part("key"), part("command"), part("when"));
        let id = format!("key:{key}:{theirs}:{when}");
        if lines.iter().any(|line| line.id == id) {
            continue;
        }
        lines.push(one(next, id, (key, theirs, when), pick));
    }
    if rules.len() > MAX_RULES {
        let why = format!("Only the first {MAX_RULES} shortcuts were read.");
        lines.push(blocked("key:rest".into(), "Other shortcuts", why));
    }
    lines
}

fn one(
    next: &mut Settings,
    id: String,
    (key, theirs, when): (&str, &str, &str),
    pick: Pick<'_>,
) -> ImportLine {
    let named = if theirs.is_empty() {
        "Unnamed shortcut"
    } else {
        theirs
    };
    let shown = |mut line: ImportLine| {
        if !key.is_empty() {
            line.changes.push(change("", None, key));
        }
        line
    };
    let Some(command) = command_of(theirs) else {
        let why = if theirs.starts_with("script.") {
            "Set it on the action itself: Settings > Projects > Edit actions."
        } else {
            "RustyCrew has no such command."
        };
        return shown(blocked(id, named, why));
    };
    let title = spec(command).map_or(named, |spec| spec.title.en);
    let (chord, when) = match chord(key).and_then(|chord| Ok((chord, condition(when)?))) {
        Ok(read) => read,
        Err(why) => return shown(blocked(id, title, why)),
    };
    let is_default = is_their_default(&chord, theirs, &when);
    let all: Vec<Keybinding> = defaults().into_iter().chain(changes(next)).collect();
    let in_force = keys::resolve(&all);
    let is_there = in_force
        .iter()
        .any(|rule| same_rule(rule, &chord, command) && (is_default || when_of(rule) == when));
    let written = when.to_string();
    let mut to = chord.to_string();
    if !written.is_empty() {
        to.push_str(&format!(" when {written}"));
    }
    let changes = vec![change("", None, to)];
    if is_there {
        return ImportLine {
            changes,
            ..line(id, title)
        };
    }
    let rule = Keybinding {
        key: chord.to_string(),
        command: command.into(),
        when: (!written.is_empty()).then_some(written.clone()),
    };
    let problem = check_chord(&chord, &written).err().or_else(|| {
        let fits = is_rule(&rule) && next.keybinding_rules.len() < MAX_KEYBINDINGS;
        (!fits).then(|| "It is too long, or there are too many shortcuts already.".to_owned())
    });
    if let Some(why) = problem {
        return ImportLine {
            changes,
            ..blocked(id, title, why)
        };
    }
    let mut notes = Vec::new();
    let others = also(&in_force, &chord, command, &when);
    if !others.is_empty() {
        notes.push(format!(
            "These keys also run “{}”. The imported shortcut wins where both apply.",
            others.join("”, “")
        ));
    }
    if is_default {
        notes.push("T3 Code comes with it.".into());
    }
    let wanted = !is_default;
    // The preview shows each line as if it were alone with those that are ticked.
    let takes = match pick {
        Pick::All => wanted,
        Pick::Only(_) => pick.has(&id),
    };
    if takes {
        next.keybinding_rules.push(rule);
    }
    ImportLine {
        state: ImportState::New,
        changes,
        notes,
        wanted,
        ..line(id, title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn preview(rules: Value) -> (Settings, Vec<ImportLine>) {
        let mut settings = Settings::default();
        let rules = rules.as_array().cloned().unwrap_or_default();
        let lines = apply(&mut settings, &rules, Pick::All);
        (settings, lines)
    }

    #[test]
    fn every_command_named_here_exists() {
        for (theirs, ours) in COMMANDS {
            assert!(spec(ours).is_some(), "{theirs}: {ours}");
        }
        for (key, command, when) in THEIR_DEFAULTS {
            assert!(command_of(command).is_some(), "{command}");
            assert!(
                chord(key).is_ok() && condition(when).is_ok(),
                "{key} {when}"
            );
        }
    }

    #[test]
    fn what_both_come_with_is_the_same() {
        let (settings, lines) = preview(json!([
            {"key": "mod+b", "command": "sidebar.toggle"},
            {"key": "mod+k", "command": "commandPalette.toggle", "when": "!terminalFocus"},
            {"key": "mod+f", "command": "chat.find", "when": "!terminalFocus && !previewFocus"},
            {"key": "mod+1", "command": "thread.jump.1", "when": "!modelPickerOpen && isDesktop"},
            {"key": "esc", "command": "thread.stop", "when": "!terminalFocus && !previewFocus && (!editableFocus || (composerFocus && composerEmpty))"},
        ]));
        for line in &lines {
            assert_eq!(line.state, ImportState::Same, "{line:?}");
        }
        assert!(settings.keybinding_rules.is_empty());
    }

    #[test]
    fn the_dictation_keys_come_over() {
        let (settings, lines) = preview(json!([
            {"key": "mod+shift+d", "command": "composer.dictation", "when": "!terminalFocus"},
            {"key": "mod+f8", "command": "composer.dictation"},
        ]));
        assert_eq!((lines[0].state, lines[0].wanted), (ImportState::New, false));
        assert_eq!((lines[1].state, lines[1].wanted), (ImportState::New, true));
        assert_eq!(settings.keybinding_rules[0].command, "composer.dictate");
        assert_eq!(settings.keybinding_rules.len(), 1);
    }

    #[test]
    fn what_only_t3_code_comes_with_is_proposed_but_not_ticked() {
        let (settings, lines) =
            preview(json!([{"key": "mod+f6", "command": "workspace.focusNext"}]));
        assert_eq!((lines[0].state, lines[0].wanted), (ImportState::New, false));
        assert!(settings.keybinding_rules.is_empty());
    }

    #[test]
    fn a_choice_of_the_user_is_taken_with_its_condition() {
        let (settings, lines) = preview(json!([
            {"key": "Mod++", "command": "chat.new", "when": "!terminalFocus && !previewOpen"},
            {"key": "mod+u", "command": "terminal.toggle"},
            {"key": "mod+u", "command": "terminal.toggle"},
        ]));
        assert_eq!(lines.len(), 2);
        assert_eq!(
            settings.keybinding_rules[0],
            Keybinding {
                key: "mod+plus".into(),
                command: "thread.new".into(),
                when: Some("!terminalFocus".into())
            }
        );
        assert!(lines[1].notes[0].contains("Open usage"), "{:?}", lines[1]);
        // The second time there is nothing left to do.
        let mut again = settings.clone();
        let rules = json!([{"key": "mod++", "command": "chat.new", "when": "!terminalFocus"}]);
        let lines = apply(&mut again, rules.as_array().unwrap(), Pick::All);
        assert_eq!(lines[0].state, ImportState::Same);
        assert_eq!(again, settings);
    }

    #[test]
    fn what_cannot_be_taken_says_why() {
        let (settings, lines) = preview(json!([
            {"key": "mod+r", "command": "preview.refresh", "when": "previewFocus"},
            {"key": "mod+f9", "command": "script.test.run"},
            {"key": "mod+y", "command": "chat.new", "when": "previewOpen"},
            {"key": "mod+y", "command": "chat.new", "when": "someday"},
            {"key": "mod+", "command": "chat.new"},
            {"key": "k", "command": "chat.new"},
            {"command": "chat.new"},
            {"key": 3},
            "text",
        ]));
        for line in &lines {
            assert_eq!(line.state, ImportState::Blocked, "{line:?}");
            assert!(!line.notes[0].is_empty() && !line.wanted);
        }
        // The last two name nothing: they are one line.
        assert_eq!(lines.len(), 8);
        assert!(settings.keybinding_rules.is_empty());
    }

    #[test]
    fn only_the_first_ones_are_read() {
        let rules: Vec<Value> = (0..=MAX_RULES)
            .map(|n| json!({"key": "mod+y", "command": format!("x.{n}")}))
            .collect();
        let (_, lines) = preview(rules.into());
        assert_eq!(lines.len(), MAX_RULES + 1);
        assert_eq!(lines[MAX_RULES].id, "key:rest");
    }
}
