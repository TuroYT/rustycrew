//! Preferences of this device, kept in the browser.

use crate::router::PanelTab;
use leptos::prelude::*;
use rustycrew_proto::rpc::Delivery;
use rustycrew_proto::{ProjectId, RunConfig, WorkspaceKind};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// Also read by the inline script of `index.html`.
const KEY: &str = "rustycrew.prefs";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendKey {
    /// Enter sends, Shift+Enter starts a line.
    #[default]
    Enter,
    /// Ctrl or Cmd with Enter sends, Enter starts a line.
    ModEnter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffLayout {
    #[default]
    Unified,
    Split,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrefsData {
    pub theme: Theme,
    pub sidebar_open: bool,
    /// Sizes are in CSS pixels.
    pub sidebar_width: f64,
    pub panel_width: f64,
    pub drawer_height: f64,
    pub drawer_open: bool,
    /// Tab shown when the panel opens without saying which.
    pub last_panel: PanelTab,
    /// Projects folded in the sidebar.
    pub collapsed: BTreeSet<ProjectId>,
    /// Projects whose settled threads are listed.
    pub settled_open: BTreeSet<ProjectId>,
    pub send_key: SendKey,
    /// What the send key does while a turn runs. The other way takes Alt.
    pub follow_up: Delivery,
    pub diff_layout: DiffLayout,
    pub diff_ignore_whitespace: bool,
    pub wrap_code: bool,
    pub terminal_font_size: u8,
    /// Notify when a thread needs the user or ends while the page is hidden.
    pub notifications: bool,
    /// Last choices in the new thread screen.
    pub last_project: Option<ProjectId>,
    pub last_config: Option<RunConfig>,
    pub last_workspace: Option<WorkspaceKind>,
}

impl Default for PrefsData {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            sidebar_open: true,
            sidebar_width: 272.0,
            panel_width: 520.0,
            drawer_height: 260.0,
            drawer_open: false,
            last_panel: PanelTab::Diff,
            collapsed: BTreeSet::new(),
            settled_open: BTreeSet::new(),
            send_key: SendKey::Enter,
            follow_up: Delivery::Queue,
            diff_layout: DiffLayout::Unified,
            diff_ignore_whitespace: false,
            wrap_code: false,
            terminal_font_size: 13,
            notifications: false,
            last_project: None,
            last_config: None,
            last_workspace: None,
        }
    }
}

/// Reads stored preferences field by field: one unreadable value, from another
/// version for instance, falls back to its default without losing the others.
fn lenient(stored: &str) -> PrefsData {
    let Ok(Value::Object(stored)) = serde_json::from_str(stored) else {
        return PrefsData::default();
    };
    let mut kept = Map::new();
    for (key, value) in stored {
        let alone = Map::from_iter([(key.clone(), value.clone())]);
        if serde_json::from_value::<PrefsData>(Value::Object(alone)).is_ok() {
            kept.insert(key, value);
        }
    }
    serde_json::from_value(Value::Object(kept)).unwrap_or_default()
}

#[derive(Clone, Copy)]
pub struct Prefs(RwSignal<PrefsData>);

impl Prefs {
    /// Loads the preferences and follows changes made in other tabs.
    pub fn start() -> Self {
        let load = || storage::get(KEY).map_or_else(PrefsData::default, |text| lenient(&text));
        let prefs = Self(RwSignal::new(load()));
        window_event_listener(leptos::ev::storage, move |event| {
            if event.key().as_deref() == Some(KEY) {
                prefs.0.set(load());
            }
        });
        let theme = prefs.memo(|p| p.theme);
        Effect::new(move || apply_theme(theme.get()));
        prefs
    }

    /// Reads and tracks. Use [`Prefs::memo`] where unrelated changes must not rerun a view.
    pub fn with<T>(&self, read: impl FnOnce(&PrefsData) -> T) -> T {
        self.0.with(read)
    }

    pub fn with_untracked<T>(&self, read: impl FnOnce(&PrefsData) -> T) -> T {
        self.0.with_untracked(read)
    }

    pub fn memo<T: PartialEq + Send + Sync + 'static>(
        &self,
        read: impl Fn(&PrefsData) -> T + Send + Sync + 'static,
    ) -> Memo<T> {
        let data = self.0;
        Memo::new(move |_| data.with(&read))
    }

    /// Changes and stores the preferences.
    pub fn update(&self, change: impl FnOnce(&mut PrefsData)) {
        self.preview(change);
        self.0.with_untracked(|data| storage::set(KEY, data));
    }

    /// Changes them without storing, for values that move with the pointer.
    pub fn preview(&self, change: impl FnOnce(&mut PrefsData)) {
        self.0.update(change);
    }
}

/// `index.html` does the same before the first paint.
fn apply_theme(theme: Theme) {
    let Some(root) = document().document_element() else {
        return;
    };
    let name = match theme {
        Theme::System => {
            let _ = root.remove_attribute("data-theme");
            return;
        }
        Theme::Light => "light",
        Theme::Dark => "dark",
    };
    let _ = root.set_attribute("data-theme", name);
}

/// `localStorage`, which may be missing, full or blocked. Failures are silent: the
/// value is then simply not remembered.
pub mod storage {
    use super::*;

    fn store() -> Option<web_sys::Storage> {
        window().local_storage().ok().flatten()
    }

    pub fn get(key: &str) -> Option<String> {
        store()?.get_item(key).ok().flatten()
    }

    pub fn get_json<T: DeserializeOwned>(key: &str) -> Option<T> {
        serde_json::from_str(&get(key)?).ok()
    }

    pub fn set(key: &str, value: &impl Serialize) {
        if let (Some(store), Ok(text)) = (store(), serde_json::to_string(value)) {
            let _ = store.set_item(key, &text);
        }
    }

    pub fn remove(key: &str) {
        if let Some(store) = store() {
            let _ = store.remove_item(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_round_trip() {
        let mut data = PrefsData {
            theme: Theme::Dark,
            panel_width: 401.5,
            ..PrefsData::default()
        };
        data.collapsed.insert("p".into());
        assert_eq!(lenient(&serde_json::to_string(&data).unwrap()), data);
    }

    #[test]
    fn unreadable_values_fall_back_one_by_one() {
        let data = lenient(
            r#"{"theme":"sepia","panel_width":"wide","sidebar_width":300,"unknown":1,"drawer_open":true}"#,
        );
        assert_eq!(data.theme, Theme::System);
        assert_eq!(data.panel_width, 520.0);
        assert_eq!(data.sidebar_width, 300.0);
        assert!(data.drawer_open);
    }

    #[test]
    fn broken_storage_means_defaults() {
        for text in ["", "null", "[]", "{", "3"] {
            assert_eq!(lenient(text), PrefsData::default(), "{text}");
        }
    }
}
