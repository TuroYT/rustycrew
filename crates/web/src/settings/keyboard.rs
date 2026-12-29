//! Settings: keybindings. One row for each rule in force, grouped by what the command does.
//!
//! The user's changes are the whole of `Settings::keybinding_rules`, saved as a list. See
//! `shortcuts.rs` for how a click becomes a change of that list.

use super::controls::{Block, Row, Words, locked};
use super::save::{Status, use_saver};
use super::shortcuts::{self, Line};
use crate::app::use_app;
use crate::commands::rules::{is_reserved, spec};
use crate::commands::{CATALOG, NAMES};
use crate::keys::{Chord, Stroke};
use crate::ui::{
    Button, Choice, Combobox, Dialog, Glyph, Icon, Kbd, Kind, MenuButton, MenuEntry, Question,
    SelectOption, Size, TextField, button_classes,
};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::Keybinding;
use rustycrew_proto::shortcuts::check_chord;

/// What the dialog changes.
#[derive(Clone, Debug)]
enum Editing {
    /// A new rule, whose command is chosen in the dialog.
    New,
    /// An existing rule: its keys, or its condition.
    Rule(Line),
}

/// A row of the page: the command, and its rule if it has one.
#[derive(Clone)]
struct Entry {
    command: String,
    group: &'static str,
    /// Index into the lines in force.
    line: Option<usize>,
}

/// Entries in the order of the catalog, then the rules of commands it does not know.
fn entries(lines: &[Line]) -> Vec<Entry> {
    let mut out = Vec::new();
    for spec in CATALOG {
        let mine: Vec<usize> = (0..lines.len())
            .filter(|at| lines[*at].source.command == spec.id)
            .collect();
        if mine.is_empty() {
            out.push(Entry {
                command: spec.id.to_owned(),
                group: spec.group.get(),
                line: None,
            });
        }
        out.extend(mine.into_iter().map(|at| Entry {
            command: spec.id.to_owned(),
            group: spec.group.get(),
            line: Some(at),
        }));
    }
    for (at, line) in lines.iter().enumerate() {
        if !line.known {
            out.push(Entry {
                command: line.source.command.clone(),
                group: t!("Other", "Autre"),
                line: Some(at),
            });
        }
    }
    out
}

fn title_of(command: &str) -> String {
    spec(command).map_or_else(|| command.to_owned(), |spec| spec.title.get().to_owned())
}

/// Whether an entry matches the search box: command, group, id, keys or condition.
fn matches(entry: &Entry, lines: &[Line], mac: bool, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let line = entry.line.map(|at| &lines[at]);
    let keys = line
        .and_then(|line| line.chord.as_ref().ok())
        .map(|chord| format!("{} {chord}", chord.label(mac)))
        .unwrap_or_default();
    let when = line.map(Line::when_text).unwrap_or_default();
    [
        title_of(&entry.command).as_str(),
        entry.group,
        entry.command.as_str(),
        keys.as_str(),
        when,
    ]
    .iter()
    .any(|text| text.to_lowercase().contains(&query))
}

