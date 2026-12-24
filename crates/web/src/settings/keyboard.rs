//! Settings: keyboard.

use super::controls::locked;
use super::save::{Note, Status, use_saver};
use crate::app::use_app;
use crate::commands::{CATALOG, Spec};
use crate::keys::{Chord, Stroke};
use crate::ui::{Button, Choice, Dialog, Icon, IconButton, Kind, Question, TextField};
use leptos::prelude::*;
use std::collections::BTreeMap;

type Bindings = BTreeMap<String, String>;

fn default_chord(spec: &Spec) -> Option<Chord> {
    spec.keys.first().and_then(|(key, _)| key.parse().ok())
}

/// The shortcut of a command: the user's choice, which may be none, else the default.
fn chord_of(spec: &Spec, bindings: &Bindings) -> Option<Chord> {
    match bindings.get(spec.id) {
        Some(key) => key.parse().ok(),
        None => default_chord(spec),
    }
}

/// Other commands that answer the same keys.
pub fn conflicts(id: &str, chord: &Chord, bindings: &Bindings) -> Vec<&'static Spec> {
    CATALOG
        .iter()
        .filter(|spec| spec.id != id && chord_of(spec, bindings).as_ref() == Some(chord))
        .collect()
}

/// A shortcut made of one printable key would fire while typing.
pub fn check_chord(chord: &Chord) -> Result<(), String> {
    let modified = chord.primary || chord.ctrl || chord.meta || chord.alt;
    let printable = chord.key.chars().count() == 1 || chord.key == "space";
    if printable && !modified {
        return Err(
            "Add Ctrl, Alt or Cmd to this key, or typing it would trigger the command.".into(),
        );
    }
    Ok(())
}

/// Stores `chord` for a command, or an unbound state for `None`. A choice that equals
/// the default is stored as no choice at all, so that later changes of the default apply.
pub fn bind(bindings: &mut Bindings, spec: &Spec, chord: Option<&Chord>) {
    let default = default_chord(spec);
    match chord {
        Some(chord) if default.as_ref() == Some(chord) => {
            bindings.remove(spec.id);
        }
        Some(chord) => {
            bindings.insert(spec.id.to_owned(), chord.to_string());
        }
        None if default.is_none() => {
            bindings.remove(spec.id);
        }
        None => {
            bindings.insert(spec.id.to_owned(), String::new());
        }
    }
}

/// Gives `chord` to a command and takes it from the others that had it.
fn rebind(bindings: &mut Bindings, spec: &Spec, chord: &Chord) {
    for other in conflicts(spec.id, chord, bindings) {
        bind(bindings, other, None);
    }
    bind(bindings, spec, Some(chord));
}

fn label(spec: &Spec, bindings: &Bindings, mac: bool) -> Option<String> {
    chord_of(spec, bindings).map(|chord| chord.label(mac))
}

