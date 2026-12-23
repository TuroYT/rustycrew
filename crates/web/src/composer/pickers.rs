//! Model, effort, permission mode and plan. Styles: `styles/composer.css`.

use crate::app::use_app;
use crate::ui::{Select, SelectOption};
use leptos::prelude::*;
use rustycrew_proto::rpc::ThreadPatch;
use rustycrew_proto::{PermissionMode, ThreadId};

/// The settings of the next turn of a thread. Offer what `Capabilities` allows; never
/// test an agent's name.
#[component]
pub fn Pickers(thread_id: ThreadId) -> impl IntoView {
    let app = use_app();
    let id = StoredValue::new(thread_id);
    let config = Memo::new(move |_| id.with_value(|id| app.shell.thread(id)).map(|t| t.config));
    let modes = Memo::new(move |_| {
        let agent = config
            .get()
            .and_then(|config| app.shell.agent(&config.agent));
        agent
            .map(|agent| agent.capabilities.modes)
            .unwrap_or_default()
    });
    let slug = |mode: PermissionMode| format!("{mode:?}");
    let options = Signal::derive(move || {
        let option = |mode: &PermissionMode| SelectOption {
            hint: mode.hint().into(),
            ..SelectOption::new(slug(*mode), mode.label())
        };
        modes.get().iter().map(option).collect::<Vec<_>>()
    });
    let change = move |picked: String| {
        let mode = PermissionMode::ALL
            .into_iter()
            .find(|mode| slug(*mode) == picked);
        if let (Some(mut config), Some(mode)) = (config.get_untracked(), mode) {
            config.mode = mode;
            let patch = ThreadPatch {
                config: Some(config),
                ..ThreadPatch::default()
            };
            app.patch(&id.get_value(), patch);
        }
    };
    view! {
        <Select
            label="Permission mode" quiet=true options
            value=Signal::derive(move || config.get().map(|c| slug(c.mode)).unwrap_or_default())
            on_change=change
        />
    }
}