/// Groups of entries that follow each other under the same name.
fn grouped(entries: Vec<Entry>) -> Vec<(&'static str, Vec<Entry>)> {
    let mut groups: Vec<(&'static str, Vec<Entry>)> = Vec::new();
    for entry in entries {
        match groups.iter_mut().find(|(group, _)| *group == entry.group) {
            Some((_, rows)) => rows.push(entry),
            None => groups.push((entry.group, vec![entry])),
        }
    }
    groups
}

#[component]
pub fn Keyboard() -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let locked = locked();
    let status = RwSignal::new(Status::Idle);
    let query = RwSignal::new(String::new());
    let editing = RwSignal::new(None::<Editing>);
    let lines = Memo::new(move |_| app.shell.settings.with(shortcuts::lines));
    let own = Memo::new(move |_| app.shell.settings.with(|s| s.keybinding_rules.len()));
    let mac = app.commands.is_mac();
    let reset_all = move |_| {
        app.ui.ask(
            Question::new(
                t!("Reset all shortcuts?", "Réinitialiser tous les raccourcis ?"),
                t!("Every shortcut goes back to its default, and the ones you added are deleted.", "Chaque raccourci reprend sa valeur par défaut, et ceux que vous avez ajoutés sont supprimés."),
            ),
            vec![Choice::danger(t!("Reset all shortcuts", "Réinitialiser tous les raccourcis"), move || {
                saver.apply(status, |settings| settings.keybinding_rules.clear());
            })],
        );
    };
    let groups = move || {
        let all = lines.get();
        let wanted = query.get();
        let shown: Vec<Entry> = entries(&all)
            .into_iter()
            .filter(|entry| matches(entry, &all, mac, &wanted))
            .collect();
        grouped(shown)
    };
    view! {
        <p class="note keys-note">
            {t!("Shortcuts are shared by every device and work when the page has the focus. The browser may claim some of them first, such as Ctrl+T and Ctrl+W.", "Les raccourcis sont communs à tous les appareils et fonctionnent quand la page a le focus. Le navigateur peut en réserver certains, comme Ctrl+T et Ctrl+W.")}
        </p>
        <div class="keys-toolbar">
            <div class="keys-search">
                <Glyph icon=Icon::Search/>
                <input
                    type="search" class="input input-sm" placeholder={t!("Search keybindings", "Rechercher un raccourci")}
                    aria-label={t!("Search keybindings", "Rechercher un raccourci")} autocomplete="off" spellcheck="false"
                    prop:value=move || query.get()
                    on:input=move |event| query.set(event_target_value(&event))
                />
            </div>
            <Button
                size=Size::Sm disabled=locked on:click=move |_| editing.set(Some(Editing::New))
            >
                <Glyph icon=Icon::Plus/>
                {t!("Add keybinding", "Ajouter un raccourci")}
            </Button>
            <Button
                size=Size::Sm kind=Kind::Ghost
                disabled=Signal::derive(move || locked.get() || own.get() == 0)
                on:click=reset_all
            >
                {t!("Reset all", "Tout réinitialiser")}
            </Button>
            <crate::settings::save::Note status/>
        </div>
        {move || {
            let shown = groups();
            if shown.is_empty() {
                return view! { <p class="keys-empty">{t!("No keybindings match your search.", "Aucun raccourci ne correspond à votre recherche.")}</p> }.into_any();
            }
            shown
                .into_iter()
                .map(|(group, rows)| view! {
                    <Block title=group>
                        {rows
                            .into_iter()
                            .map(|entry| view! { <KeyRow entry lines editing status locked/> })
                            .collect_view()}
                    </Block>
                })
                .collect_view()
                .into_any()
        }}
        {move || editing.get().map(|what| view! {
            <RuleDialog what status on_close=move || editing.set(None)/>
        })}
    }
}

