//! What T3 Code keeps for each window and RustyCrew for each browser. The server cannot see what
//! a browser has: the client compares these lines, and writes the chosen ones.

use super::{Profile, blocked, change, line, text};
use rustycrew_proto::{ImportLine, ImportPref, ImportState, pref_words};
use serde_json::Value;

enum Read {
    Flag,
    Number(i64, i64),
    Font,
    /// What T3 Code says, and what RustyCrew stores for it, as JSON.
    Words(&'static [(&'static str, &'static str)]),
}

struct Row {
    /// In T3 Code.
    key: &'static str,
    /// In the preferences of RustyCrew.
    pref: &'static str,
    title: &'static str,
    /// What T3 Code has when nobody chose, as JSON. Its file holds it too.
    default: &'static str,
    read: Read,
}

const fn row(
    key: &'static str,
    pref: &'static str,
    title: &'static str,
    default: &'static str,
    read: Read,
) -> Row {
    Row {
        key,
        pref,
        title,
        default,
        read,
    }
}

const ROWS: &[Row] = &[
    row(
        "defaultAppearance",
        "theme",
        "Color scheme",
        "\"\"",
        Read::Words(&[
            ("light", "\"light\""),
            ("dark", "\"dark\""),
            ("system", "\"system\""),
        ]),
    ),
    row(
        "appearanceContrast",
        "contrast",
        "Contrast",
        "100",
        Read::Number(50, 200),
    ),
    row(
        "chatWidth",
        "chat_width",
        "Chat width",
        "\"comfortable\"",
        Read::Words(&[
            ("comfortable", "\"comfortable\""),
            ("wide", "\"wide\""),
            ("full", "\"full\""),
        ]),
    ),
    row(
        "fontSizeInterface",
        "interface_size",
        "Interface text size",
        "16",
        Read::Number(12, 20),
    ),
    row(
        "fontSizePrompt",
        "prompt_size",
        "Message text size",
        "14",
        Read::Number(12, 20),
    ),
    row(
        "fontSizeCode",
        "code_size",
        "Code text size",
        "13",
        Read::Number(10, 18),
    ),
    row(
        "fontSizeTerminal",
        "terminal_font_size",
        "Terminal text size",
        "12",
        Read::Number(8, 24),
    ),
    row(
        "fontFamilySans",
        "interface_font",
        "Interface font",
        "\"\"",
        Read::Font,
    ),
    row(
        "fontFamilyComposer",
        "prompt_font",
        "Prompt font",
        "\"\"",
        Read::Font,
    ),
    row(
        "fontFamilyCode",
        "code_font",
        "Code font",
        "\"\"",
        Read::Font,
    ),
    row(
        "fontFamilyTerminal",
        "terminal_font",
        "Terminal font",
        "\"\"",
        Read::Font,
    ),
    row(
        "fontSmoothing",
        "font_smoothing",
        "Font smoothing",
        "true",
        Read::Flag,
    ),
    row(
        "sharedPanelWidth",
        "shared_panel_width",
        "Shared panel width",
        "false",
        Read::Flag,
    ),
    row(
        "effortDisplay",
        "effort_display",
        "Effort display",
        "\"label\"",
        Read::Words(&[("label", "\"word\""), ("bars", "\"bars\"")]),
    ),
    row(
        "persistComposerContextStrip",
        "composer_context",
        "Composer context",
        "false",
        Read::Flag,
    ),
    row("wordWrap", "wrap_code", "Word wrap", "true", Read::Flag),
    row(
        "sendShortcut",
        "send_key",
        "Send shortcut",
        "\"enter\"",
        Read::Words(&[("enter", "\"enter\""), ("mod-enter", "\"mod_enter\"")]),
    ),
    row(
        "followUpBehavior",
        "follow_up",
        "Follow-up behavior",
        "\"steer\"",
        Read::Words(&[("queue", "\"queue\""), ("steer", "\"steer\"")]),
    ),
    row(
        "toolCallVisibility",
        "tool_calls",
        "Tool calls in chat",
        "\"showAll\"",
        Read::Words(&[
            ("showAll", "\"all\""),
            ("hideSuccessful", "\"failures\""),
            ("hideAll", "\"hidden\""),
            ("zen", "\"hidden\""),
        ]),
    ),
    row(
        "openThreadsAtLastUserMessage",
        "open_at_last_message",
        "Open threads at your last message",
        "false",
        Read::Flag,
    ),
    row(
        "diffLayout",
        "diff_layout",
        "Diff layout",
        "\"stacked\"",
        Read::Words(&[("stacked", "\"unified\""), ("split", "\"split\"")]),
    ),
    row(
        "diffColorScheme",
        "diff_colors",
        "Diff colors",
        "\"red-green\"",
        Read::Words(&[
            ("red-green", "\"red_green\""),
            ("blue-orange", "\"blue_orange\""),
        ]),
    ),
    row(
        "diffIgnoreWhitespace",
        "diff_ignore_whitespace",
        "Hide whitespace changes",
        "true",
        Read::Flag,
    ),
    row(
        "diffFilesCollapsed",
        "diff_files_collapsed",
        "Collapse files by default",
        "true",
        Read::Flag,
    ),
    row(
        "proactivePanelsEnabled",
        "proactive_panels",
        "Open changes panels proactively",
        "false",
        Read::Flag,
    ),
    row(
        "confirmThreadUnpin",
        "confirm_unpin",
        "Unpin confirmation",
        "false",
        Read::Flag,
    ),
    row(
        "confirmThreadArchive",
        "confirm_archive",
        "Archive confirmation",
        "false",
        Read::Flag,
    ),
    row(
        "confirmThreadDelete",
        "confirm_delete",
        "Delete confirmation",
        "true",
        Read::Flag,
    ),
    row(
        "confirmTerminalClose",
        "confirm_terminal_close",
        "Terminal close confirmation",
        "true",
        Read::Flag,
    ),
    row(
        "notificationMode",
        "notifications",
        "Thread notifications",
        "\"off\"",
        Read::Words(&[
            ("off", "false"),
            ("notifications", "true"),
            ("notifications-and-sound", "true"),
        ]),
    ),
    row(
        "notificationsOnlyWhenNeeded",
        "notify_only_waiting",
        "Only when a thread needs you",
        "false",
        Read::Flag,
    ),
    row(
        "inAppNotificationsEnabled",
        "notify_in_app",
        "In-app notifications",
        "false",
        Read::Flag,
    ),
    row(
        "usageLimitsShowUsed",
        "usage_show_used",
        "Show usage consumed",
        "false",
        Read::Flag,
    ),
    row(
        "timestampFormat",
        "time_format",
        "Time format",
        "\"locale\"",
        Read::Words(&[
            ("locale", "\"system\""),
            ("12-hour", "\"twelve\""),
            ("24-hour", "\"twenty_four\""),
        ]),
    ),
    row(
        "sidebarProjectSortOrder",
        "project_order",
        "Order of projects",
        "\"updated_at\"",
        Read::Words(&[
            ("updated_at", "\"activity\""),
            ("created_at", "\"created\""),
            ("manual", "\"manual\""),
        ]),
    ),
    row(
        "sidebarWorkingShelfEnabled",
        "working_shelf",
        "Working shelf",
        "true",
        Read::Flag,
    ),
];

impl Read {
    fn value(&self, value: &Value) -> Result<Value, String> {
        let unknown = || "RustyCrew has no such choice here.".to_owned();
        match self {
            Self::Flag => value.as_bool().map(Value::from).ok_or_else(unknown),
            Self::Number(least, most) => {
                let number = value.as_f64().ok_or_else(unknown)?.round() as i64;
                if (*least..=*most).contains(&number) {
                    Ok(number.into())
                } else {
                    Err(format!("{number} is not between {least} and {most}."))
                }
            }
            Self::Font => {
                let font = value.as_str().ok_or_else(unknown)?.trim();
                let fits = font.chars().count() <= 200 && !font.contains(char::is_control);
                fits.then(|| font.into())
                    .ok_or_else(|| "This is not the name of a font.".into())
            }
            Self::Words(words) => {
                let word = value.as_str().ok_or_else(unknown)?;
                let known = words.iter().find(|(theirs, _)| *theirs == word);
                let (_, ours) = known.ok_or_else(unknown)?;
                serde_json::from_str(ours).map_err(|_| unknown())
            }
        }
    }
}

/// One line for each preference that the files of T3 Code name. What it has by default is
/// proposed, not ticked: nobody chose it.
pub fn lines(profile: &Profile) -> Vec<ImportLine> {
    let named = ROWS
        .iter()
        .filter_map(|row| Some((row, profile.get(row.key)?)));
    named
        // The colour scheme of each window, which only the window knows.
        .filter(|(row, value)| row.pref != "theme" || text(value).is_some())
        .map(|(row, value)| {
            let id = format!("pref:{}", row.pref);
            let ours = match row.read.value(value) {
                Ok(ours) => ours,
                Err(why) => return blocked(id, row.title, why),
            };
            let default = serde_json::from_str(row.default).ok();
            let is_default =
                default.is_some_and(|value| row.read.value(&value).as_ref() == Ok(&ours));
            ImportLine {
                state: ImportState::Change,
                changes: vec![change("", None, pref_words(row.pref, &ours))],
                notes: is_default
                    .then(|| "Nobody changed it in T3 Code.".to_owned())
                    .into_iter()
                    .collect(),
                wanted: !is_default,
                pref: Some(ImportPref {
                    key: row.pref.into(),
                    value: ours,
                }),
                ..line(id, row.title)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::IMPORT_PREFS;
    use serde_json::json;

    #[test]
    fn the_client_is_tested_with_every_preference_named_here() {
        for row in ROWS {
            let known = IMPORT_PREFS.iter().find(|(pref, _)| *pref == row.pref);
            let (_, values) = known.unwrap_or_else(|| panic!("{} is not listed", row.pref));
            let expected: Vec<String> = match &row.read {
                Read::Flag => vec!["true".into(), "false".into()],
                Read::Number(least, most) => vec![least.to_string(), most.to_string()],
                Read::Words(words) => words.iter().map(|(_, ours)| (*ours).into()).collect(),
                Read::Font => Vec::new(),
            };
            for value in expected {
                assert!(values.contains(&value.as_str()), "{} {value}", row.pref);
            }
        }
        assert_eq!(IMPORT_PREFS.len(), ROWS.len());
    }

    #[test]
    fn every_default_and_every_word_can_be_read() {
        for row in ROWS {
            let default: Value = serde_json::from_str(row.default).expect(row.key);
            if row.key != "defaultAppearance" {
                assert!(row.read.value(&default).is_ok(), "{}", row.key);
            }
            if let Read::Words(words) = &row.read {
                for (theirs, _) in *words {
                    assert!(row.read.value(&json!(theirs)).is_ok(), "{theirs}");
                }
            }
        }
    }

    #[test]
    fn numbers_and_fonts_have_limits() {
        let size = Read::Number(12, 20);
        assert_eq!(size.value(&json!(12)), Ok(json!(12)));
        assert_eq!(size.value(&json!(20.0)), Ok(json!(20)));
        for bad in [json!(11), json!(21), json!("14"), json!(1e300)] {
            assert!(size.value(&bad).is_err(), "{bad}");
        }
        assert_eq!(
            Read::Font.value(&json!(" Été Mono ")),
            Ok(json!("Été Mono"))
        );
        assert!(Read::Font.value(&json!("x".repeat(201))).is_err());
        assert!(Read::Font.value(&json!("a\nb")).is_err());
        assert!(Read::Flag.value(&json!("true")).is_err());
    }
}
