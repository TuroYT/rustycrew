//! Settings: writing to an agent. All of it is kept on this device.

use super::controls::{Group, Setting};
use super::save::Status;
use crate::app::use_app;
use crate::prefs::SendKey;
use crate::ui::Segmented;
use leptos::prelude::*;
use rustycrew_proto::rpc::Delivery;

#[component]
pub fn Chat() -> impl IntoView {
    let app = use_app();
    let mod_enter = if app.commands.is_mac() {
        "Cmd+Enter"
    } else {
        "Ctrl+Enter"
    };
    let send_key = setting_status();
    let follow_up = setting_status();
    view! {
        <Group title="Sending messages">
            <Setting label="Send with" status=send_key hint="This device only.">
                <Segmented
                    label="Send with"
                    options=vec![(SendKey::Enter, "Enter"), (SendKey::ModEnter, mod_enter)]
                    value=app.prefs.memo(|p| p.send_key)
                    on_change=move |key| app.prefs.update(|p| p.send_key = key)
                />
            </Setting>
            <Setting
                label="Sending while the agent works" status=follow_up
                hint="What the send key does during a turn. Holding Alt does the other one. This device only."
            >
                <Segmented
                    label="Sending while the agent works"
                    options=vec![(Delivery::Queue, "Queue it"), (Delivery::Steer, "Send it now")]
                    value=app.prefs.memo(|p| p.follow_up)
                    on_change=move |delivery| app.prefs.update(|p| p.follow_up = delivery)
                />
            </Setting>
        </Group>
    }
}

/// A status for a setting that is stored on this device and so cannot fail.
fn setting_status() -> RwSignal<Status> {
    RwSignal::new(Status::Idle)
}