#[component]
fn KeyRow(
    entry: Entry,
    lines: Memo<Vec<Line>>,
    editing: RwSignal<Option<Editing>>,
    status: RwSignal<Status>,
    locked: Signal<bool>,
) -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let mac = app.commands.is_mac();
    let command = entry.command.clone();
    let title = title_of(&command);
    let line = Memo::new(move |_| {
        entry
            .line
            .and_then(|at| lines.with(|all| all.get(at).cloned()))
    });
    let changed_command = command.clone();
    let changed = Signal::derive(move || {
        app.shell
            .settings
            .with(|s| shortcuts::is_changed(&s.keybinding_rules, &changed_command))
    });
    let reset_command = command.clone();
    let reset = move |()| {
        let command = reset_command.clone();
        saver.apply(status, move |s| {
            shortcuts::reset_command(&mut s.keybinding_rules, &command);
        });
    };
    let problems = move || {
        let Some(line) = line.get() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if !line.known {
            out.push(
                t!(
                    "RustyCrew has no command with this name.",
                    "RustyCrew n’a aucune commande de ce nom."
                )
                .to_owned(),
            );
        }
        if let Err(error) = &line.chord {
            out.push(t!(
                format!("The keys cannot be read: {error}."),
                format!("Les touches sont illisibles : {error}.")
            ));
        }
        if let Err(error) = &line.when {
            out.push(t!(
                format!("The condition cannot be read: {error}."),
                format!("La condition est illisible : {error}.")
            ));
        }
        let (all, at) = lines.with(|all| (all.clone(), entry.line));
        if let Some(at) = at {
            let others = shortcuts::conflicts(&all, at);
            if !others.is_empty() {
                let names: Vec<String> = others.into_iter().map(title_of).collect();
                out.push(t!(
                    format!("Conflicts with {}.", names.join(", ")),
                    format!("En conflit avec {}.", names.join(", "))
                ));
            }
        }
        if let Ok(chord) = &line.chord
            && !app.commands.is_desktop()
            && is_reserved(chord, mac)
        {
            out.push(
                t!(
                    "Browsers keep this shortcut for themselves in a tab.",
                    "Les navigateurs gardent ce raccourci pour eux dans un onglet."
                )
                .to_owned(),
            );
        }
        out
    };
    let note = move || {
        let issues = problems();
        let unassigned = line.with(Option::is_none);
        view! {
            {unassigned.then(|| view! {
                <span>{t!("No keyboard shortcut assigned. Click Unassigned to set one.", "Aucun raccourci clavier. Cliquez sur Non défini pour en ajouter un.")}</span>
            })}
            {issues
                .into_iter()
                .map(|issue| view! {
                    <span class="key-problem" role="alert">
                        <Glyph icon=Icon::TriangleAlert/>
                        {issue}
                    </span>
                })
                .collect_view()}
        }
    };
    let new_command = command.clone();
    let open_edit = move |_| {
        let what = match line.get_untracked() {
            Some(line) => Editing::Rule(line),
            None => Editing::Rule(Line::unassigned(&new_command)),
        };
        editing.set(Some(what));
    };
    let remove = move || {
        if let Some(line) = line.get_untracked() {
            saver.apply(status, move |s| {
                shortcuts::remove(&mut s.keybinding_rules, &line.source, line.own);
            });
        }
    };
    let keys = move || match line.get() {
        Some(line) => match &line.chord {
            Ok(chord) => view! { <Kbd keys=chord.label(mac)/> }.into_any(),
            Err(_) => view! { <code class="key-raw">{line.source.key.clone()}</code> }.into_any(),
        },
        None => {
            view! { <span class="keys-none">{t!("Unassigned", "Non défini")}</span> }.into_any()
        }
    };
    let when_label = move || {
        line.with(|line| {
            line.as_ref()
                .map(|line| line.when_text())
                .filter(|text| !text.is_empty())
                .map_or_else(|| t!("Always", "Toujours").to_owned(), str::to_owned)
        })
    };
    let words = Words::Text {
        title: Signal::stored(title.clone()),
        hint: Signal::stored(String::new()),
    };
    let tip = command.clone();
    view! {
        <Row words changed on_reset=reset note=note>
            <div class="key-controls">
                <button
                    type="button" class="key-button" disabled=locked
                    aria-label={t!(format!("Change the shortcut of {title}"), format!("Changer le raccourci de {title}"))}
                    data-tip=tip
                    on:click=open_edit.clone()
                >
                    {keys}
                </button>
                <Show when=move || line.with(Option::is_some)>
                    <button
                        type="button" class=format!("{} key-when", button_classes(Kind::Ghost, Size::Xs))
                        disabled=locked aria-label={t!("Change when this shortcut applies", "Changer quand ce raccourci s’applique")}
                        on:click=open_edit.clone()
                    >
                        <span class="mono truncate">{when_label}</span>
                        <Glyph icon=Icon::ChevronDown/>
                    </button>
                    <MenuButton
                        label={t!(format!("More for {title}"), format!("Plus d’options pour {title}"))} disabled=locked
                        entries=move || {
                            let remove = remove;
                            vec![MenuEntry::item(t!("Remove", "Retirer"), remove).icon(Icon::X).danger().into()]
                        }
                    >
                        <Glyph icon=Icon::Ellipsis/>
                    </MenuButton>
                </Show>
            </div>
        </Row>
    }
}