fn names(specs: &[&Spec]) -> String {
    specs
        .iter()
        .map(|spec| spec.title)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether a row matches the search box, by group, title or keys.
fn matches(spec: &Spec, bindings: &Bindings, mac: bool, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    let keys = label(spec, bindings, mac).unwrap_or_default();
    [spec.group, spec.title, keys.as_str()]
        .iter()
        .any(|text| text.to_lowercase().contains(&query))
}

/// Every command of `commands::CATALOG` with its shortcut. Record one with `keys::Stroke::to_chord`, save it in `Settings::keybindings`.
#[component]
pub fn Keyboard() -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let locked = locked();
    let status = RwSignal::new(Status::Idle);
    let query = RwSignal::new(String::new());
    let recording = RwSignal::new(None::<&'static Spec>);
    let bindings = Memo::new(move |_| app.shell.settings.with(|s| s.keybindings.clone()));
    let mac = app.commands.is_mac();
    let reset_all = move |_| {
        app.ui.ask(
            Question::new(
                "Reset all shortcuts?",
                "Every shortcut goes back to its default.",
            ),
            vec![Choice::danger("Reset all shortcuts", move || {
                saver.apply(status, |settings| settings.keybindings.clear());
            })],
        );
    };
    let groups = move || {
        let mut groups: Vec<(&'static str, Vec<&'static Spec>)> = Vec::new();
        let current = bindings.get();
        let wanted = query.get();
        for spec in CATALOG
            .iter()
            .filter(|s| matches(s, &current, mac, &wanted))
        {
            match groups.last_mut() {
                Some((group, specs)) if *group == spec.group => specs.push(spec),
                _ => groups.push((spec.group, vec![spec])),
            }
        }
        groups
    };
    view! {
        <p class="note">
            "Shortcuts are shared by every device, and work when the page has the focus. Browsers keep some for themselves, such as Ctrl+T and Ctrl+W."
        </p>
        <div class="setting-actions">
            <div class="keys-search">
                <TextField label="Search shortcuts" value=query placeholder="Command or keys"/>
            </div>
            <Button on:click=reset_all disabled=Signal::derive(move || locked.get() || bindings.with(BTreeMap::is_empty))>
                "Reset all"
            </Button>
            <Note status/>
        </div>
        {move || {
            let shown = groups();
            if shown.is_empty() {
                return view! { <p class="settings-empty">"No command matches that search."</p> }.into_any();
            }
            shown
                .into_iter()
                .map(|(group, specs)| view! {
                    <section class="keys-group">
                        <h3>{group}</h3>
                        <ul>
                            {specs
                                .into_iter()
                                .map(|spec| view! { <Row spec bindings recording status locked/> })
                                .collect_view()}
                        </ul>
                    </section>
                })
                .collect_view()
                .into_any()
        }}
        {move || recording.get().map(|spec| view! {
            <Recorder spec status on_close=move || recording.set(None)/>
        })}
    }
}

#[component]
fn Row(
    spec: &'static Spec,
    bindings: Memo<Bindings>,
    recording: RwSignal<Option<&'static Spec>>,
    status: RwSignal<Status>,
    locked: Signal<bool>,
) -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let mac = app.commands.is_mac();
    let changed = move || bindings.with(|b| b.contains_key(spec.id));
    let keys = move || bindings.with(|b| label(spec, b, mac));
    let unbind = move |_| saver.apply(status, move |s| bind(&mut s.keybindings, spec, None));
    let reset = move |_| {
        saver.apply(status, move |s| {
            s.keybindings.remove(spec.id);
        });
    };
    view! {
        <li class="keys-row">
            <span class="keys-title">{spec.title}</span>
            <span class="keys-keys">
                {move || match keys() {
                    Some(text) => view! { <kbd>{text}</kbd> }.into_any(),
                    None => view! { <span class="keys-none">"Not set"</span> }.into_any(),
                }}
            </span>
            <span class="keys-actions">
                <IconButton
                    icon=Icon::Pencil label=format!("Change the shortcut of {}", spec.title)
                    disabled=locked on:click=move |_| recording.set(Some(spec))
                />
                <Show when=move || keys().is_some()>
                    <IconButton
                        icon=Icon::X label=format!("Remove the shortcut of {}", spec.title)
                        disabled=locked on:click=unbind
                    />
                </Show>
                <Show when=changed>
                    <IconButton
                        icon=Icon::Undo2 label=format!("Reset the shortcut of {}", spec.title)
                        disabled=locked on:click=reset
                    />
                </Show>
            </span>
        </li>
    }
}

