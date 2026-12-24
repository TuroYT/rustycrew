//! Which tool calls the conversation shows, on this device.

use crate::prefs::storage;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

const KEY: &str = "rustycrew.tool_calls";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCalls {
    #[default]
    All,
    /// Those that failed, and the running ones.
    Failures,
    Hidden,
}

impl ToolCalls {
    pub const ALL: [Self; 3] = [Self::All, Self::Failures, Self::Hidden];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Failures => "Failures only",
            Self::Hidden => "Hidden",
        }
    }

    /// In a menu, where nothing else says what it is about.
    pub fn menu_label(self) -> &'static str {
        match self {
            Self::All => "Show all tool calls",
            Self::Failures => "Show failed tool calls only",
            Self::Hidden => "Hide tool calls",
        }
    }
}

fn chosen() -> ArcRwSignal<ToolCalls> {
    static CHOSEN: OnceLock<ArcRwSignal<ToolCalls>> = OnceLock::new();
    CHOSEN
        .get_or_init(|| ArcRwSignal::new(storage::get_json(KEY).unwrap_or_default()))
        .clone()
}

/// The choice of this device. Tracked.
pub fn tool_calls() -> ToolCalls {
    chosen().get()
}

/// Changes and stores it.
pub fn set_tool_calls(value: ToolCalls) {
    crate::state::put(&chosen(), value);
    storage::set(KEY, &value);
}
