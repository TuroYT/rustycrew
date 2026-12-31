//! What another program on the machine was set up with, and what of it to take over.
//!
//! The server reads and compares. A plan never holds the value of an environment variable,
//! only its name. What a browser keeps for itself is not known to the server: those lines carry
//! an [`ImportPref`], which the client compares and writes by itself.

use crate::UntrustedFolder;
use rustycrew_i18n::{Text, common, t, text};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where T3 Code keeps its data on this machine.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportSource {
    /// The caller is on the machine itself. Nobody else may import.
    pub here: bool,
    /// `None` when there is none in the usual places.
    pub folder: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportArea {
    Projects,
    Agents,
    Settings,
    Shortcuts,
    /// What a newer peer says that this version does not know.
    #[serde(other)]
    Unknown,
}

impl ImportArea {
    pub fn label(self) -> &'static str {
        match self {
            Self::Projects => common::PROJECTS.get(),
            Self::Agents => t!("Agents", "Agents"),
            Self::Settings => common::SETTINGS.get(),
            Self::Shortcuts => t!("Keyboard shortcuts", "Raccourcis clavier"),
            Self::Unknown => t!("Other", "Autre"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportState {
    New,
    Change,
    /// Already like this in RustyCrew.
    Same,
    /// Cannot be imported: the notes say why.
    /// Also what a newer peer says that this version does not know.
    #[default]
    #[serde(other)]
    Blocked,
}

impl ImportState {
    /// Whether there is something to import.
    pub fn is_open(self) -> bool {
        matches!(self, Self::New | Self::Change)
    }
}

/// One value of a line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportChange {
    /// Empty when the title of the line says it.
    pub label: String,
    /// What RustyCrew has now. `None` when it has nothing there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub to: String,
}

/// A preference of the browser: its name in there and the value it gets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportPref {
    pub key: String,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportLine {
    /// Names the line in [`ImportApply`](crate::rpc::ImportApply).
    pub id: String,
    pub title: String,
    pub state: ImportState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<ImportChange>,
    /// Why it cannot be imported, or what to know before doing it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Whether to propose it ticked.
    #[serde(default)]
    pub wanted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pref: Option<ImportPref>,
    /// The folder that becomes a project, which a person has to vouch for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untrusted: Option<UntrustedFolder>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportGroup {
    pub area: ImportArea,
    pub lines: Vec<ImportLine>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportPlan {
    pub folder: String,
    pub groups: Vec<ImportGroup>,
    /// What could not be read, and what T3 Code keeps elsewhere.
    pub notes: Vec<String>,
    /// What is set there and has no equivalent here.
    pub left_out: Vec<String>,
}

impl ImportPlan {
    pub fn lines(&self) -> impl Iterator<Item = &ImportLine> {
        self.groups.iter().flat_map(|group| &group.lines)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportResult {
    pub done: Vec<ImportLine>,
    /// Their notes say what went wrong.
    pub failed: Vec<ImportLine>,
}

/// The preferences of the browser that an import can name, with values it may give them, as
/// JSON. The server is tested to name no other, the client to have them all.
pub const IMPORT_PREFS: &[(&str, &[&str])] = &[
    ("theme", &["\"light\"", "\"dark\"", "\"system\""]),
    ("contrast", &["50", "200"]),
    ("chat_width", &["\"comfortable\"", "\"wide\"", "\"full\""]),
    ("interface_size", &["12", "20"]),
    ("prompt_size", &["12", "20"]),
    ("code_size", &["10", "18"]),
    ("terminal_font_size", &["8", "24"]),
    ("interface_font", &["\"Été\""]),
    ("prompt_font", &["\"Été\""]),
    ("code_font", &["\"Été\""]),
    ("terminal_font", &["\"Été\""]),
    ("font_smoothing", &["true", "false"]),
    ("shared_panel_width", &["true", "false"]),
    ("effort_display", &["\"word\"", "\"bars\""]),
    ("composer_context", &["true", "false"]),
    ("wrap_code", &["true", "false"]),
    ("send_key", &["\"enter\"", "\"mod_enter\""]),
    ("follow_up", &["\"queue\"", "\"steer\""]),
    ("tool_calls", &["\"all\"", "\"failures\"", "\"hidden\""]),
    ("open_at_last_message", &["true", "false"]),
    ("diff_layout", &["\"unified\"", "\"split\""]),
    ("diff_colors", &["\"red_green\"", "\"blue_orange\""]),
    ("diff_ignore_whitespace", &["true", "false"]),
    ("diff_files_collapsed", &["true", "false"]),
    ("proactive_panels", &["true", "false"]),
    ("confirm_unpin", &["true", "false"]),
    ("confirm_archive", &["true", "false"]),
    ("confirm_delete", &["true", "false"]),
    ("confirm_terminal_close", &["true", "false"]),
    ("notifications", &["true", "false"]),
    ("notify_only_waiting", &["true", "false"]),
    ("notify_in_app", &["true", "false"]),
    ("usage_show_used", &["true", "false"]),
    (
        "time_format",
        &["\"system\"", "\"twelve\"", "\"twenty_four\""],
    ),
    (
        "project_order",
        &["\"activity\"", "\"created\"", "\"manual\""],
    ),
    ("working_shelf", &["true", "false"]),
];

/// The value of a preference as the settings call it.
pub fn pref_words(key: &str, value: &Value) -> String {
    match value {
        Value::Bool(true) => t!("On", "Activé").to_owned(),
        Value::Bool(false) => t!("Off", "Désactivé").to_owned(),
        Value::String(text) if text.is_empty() => common::DEFAULT.get().to_owned(),
        Value::String(text) if key.ends_with("_font") => text.clone(),
        Value::String(text) => {
            if let Some(words) = known_words(key, text) {
                return words.get().to_owned();
            }
            // A value of a newer server: show it as it is written.
            let words = text.replace('_', " ");
            let mut letters = words.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        }
        other => other.to_string(),
    }
}

/// The words for the values of [`IMPORT_PREFS`] that are not numbers or names of fonts.
fn known_words(key: &str, value: &str) -> Option<Text> {
    Some(match (key, value) {
        ("theme", "light") => text!("Light", "Clair"),
        ("theme", "dark") => text!("Dark", "Sombre"),
        ("theme", "system") => text!("System", "Système"),
        ("chat_width", "comfortable") => text!("Comfortable", "Confortable"),
        ("chat_width", "wide") => text!("Wide", "Large"),
        ("chat_width", "full") => text!("Full", "Pleine largeur"),
        ("effort_display", "word") => text!("Word", "Mot"),
        ("effort_display", "bars") => text!("Bars", "Barres"),
        ("send_key", "enter") => text!("Enter", "Entrée"),
        ("send_key", "mod_enter") => text!("Ctrl or Cmd+Enter", "Ctrl ou Cmd+Entrée"),
        ("follow_up", "queue") => text!("Queue", "Mettre en file"),
        ("follow_up", "steer") => text!("Steer", "Réorienter"),
        ("tool_calls", "all") => text!("All", "Tout afficher"),
        ("tool_calls", "failures") => text!("Failures", "Masquer les réussis"),
        ("tool_calls", "hidden") => text!("Hidden", "Zen"),
        ("diff_layout", "unified") => text!("Unified", "Unifié"),
        ("diff_layout", "split") => text!("Split", "Côte à côte"),
        ("diff_colors", "red_green") => text!("Red green", "Rouge et vert"),
        ("diff_colors", "blue_orange") => text!("Blue orange", "Bleu et orange"),
        ("time_format", "system") => text!("System", "Celui du système"),
        ("time_format", "twelve") => text!("12-hour", "12 heures"),
        ("time_format", "twenty_four") => text!("24-hour", "24 heures"),
        ("project_order", "activity") => text!("Activity", "Dernière activité"),
        ("project_order", "created") => text!("Created", "Date d’ajout"),
        ("project_order", "manual") => text!("Manual", "Manuel"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preferences_read_like_the_settings() {
        for (key, value, words) in [
            ("wrap_code", json!(true), "On"),
            ("contrast", json!(120), "120"),
            ("code_font", json!("JetBrains Mono_2"), "JetBrains Mono_2"),
            ("code_font", json!(""), "Default"),
            ("diff_colors", json!("blue_orange"), "Blue orange"),
            ("time_format", json!("twenty_four"), "24-hour"),
        ] {
            assert_eq!(pref_words(key, &value), words);
        }
    }

    #[test]
    fn every_word_a_preference_takes_has_its_text() {
        for (key, values) in IMPORT_PREFS
            .iter()
            .filter(|(key, _)| !key.ends_with("_font"))
        {
            for value in *values {
                if let Ok(Value::String(value)) = serde_json::from_str(value) {
                    assert!(known_words(key, &value).is_some(), "{key} {value}");
                }
            }
        }
    }

    #[test]
    fn what_a_newer_server_says_can_be_read() {
        let area: ImportArea = serde_json::from_value(json!("themes")).unwrap();
        let state: ImportState = serde_json::from_value(json!("merge")).unwrap();
        assert_eq!((area, state), (ImportArea::Unknown, ImportState::Blocked));
    }
}
