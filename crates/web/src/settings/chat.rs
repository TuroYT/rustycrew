//! Settings: writing to an agent and reading what it does. All of it is kept on this
//! device.

use super::controls::{Block, ChoiceRow, Pref, Row, SwitchRow, choices};
use super::index;
use crate::app::use_app;
use crate::prefs::{SendKey, ToolCalls};
use crate::ui::{Select, SelectOption, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{Delivery, EditorsList};

#[component]
pub fn Chat() -> impl IntoView {
    let app = use_app();
    let mod_enter = if app.commands.is_mac() {
        t!("Cmd+Enter", "Cmd+Entrée")
    } else {
        t!("Ctrl+Enter", "Ctrl+Entrée")
    };
    view! {
        <Block title={t!("Composer", "Saisie")}>
            <ChoiceRow
                entry=&index::SEND_KEY binding=Pref::new(|p| p.send_key, |p, v| p.send_key = v)
                options=vec![(SendKey::Enter, t!("Enter", "Entrée")), (SendKey::ModEnter, mod_enter)]
            />
            <SwitchRow entry=&index::RESIZE_IMAGES binding=Pref::new(|p| p.resize_images, |p, v| p.resize_images = v)/>
        </Block>
        <Block title={t!("Follow-ups", "Suivis")}>
            <ChoiceRow
                entry=&index::FOLLOW_UP binding=Pref::new(|p| p.follow_up, |p, v| p.follow_up = v)
                options=vec![(Delivery::Steer, t!("Steer", "Réorienter")), (Delivery::Queue, t!("Queue", "Mettre en file"))]
            />
        </Block>
        <Block title={t!("Activity", "Activité")}>
            <ChoiceRow
                entry=&index::TOOL_CALLS binding=Pref::new(|p| p.tool_calls, |p, v| p.tool_calls = v)
                options=choices(ToolCalls::ALL, ToolCalls::label)
            />
        </Block>
        <Block title={t!("File links", "Liens de fichiers")}>
            <EditorRow/>
        </Block>
        <Block title={t!("Opening threads", "Ouverture des fils")}>
            <SwitchRow entry=&index::OPEN_AT_LAST binding=Pref::new(|p| p.open_at_last_message, |p, v| p.open_at_last_message = v)/>
        </Block>
    }
}

/// The editor that "Open in" uses, among those the server found on its machine.
#[component]
fn EditorRow() -> impl IntoView {
    let app = use_app();
    let editors = RwSignal::new(None::<Vec<SelectOption>>);
    if untrack(|| app.shell.full_access()) {
        spawn_local(async move {
            let list = app.net.call(EditorsList {}).await.unwrap_or_default();
            let options = list
                .into_iter()
                .map(|editor| SelectOption::new(editor.id, editor.name))
                .collect();
            let _ = editors.try_set(Some(options));
        });
    } else {
        editors.set(Some(Vec::new()));
    }
    let chosen = app
        .prefs
        .memo(|p| p.default_editor.clone().unwrap_or_default());
    let changed = Signal::derive(move || !chosen.get().is_empty());
    let options = Signal::derive(move || {
        let mut all = vec![SelectOption::new(
            "",
            t!("First one found", "Le premier trouvé"),
        )];
        all.extend(editors.get().unwrap_or_default());
        all
    });
    let none_found = move || editors.get().is_some_and(|list| list.is_empty());
    view! {
        <Row
            words=&index::DEFAULT_EDITOR changed
            on_reset=move |()| app.prefs.update(|p| p.default_editor = None)
            note=move || none_found().then_some(t!("No editor was found. Editors are offered only when RustyCrew runs on the computer you are using.", "Aucun éditeur trouvé. Les éditeurs ne sont proposés que si RustyCrew tourne sur l’ordinateur que vous utilisez."))
        >
            <Select
                options label=index::DEFAULT_EDITOR.title.get() size=Size::Sm
                disabled=Signal::derive(none_found)
                value=chosen
                on_change=move |id: String| app.prefs.update(|p| p.default_editor = (!id.is_empty()).then_some(id))
            />
        </Row>
    }
}
