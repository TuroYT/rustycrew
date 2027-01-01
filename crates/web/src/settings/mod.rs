//! The settings window. Styles: `styles/settings.css`.
//!
//! Server settings are read from `Shell::settings`, and `SettingsSave` sends what changed.
//! Preferences of this device live in `App::prefs`. To add a page: a variant of
//! [`Section`], its place in [`GROUPS`], and its component in [`page`]. A row that the
//! search should find is declared in [`index`].

pub mod about;
mod add_agent;
pub mod agents;
pub mod appearance;
pub mod archive;
pub mod chat;
pub mod config;
pub mod connect;
pub mod controls;
pub mod device;
pub mod devices;
pub mod dictation;
pub mod general;
pub mod git;
pub mod index;
pub mod keyboard;
pub mod projects;
pub mod save;
pub mod setup;
pub mod shortcuts;
pub mod snooze_options;
pub mod swatches;
pub mod threads;
pub mod tools;

use crate::app::{App, use_app};
use crate::layout::{Crumb, RouteModal};
use crate::router::{Route, Section};
use crate::ui::{Button, Choice, Glyph, Icon, Kind, Question, Size};
use index::Entry;
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::{Text, common, t, text};
use std::time::Duration;

/// Opens the settings at a section, over the screen.
pub fn open(app: App, section: Section) {
    app.router.go(Route::Settings(section));
}

/// Opens the settings at a row of the [`index`] and marks it.
pub fn open_row(app: App, id: &'static str) {
    if let Some(entry) = index::ALL.iter().find(|entry| entry.id == id) {
        open(app, entry.section);
        request_animation_frame(move || show_row(id, None, 30));
    }
}