/// Records keys and a condition for a rule, and saves it.
#[component]
fn RuleDialog(
    what: Editing,
    status: RwSignal<Status>,
    #[prop(into)] on_close: Callback<()>,
) -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let mac = app.commands.is_mac();
    let (original, start) = match &what {
        Editing::New => (None, None),
        Editing::Rule(line) => (Some(line.clone()), Some(line.clone())),
    };
    let command = RwSignal::new(
        start
            .as_ref()
            .map(|line| line.source.command.clone())
            .unwrap_or_default(),
    );
    let typed = RwSignal::new(
        start
            .as_ref()
            .map(|line| line.source.key.clone())
            .unwrap_or_default(),
    );
    let when = RwSignal::new(
        start
            .as_ref()
            .map(|line| line.when_text().to_owned())
            .unwrap_or_default(),
    );
    let chord = Memo::new(move |_| -> Result<Chord, String> {
        let chord: Chord = typed
            .get()
            .parse()
            .map_err(|error: crate::keys::ChordError| error.to_string())?;
        check_chord(&chord, &when.get())?;
        Ok(chord)
    });
    let condition = Memo::new(move |_| {
        when.get()
            .parse::<crate::commands::When>()
            .map(|_| ())
            .map_err(|error| error.to_string())
    });
    let known = Memo::new(move |_| spec(&command.get()).is_some());
    let preview = Memo::new(move |_| {
        let (Ok(chord), true, Ok(())) = (chord.get(), known.get(), condition.get()) else {
            return None;
        };
        let mut lines = app.shell.settings.with(shortcuts::lines);
        let rule = Keybinding {
            key: chord.to_string(),
            command: command.get(),
            when: (!when.get().trim().is_empty()).then(|| when.get().trim().to_owned()),
        };
        lines.push(Line::fresh(rule));
        let at = lines.len() - 1;
        Some(
            shortcuts::conflicts(&lines, at)
                .into_iter()
                .map(title_of)
                .collect::<Vec<_>>(),
        )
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
    let ready = Signal::derive(move || {
        chord.with(Result::is_ok) && known.get() && condition.with(Result::is_ok)
    });
    let save = move || {
        let Ok(chord) = chord.get_untracked() else {
            return;
        };
        let text = when.get_untracked();
        let rule = Keybinding {
            key: chord.to_string(),
            command: command.get_untracked(),
            when: (!text.trim().is_empty()).then(|| text.trim().to_owned()),
        };
        let original = original.clone();
        saver.save(
            status,
            move |settings| {
                let list = &mut settings.keybinding_rules;
                match &original {
                    Some(line) if line.source.key.is_empty() => shortcuts::add(list, rule),
                    Some(line) => shortcuts::replace(list, &line.source, line.own, rule),
                    None => shortcuts::add(list, rule),
                }
                Ok(())
            },
            move || on_close.run(()),
        );
    };
    let commands: Vec<SelectOption> = CATALOG
        .iter()
        .map(|spec| {
            let mut option = SelectOption::new(spec.id, spec.title.get());
            option.group = spec.group.get().to_owned();
            option
        })
        .collect();
    let footer = {
        let save = save.clone();
        move || {
            view! {
                <Button on:click=move |_| on_close.run(())>{t!("Cancel", "Annuler")}</Button>
                <Button
                    kind=Kind::Primary disabled=Signal::derive(move || !ready.get())
                    busy=Signal::derive(move || status.get() == Status::Saving)
                    on:click=move |_| save()
                >
                    {t!("Save", "Enregistrer")}
                </Button>
            }
            .into_any()
        }
    };
    let title = match &what {
        Editing::New => t!("New keybinding", "Nouveau raccourci").to_owned(),
        Editing::Rule(line) => t!(
            format!("Shortcut for {}", title_of(&line.source.command)),
            format!("Raccourci pour {}", title_of(&line.source.command))
        ),
    };
    view! {
        <Dialog title on_close=move |()| on_close.run(()) footer=Box::new(footer)>
            {matches!(what, Editing::New).then(|| view! {
                <div class="field">
                    <span class="field-label">{t!("Command", "Commande")}</span>
                    <Combobox
                        options=commands value=command on_change=move |id: String| command.set(id)
                        label={t!("Command", "Commande")} search={t!("Search commands", "Rechercher une commande")} empty={t!("No results found.", "Aucun résultat.")}
                        class=format!("{} select", button_classes(Kind::Outline, Size::Normal))
                    >
                        <span class="select-value truncate">
                            {move || if known.get() { title_of(&command.get()) } else { "Choose a command".to_owned() }}
                        </span>
                        <Glyph icon=Icon::ChevronDown/>
                    </Combobox>
                </div>
            })}
            <div class="recorder" tabindex="0" autofocus on:keydown=on_key>
                <p class="recorder-keys" aria-live="polite">
                    {move || match chord.get() {
                        Ok(chord) => view! { <kbd>{chord.label(mac)}</kbd> }.into_any(),
                        Err(_) => view! { <span class="keys-none">{t!("Press shortcut", "Appuyez sur les touches")}</span> }.into_any(),
                    }}
                </p>
                <p class="note">{t!("Click here, then press the keys. Escape closes this window.", "Cliquez ici, puis appuyez sur les touches. Échap ferme cette fenêtre.")}</p>
            </div>
            <TextField
                label={t!("Or type it", "Ou saisissez-le")} value=typed mono=true placeholder="mod+shift+k"
                hint={t!("mod is Cmd on a Mac and Ctrl elsewhere. Example: mod+shift+k, alt+arrowdown, f2.", "mod vaut Cmd sur Mac et Ctrl ailleurs. Exemple : mod+shift+k, alt+arrowdown, f2.")}
                error=Signal::derive(move || chord.get().err().filter(|_| !typed.with(String::is_empty)))
            />
            <TextField
                label={t!("When", "Quand")} value=when mono=true placeholder={t!("Always", "Toujours")}
                hint={t!(format!("Leave empty to always apply. Names: {}.", NAMES.join(", ")), format!("Laissez vide pour toujours l’appliquer. Noms : {}.", NAMES.join(", ")))}
                error=Signal::derive(move || condition.get().err())
            />
            {move || preview.get().filter(|names| !names.is_empty()).map(|names| view! {
                <p class="note-error" role="alert">
                    {t!(format!("Conflicts with {}. Both would answer these keys.", names.join(", ")), format!("En conflit avec {}. Les deux répondraient à ces touches.", names.join(", ")))}
                </p>
            })}
        </Dialog>
    }
}
