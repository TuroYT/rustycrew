//! The lists of `docs/guide/` that come from this crate.

#[path = "../../../docs/generated.rs"]
mod generated;

use crate::{commands::CATALOG, keys::Chord, router::Section, settings::index::ALL};
use generated::{cell, check};
use std::fmt::Write;

/// Nine commands that differ by their digit take one line.
const JUMP: &str = "thread.jump.";

/// Where a shortcut applies, for a reader. Nothing for the usual place: anywhere but in a
/// terminal or a web page.
fn place(when: &str) -> Option<&'static str> {
    Some(match when {
        // not translated
        "" => "also in a terminal and a web page",
        // not translated
        "!browserFocus" => "also in a terminal",
        "!terminalFocus && !browserFocus"
        | "!terminalFocus && !browserFocus && !findFocus"
        | "!terminalFocus && !browserFocus && !composerSelection"
        | "!terminalFocus && !browserFocus && !modelPickerOpen"
        | "!terminalFocus && !browserFocus && !modelPickerOpen && !questionOpen"
        | "!terminalFocus && !browserFocus && !(composerFocus && composerEmpty)"
        | "threadOpen && !terminalFocus && !browserFocus" => return None,
        "terminalFocus" => "in a terminal",
        "rightPanelOpen" | "rightPanelOpen && !terminalFocus" => {
            // not translated
            "with the right panel open, also in a web page"
        }
        // not translated
        "!editableFocus && !terminalFocus && !browserFocus" => "outside a text field",
        // not translated
        "modalOpen && !editableFocus" => "with settings or usage open",
        // not translated
        "usagePageOpen" | "usagePageOpen && !editableFocus" => "on the usage page",
        // not translated
        "usagePageOpen && !isMac" => "on the usage page, Windows and Linux",
        // not translated
        "usagePageOpen && isMac" => "on the usage page, on a Mac",
        "!modalOpen && !terminalFocus && !browserFocus && (!editableFocus || composerFocus && composerEmpty)" =>
        {
            // not translated
            "with an empty message field"
        }
        // not translated
        "composerFocus && composerEmpty" => "in an empty message field",
        // not translated
        "composerFocus && threadOpen && !turnRunning" => "in the message field, no turn running",
        // not translated
        "composerFocus && threadOpen && turnRunning" => "in the message field, during a turn",
        "composerFocus && draftThreadRoute"
        | "composerFocus && draftThreadRoute && !threadOpen" => {
            // not translated
            "in the message field of a new thread"
        }
        other => panic!("say in docs/guide what the condition `{other}` means"),
    })
}

fn keys(keys: &[(&str, &str)]) -> String {
    let shown = keys.iter().map(|(chord, when)| {
        let chord: Chord = chord.parse().unwrap();
        let keys = format!("`{}`", chord.label(false));
        match place(when) {
            Some(place) => format!("{keys} ({place})"),
            None => keys,
        }
    });
    let shown = shown.collect::<Vec<_>>().join(", ");
    if shown.is_empty() {
        "none".into()
    } else {
        shown
    }
}

#[test]
fn the_shortcuts_of_the_guide_are_the_ones_of_the_program() {
    let mut text = String::new();
    let mut group = "";
    for spec in CATALOG {
        let (mut title, mut keys) = (spec.title.en.to_owned(), keys(spec.keys));
        match spec.id.strip_prefix(JUMP) {
            Some("1") => {
                title = title.replace('1', "1 to 9");
                let each = keys.split(", ");
                let each = each.map(|key| format!("{key} to {}", key.replace('1', "9")));
                keys = each.collect::<Vec<_>>().join(", ");
            }
            Some(_) => continue,
            None => {}
        }
        if spec.group.en != group {
            group = spec.group.en;
            write!(text, "\n### {group}\n\n| Action | Shortcut |\n|---|---|\n").unwrap();
        }
        writeln!(text, "| {} | {} |", cell(&title), keys).unwrap();
    }
    check("keyboard-shortcuts.md", "shortcuts", &text);
}

#[test]
fn the_settings_of_the_guide_are_the_ones_of_the_program() {
    let mut text = String::new();
    for section in Section::ALL {
        let entries: Vec<_> = ALL.iter().filter(|e| e.section == *section).collect();
        if entries.is_empty() {
            continue;
        }
        write!(
            text,
            // not translated
            "\n### {}\n\n| Setting | What it does |\n|---|---|\n",
            section.label()
        )
        .unwrap();
        for entry in entries {
            writeln!(
                text,
                "| {} | {} |",
                cell(entry.title.en),
                cell(entry.hint.en)
            )
            .unwrap();
        }
    }
    check("settings-and-data.md", "settings", &text);
}