/// The row that the search sent the user to, until it has been shown.
#[derive(Clone, Copy)]
struct Target(RwSignal<Option<&'static str>>);

/// How long a row stays marked after the search took the user to it.
const MARK_FOR: Duration = Duration::from_millis(1400);

/// The navigation: groups in order, with the title of those that show one.
const GROUPS: [(Text, bool, &[Section]); 5] = [
    (
        text!("Preferences", "Préférences"),
        false,
        &[
            Section::General,
            Section::Appearance,
            Section::Chat,
            Section::Diffs,
            Section::Keybindings,
        ],
    ),
    (
        text!("Agents", "Agents"),
        true,
        &[
            Section::Providers,
            Section::Tools,
            Section::Threads,
            Section::ScheduledTasks,
        ],
    ),
    (
        text!("Code", "Code"),
        true,
        &[
            Section::Projects,
            Section::SourceControl,
            Section::Worktrees,
        ],
    ),
    (text!("Connections", "Connexions"), true, &[Section::Access]),
    (
        text!("More", "Plus"),
        false,
        &[Section::About, Section::Archive],
    ),
];

fn icon(section: Section) -> Icon {
    match section {
        Section::General => Icon::Settings2,
        Section::Appearance => Icon::Palette,
        Section::Chat => Icon::MessageSquareText,
        Section::Diffs => Icon::FileDiff,
        Section::Keybindings => Icon::Keyboard,
        Section::Providers => Icon::Bot,
        Section::Tools => Icon::Wrench,
        Section::Threads => Icon::MessagesSquare,
        Section::ScheduledTasks => Icon::CalendarClock,
        Section::Projects => Icon::PanelsTopLeft,
        Section::SourceControl => Icon::GitBranch,
        Section::Worktrees => Icon::FolderTree,
        Section::Access => Icon::ShieldCheck,
        Section::About => Icon::Info,
        Section::Archive => Icon::Archive,
    }
}

/// Sections whose controls change something on the server. The others only touch this
/// device.
fn changes_server(section: Section) -> bool {
    !matches!(
        section,
        Section::Appearance | Section::Chat | Section::Diffs | Section::About
    )
}

fn page(section: Section) -> AnyView {
    match section {
        Section::General => view! { <general::General/> }.into_any(),
        Section::Appearance => view! { <appearance::Appearance/> }.into_any(),
        Section::Chat => view! { <chat::Chat/> }.into_any(),
        Section::Diffs => view! { <appearance::Diffs/> }.into_any(),
        Section::Keybindings => view! { <keyboard::Keyboard/> }.into_any(),
        Section::Providers => view! { <agents::Agents/> }.into_any(),
        Section::Tools => view! { <tools::Tools/> }.into_any(),
        Section::Threads => view! { <threads::Threads/> }.into_any(),
        Section::ScheduledTasks => view! { <crate::schedules::Schedules/> }.into_any(),
        Section::Projects => view! { <projects::Projects/> }.into_any(),
        Section::SourceControl => view! { <git::SourceControl/> }.into_any(),
        Section::Worktrees => view! { <git::Worktrees/> }.into_any(),
        Section::Access => {
            // The page of the devices says what a read-only one cannot do.
            let full = untrack(|| use_app().shell.full_access());
            view! {
                <devices::Devices/>
                {full.then(|| view! { <connect::Connect/> })}
            }
            .into_any()
        }
        Section::About => view! { <about::About/> }.into_any(),
        Section::Archive => view! { <archive::Archive/> }.into_any(),
    }
}

/// Scrolls to the row and marks it for a moment. The page may not be drawn yet when the
/// search picks a row of another page, so it looks again on the next frames.
fn show_row(id: &'static str, target: Option<Target>, tries: u8) {
    let forget = move || {
        if let Some(Target(target)) = target {
            let _ = target.try_set(None);
        }
    };
    let found = document().get_element_by_id(id);
    let Some(row) = found else {
        if tries == 0 {
            forget();
            return;
        }
        request_animation_frame(move || show_row(id, target, tries - 1));
        return;
    };
    crate::ui::scroll_to(&row);
    let _ = row.class_list().add_1("target");
    set_timeout(
        move || {
            let _ = row.class_list().remove_1("target");
            forget();
        },
        MARK_FOR,
    );
}

/// The window: navigation on the left, the section of the address on the right.
#[component]
pub fn Settings() -> impl IntoView {
    let app = use_app();
    provide_context(save::Saver::new(app));
    let target = Target(RwSignal::new(None));
    provide_context(target);
    let section = Memo::new(move |_| {
        app.router.route.with(|route| match route {
            Route::Settings(section) => *section,
            _ => Section::General,
        })
    });
    Effect::new(move || {
        if let Some(id) = target.0.get() {
            request_animation_frame(move || show_row(id, Some(target), 6));
        }
    });
    let read_only = move || !app.shell.full_access() && changes_server(section.get());
    view! {
        <RouteModal label={common::SETTINGS.get()}>
            <div class="settings">
                <Navigation section target/>
                <div class="settings-main">
                    <div class="modal-bar">
                        <nav class="crumbs" aria-label={t!("Breadcrumb", "Fil d’Ariane")}>
                            <ol>
                                <Crumb href=app.router.href(Route::Settings(Section::General))>{common::SETTINGS.get()}</Crumb>
                                <Crumb>{move || section.get().label()}</Crumb>
                            </ol>
                        </nav>
                        <Show when=move || section.get() == Section::General>
                            <RestoreDefaults/>
                        </Show>
                    </div>
                    <div class="page-scroll topbar-fade">
                        <div class="page settings-body">
                            <Show when=read_only>
                                <p class="settings-lock">
                                    {t!("This device is read-only, so these settings can be read but not changed. ", "Cet appareil est en lecture seule : ces réglages peuvent être lus mais pas modifiés. ")}
                                    {crate::remote::more_access()}
                                </p>
                            </Show>
                            {move || page(section.get())}
                        </div>
                    </div>
                </div>
            </div>
        </RouteModal>
    }
}

/// Puts the preferences of this device back to their defaults.
#[component]
fn RestoreDefaults() -> impl IntoView {
    let app = use_app();
    let changed = app.prefs.memo(device::differs);
    let ask = move |_| {
        app.ui.ask(
            Question::new(
                t!("Restore device defaults?", "Rétablir les valeurs de l’appareil ?"),
                t!("Look, confirmations, composer and notification choices of this device go back to their defaults. Settings saved on the server and your shortcuts stay as they are.", "L’apparence, les confirmations, la saisie et les notifications de cet appareil reprennent leurs valeurs par défaut. Les réglages enregistrés sur le serveur et vos raccourcis ne changent pas."),
            ),
            vec![Choice::danger(t!("Restore defaults", "Rétablir"), move || {
                app.prefs.update(|prefs| *prefs = device::restore(prefs));
            })],
        );
    };
    view! {
        <div class="modal-bar-end">
            <Button
                kind=Kind::Ghost size=Size::Xs disabled=Signal::derive(move || !changed.get())
                on:click=ask
            >
                <Glyph icon=Icon::RotateCcw/>
                <span class="only-wide-label">{t!("Restore device defaults", "Rétablir les valeurs de l’appareil")}</span>
            </Button>
        </div>
    }
}

#[component]
fn Navigation(section: Memo<Section>, target: Target) -> impl IntoView {
    let app = use_app();
    let query = RwSignal::new(String::new());
    let search = NodeRef::<html::Input>::new();
    let results = Memo::new(move |_| index::search(&query.get(), crate::phone::get().is_some()));
    let searching = move || !query.with(|text| text.trim().is_empty());
    let link = move |other: Section| {
        view! {
            <a
                href=app.router.href(Route::Settings(other))
                aria-current=move || (section.get() == other).then_some("page")
                aria-label=other.label() data-tip=other.label()
            >
                <Glyph icon=icon(other)/>
                <span class="truncate">{other.label()}</span>
            </a>
        }
    };
    let groups = move || {
        GROUPS
            .iter()
            .map(|(title, shown, sections)| {
                view! {
                    <section aria-label=title.get()>
                        <h2 class:unseen=!*shown>{title.get()}</h2>
                        {sections.iter().map(|&other| link(other)).collect_view()}
                    </section>
                }
            })
            .collect_view()
    };
    let pick = move |entry: &'static Entry| {
        query.set(String::new());
        app.router.go(Route::Settings(entry.section));
        target.0.set(Some(entry.id));
    };
    let found = move || {
        let rows = results.get();
        if rows.is_empty() {
            return view! { <p class="settings-nav-empty">{t!("No settings match that search.", "Aucun réglage ne correspond à cette recherche.")}</p> }
                .into_any();
        }
        rows.into_iter()
            .map(|entry| {
                view! {
                    <a
                        href=app.router.href(Route::Settings(entry.section))
                        on:click=move |event| {
                            event.prevent_default();
                            pick(entry);
                        }
                    >
                        <span class="result-title">{entry.title.get()}</span>
                        <span class="result-path">{entry.section.label()}</span>
                    </a>
                }
            })
            .collect_view()
            .into_any()
    };
    let on_nav_key = move |event: web_sys::KeyboardEvent| {
        let step = match event.key().as_str() {
            "ArrowDown" => 1,
            "ArrowUp" => -1,
            _ => return,
        };
        event.prevent_default();
        crate::ui::step_focus("[data-settings-nav] a", step);
    };
    let on_search_key = move |event: web_sys::KeyboardEvent| match event.key().as_str() {
        "Escape" if searching() => {
            event.prevent_default();
            event.stop_propagation();
            query.set(String::new());
        }
        "ArrowDown" => {
            event.prevent_default();
            crate::ui::step_focus("[data-settings-nav] a", 1);
        }
        _ => {}
    };
    // "/" jumps to the search, unless the user is typing somewhere.
    window_event_listener(leptos::ev::keydown, move |event| {
        let typing = crate::ui::focused().is_some_and(|node| {
            matches!(node.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT")
                || node.is_content_editable()
        });
        if event.key() == "/" && !typing && !event.ctrl_key() && !event.meta_key() {
            event.prevent_default();
            if let Some(input) = search.get_untracked() {
                let _ = input.focus();
            }
        }
    });
    view! {
        <nav class="settings-nav" data-settings-nav="" aria-label={common::SETTINGS.get()} on:keydown=on_nav_key>
            <div class="settings-search">
                <Glyph icon=Icon::Search/>
                <input
                    node_ref=search type="text" class="settings-search-input" placeholder={t!("Search", "Rechercher")}
                    aria-label={t!("Search settings", "Rechercher dans les réglages")} autocomplete="off" spellcheck="false"
                    prop:value=move || query.get()
                    on:input=move |event| query.set(event_target_value(&event))
                    on:keydown=on_search_key
                />
                <Show
                    when=searching
                    fallback=|| view! { <kbd class="settings-search-key" aria-hidden="true">"/"</kbd> }
                >
                    <button
                        type="button" class="settings-search-clear" aria-label={t!("Clear settings search", "Effacer la recherche")}
                        on:click=move |_| {
                            query.set(String::new());
                            if let Some(input) = search.get_untracked() {
                                let _ = input.focus();
                            }
                        }
                    >
                        <Glyph icon=Icon::X/>
                    </button>
                </Show>
            </div>
            <Show
                when=searching
                fallback=move || view! { <div class="settings-groups">{groups()}</div> }
            >
                <div class="settings-results" role="region" aria-label={t!("Search results", "Résultats de recherche")}>{found}</div>
            </Show>
        </nav>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_section_is_in_the_navigation_once() {
        for section in Section::ALL {
            let found = GROUPS.iter().flat_map(|(_, _, sections)| *sections);
            assert_eq!(
                found.filter(|other| *other == section).count(),
                1,
                "{section:?}"
            );
        }
    }

    #[test]
    fn every_searchable_row_belongs_to_a_page_of_the_navigation() {
        for entry in index::ALL {
            let listed = GROUPS
                .iter()
                .any(|(_, _, sections)| sections.contains(&entry.section));
            assert!(listed, "{}", entry.id);
        }
    }

    #[test]
    fn the_first_and_the_last_group_have_no_visible_title() {
        assert!(!GROUPS[0].1 && !GROUPS[GROUPS.len() - 1].1);
        assert!(GROUPS[1..GROUPS.len() - 1].iter().all(|group| group.1));
    }
}