/// A dialog that listens to the keys. Being a modal dialog, it also stops the page's own
/// shortcuts, so pressing Ctrl+K here does not open the palette.
#[component]
fn Recorder(
    spec: &'static Spec,
    status: RwSignal<Status>,
    #[prop(into)] on_close: Callback<()>,
) -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let mac = app.commands.is_mac();
    let typed = RwSignal::new(
        app.shell
            .settings
            .with_untracked(|s| chord_of(spec, &s.keybindings))
            .map(|chord| chord.to_string())
            .unwrap_or_default(),
    );
    let chosen = Memo::new(move |_| -> Result<Chord, String> {
        let chord: Chord = typed
            .get()
            .parse()
            .map_err(|e: crate::keys::ChordError| e.to_string())?;
        check_chord(&chord)?;
        Ok(chord)
    });
    let taken = Signal::derive(move || {
        chosen
            .get()
            .ok()
            .map(|chord| {
                app.shell
                    .settings
                    .with(|s| conflicts(spec.id, &chord, &s.keybindings))
            })
            .unwrap_or_default()
    });
    let on_key = move |event: web_sys::KeyboardEvent| {
        let plain = !(event.ctrl_key() || event.meta_key() || event.alt_key() || event.shift_key());
        // These keep their job: moving between the buttons, pressing one, closing.
        if plain && matches!(event.key().as_str(), "Tab" | "Enter" | " " | "Escape") {
            return;
        }
        event.prevent_default();
        event.stop_propagation();
        if let Some(chord) = Stroke::from_event(&event).to_chord(mac) {
            typed.set(chord.to_string());
        }
    };
    let save = move || {
        let Ok(chord) = chosen.get_untracked() else {
            return;
        };
        saver.save(
            status,
            move |settings| {
                rebind(&mut settings.keybindings, spec, &chord);
                Ok(())
            },
            move || on_close.run(()),
        );
    };
    let footer = move || {
        view! {
            <Button on:click=move |_| on_close.run(())>"Cancel"</Button>
            <Button
                kind=Kind::Primary
                disabled=Signal::derive(move || chosen.with(Result::is_err))
                on:click=move |_| save()
            >
                {move || {
                    let others = taken.get();
                    if others.is_empty() { "Save shortcut".to_owned() } else { format!("Use it here instead of {}", names(&others)) }
                }}
            </Button>
        }
        .into_any()
    };
    view! {
        <Dialog title=format!("Shortcut for {}", spec.title) on_close=move |()| on_close.run(()) footer=Box::new(footer)>
            <div class="recorder" tabindex="0" autofocus on:keydown=on_key>
                <p class="recorder-keys" aria-live="polite">
                    {move || match chosen.get() {
                        Ok(chord) => view! { <kbd>{chord.label(mac)}</kbd> }.into_any(),
                        Err(_) => view! { <span class="keys-none">"Press the keys you want"</span> }.into_any(),
                    }}
                </p>
                <p class="note">"Click here, then press the keys. Escape closes this window."</p>
            </div>
            <TextField
                label="Or type it" value=typed mono=true placeholder="mod+shift+k"
                hint="mod is Cmd on a Mac and Ctrl elsewhere. Example: mod+shift+k, alt+arrowdown, f2."
                error=Signal::derive(move || chosen.get().err())
            />
            {move || {
                let others = taken.get();
                (!others.is_empty()).then(|| view! {
                    <p class="note-error" role="alert">
                        {format!("Already used by {}. Saving takes it away from there.", names(&others))}
                    </p>
                })
            }}
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        text.parse().unwrap()
    }

    fn spec(id: &str) -> &'static Spec {
        CATALOG.iter().find(|spec| spec.id == id).unwrap()
    }

    #[test]
    fn a_default_shortcut_is_found_as_a_conflict() {
        let found = conflicts("usage.open", &chord("mod+k"), &Bindings::new());
        assert_eq!(
            found.iter().map(|s| s.id).collect::<Vec<_>>(),
            ["palette.open"]
        );
        assert!(conflicts("palette.open", &chord("mod+k"), &Bindings::new()).is_empty());
        assert!(conflicts("usage.open", &chord("mod+shift+9"), &Bindings::new()).is_empty());
    }

    #[test]
    fn unbound_and_moved_shortcuts_are_free() {
        let mut bindings = Bindings::new();
        bindings.insert("palette.open".into(), String::new());
        assert!(conflicts("usage.open", &chord("mod+k"), &bindings).is_empty());
        bindings.insert("palette.open".into(), "mod+shift+9".into());
        assert!(conflicts("usage.open", &chord("mod+k"), &bindings).is_empty());
        let found = conflicts("usage.open", &chord("mod+shift+9"), &bindings);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn a_lone_printable_key_is_refused() {
        for bad in ["k", "space", "plus", "shift+k", "1"] {
            assert!(check_chord(&chord(bad)).is_err(), "{bad}");
        }
        for ok in [
            "mod+k",
            "alt+1",
            "f2",
            "escape",
            "arrowdown",
            "shift+f2",
            "mod+space",
        ] {
            assert!(check_chord(&chord(ok)).is_ok(), "{ok}");
        }
    }

    #[test]
    fn choosing_the_default_clears_the_override() {
        let mut bindings = Bindings::new();
        bind(&mut bindings, spec("palette.open"), Some(&chord("mod+p")));
        assert_eq!(bindings["palette.open"], "mod+p");
        bind(&mut bindings, spec("palette.open"), Some(&chord("mod+k")));
        assert!(bindings.is_empty());
    }

    #[test]
    fn unbinding_a_default_stores_an_empty_choice_but_a_free_command_stores_nothing() {
        let mut bindings = Bindings::new();
        bind(&mut bindings, spec("palette.open"), None);
        assert_eq!(bindings["palette.open"], "");
        bind(&mut bindings, spec("usage.open"), None);
        bind(&mut bindings, spec("schedules.open"), None);
        assert!(!bindings.contains_key("schedules.open"));
        assert!(chord_of(spec("palette.open"), &bindings).is_none());
    }

    #[test]
    fn rebinding_takes_the_keys_from_their_owner() {
        let mut bindings = Bindings::new();
        rebind(&mut bindings, spec("schedules.open"), &chord("mod+k"));
        assert_eq!(bindings["schedules.open"], "mod+k");
        assert_eq!(bindings["palette.open"], "");
        let owners: Vec<_> = CATALOG
            .iter()
            .filter(|s| chord_of(s, &bindings) == Some(chord("mod+k")))
            .map(|s| s.id)
            .collect();
        assert_eq!(owners, ["schedules.open"]);
    }

    #[test]
    fn search_looks_at_group_title_and_keys() {
        let bindings = Bindings::new();
        let palette = spec("palette.open");
        for query in ["palette", "GENERAL", "ctrl+k", "  ", ""] {
            assert!(matches(palette, &bindings, false, query), "{query:?}");
        }
        assert!(!matches(palette, &bindings, false, "zzz"));
        assert!(matches(palette, &bindings, true, "⌘K"));
    }
}
