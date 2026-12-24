//! The pieces every settings page is made of.

use super::save::{Note, Status, use_saver};
use crate::app::use_app;
use crate::ui::{Button, Kind, Switch, unique};
use leptos::prelude::*;
use rustycrew_proto::Settings;

/// True on a device that may not change anything.
pub fn locked() -> Signal<bool> {
    let app = use_app();
    Signal::derive(move || !app.shell.full_access())
}

/// A titled group of settings.
#[component]
pub fn Group(title: &'static str, children: Children) -> impl IntoView {
    view! {
        <section class="setting-group">
            <h3>{title}</h3>
            {children()}
        </section>
    }
}

/// A label, a control that saves as soon as it changes, and the result of the save.
#[component]
pub fn Setting(
    #[prop(into)] label: Signal<String>,
    status: RwSignal<Status>,
    #[prop(optional, into)] hint: MaybeProp<String>,
    children: Children,
) -> impl IntoView {
    let id = format!("setting-{}", unique());
    let labelled_by = id.clone();
    view! {
        <div class="setting" role="group" aria-labelledby=labelled_by>
            <div class="setting-head">
                <span class="setting-label" id=id>{label}</span>
                <Note status/>
            </div>
            {children()}
            {move || hint.get().map(|hint| view! { <p class="note">{hint}</p> })}
        </div>
    }
}

/// A switch that saves at once.
#[component]
pub fn SwitchSetting(
    #[prop(into)] label: Signal<String>,
    #[prop(optional, into)] hint: MaybeProp<String>,
    #[prop(into)] checked: Signal<bool>,
    /// Applies the new value to the newest settings.
    change: impl Fn(&mut Settings, bool) + Clone + Send + Sync + 'static,
) -> impl IntoView {
    let saver = use_saver();
    let status = RwSignal::new(Status::Idle);
    let on_change = move |on: bool| {
        let change = change.clone();
        saver.apply(status, move |settings| change(settings, on));
    };
    view! {
        <div class="setting setting-switch">
            <Switch label checked on_change hint disabled=locked()/>
            <Note status/>
        </div>
    }
}

/// Text that is saved when the user says so, with its own Save and Revert.
///
/// A change made elsewhere while the user is typing does not replace the draft: the field
/// says so, and saving then replaces the other change on purpose.
#[component]
pub fn SettingField<R, W>(
    label: &'static str,
    #[prop(optional, into)] hint: MaybeProp<String>,
    /// The text the stored settings give this field.
    read: R,
    /// Checks the text and applies it to the newest settings.
    write: W,
    /// One makes a line, more make a text area.
    #[prop(default = 1)]
    rows: u8,
    #[prop(optional)] mono: bool,
    #[prop(default = "")] placeholder: &'static str,
) -> impl IntoView
where
    R: Fn(&Settings) -> String + Send + Sync + 'static,
    W: Fn(&str, &mut Settings) -> Result<(), String> + Clone + 'static,
{
    let app = use_app();
    let saver = use_saver();
    let locked = locked();
    let stored = Memo::new(move |_| app.shell.settings.with(&read));
    let draft = RwSignal::new(stored.get_untracked());
    // The stored text the draft started from.
    let seen = RwSignal::new(stored.get_untracked());
    let conflict = RwSignal::new(false);
    let status = RwSignal::new(Status::Idle);
    Effect::new(move |_| {
        let now = stored.get();
        let typed = draft.get_untracked();
        if typed == now || typed == seen.get_untracked() {
            draft.set(now.clone());
            seen.set(now);
            conflict.set(false);
        } else {
            conflict.set(now != seen.get_untracked());
        }
    });
    let dirty = Memo::new(move |_| draft.get() != stored.get());
    let save = move || {
        if !dirty.get_untracked() || locked.get_untracked() {
            return;
        }
        let text = draft.get_untracked();
        let write = write.clone();
        let saved_text = text.clone();
        saver.save(
            status,
            move |settings| write(&text, settings),
            move || {
                let _ = seen.try_set(saved_text);
            },
        );
    };
    let revert = move |_| {
        let now = stored.get_untracked();
        draft.set(now.clone());
        seen.set(now);
        conflict.set(false);
        status.set(Status::Idle);
    };
    let id = format!("setting-{}", unique());
    let note = format!("{id}-note");
    let on_key = {
        let save = save.clone();
        move |event: web_sys::KeyboardEvent| {
            let submits = if rows > 1 {
                event.key() == "Enter" && (event.ctrl_key() || event.meta_key())
            } else {
                event.key() == "Enter"
            };
            if submits {
                event.prevent_default();
                save();
            }
        }
    };
    let control = if rows > 1 {
        view! {
            <textarea
                id=id.clone() class="input" class:mono=mono rows=rows placeholder=placeholder
                autocomplete="off" spellcheck="false" aria-describedby=note.clone()
                disabled=locked bind:value=draft on:keydown=on_key.clone()
            ></textarea>
        }
        .into_any()
    } else {
        view! {
            <input
                id=id.clone() type="text" class="input" class:mono=mono placeholder=placeholder
                autocomplete="off" spellcheck="false" aria-describedby=note.clone()
                disabled=locked bind:value=draft on:keydown=on_key
            />
        }
        .into_any()
    };
    view! {
        <div class="setting setting-field">
            <label for=id>{label}</label>
            {control}
            <p class="note" id=note>
                {move || {
                    if conflict.get() {
                        Some(format!(
                            "This changed on another device to \"{}\". Saving replaces it.",
                            stored.get()
                        ))
                    } else {
                        hint.get()
                    }
                }}
            </p>
            <div class="setting-actions">
                <Button
                    kind=Kind::Primary
                    disabled=Signal::derive(move || !dirty.get() || locked.get())
                    busy=Signal::derive(move || status.get() == Status::Saving)
                    attr:aria-label=format!("Save {label}")
                    on:click=move |_| save()
                >
                    "Save"
                </Button>
                <Show when=move || dirty.get()>
                    <Button kind=Kind::Quiet attr:aria-label=format!("Revert {label}") on:click=revert>
                        "Revert"
                    </Button>
                </Show>
                <Note status/>
            </div>
        </div>
    }
}
