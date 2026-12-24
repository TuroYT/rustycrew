//! The settings window. Styles: `styles/settings.css`.
//!
//! Server settings are read from `Shell::settings` and saved whole with `SettingsSave`.
//! Preferences of this device live in `App::prefs`. To add a page: a variant of
//! [`Section`], its place in [`GROUPS`], and its component in [`page`].

pub mod about;
pub mod agents;
pub mod appearance;
pub mod archive;
pub mod chat;
pub mod config;
pub mod controls;
pub mod devices;
pub mod general;
pub mod git;
pub mod keyboard;
pub mod projects;
pub mod save;
pub mod threads;

use crate::app::{App, use_app};
use crate::layout::{Crumb, RouteModal};
use crate::router::{Route, Section};
use crate::ui::{Glyph, Icon};
use leptos::prelude::*;

/// Opens the settings at a section, over the screen.
pub fn open(app: App, section: Section) {
    app.router.go(Route::Settings(section));
}

/// The navigation: groups in order, with the title of those that show one.
const GROUPS: [(&str, bool, &[Section]); 5] = [
    (
        "Application",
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
        "Agents",
        true,
        &[
            Section::Providers,
            Section::Threads,
            Section::ScheduledTasks,
        ],
    ),
    (
        "Code",
        true,
        &[
            Section::Projects,
            Section::SourceControl,
            Section::Worktrees,
        ],
    ),
    ("Connections", true, &[Section::Access]),
    ("More", false, &[Section::About, Section::Archive]),
];

fn icon(section: Section) -> Icon {
    match section {
        Section::General => Icon::Settings2,
        Section::Appearance => Icon::Palette,
        Section::Chat => Icon::MessageSquareText,
        Section::Diffs => Icon::FileDiff,
        Section::Keybindings => Icon::Keyboard,
        Section::Providers => Icon::Bot,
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
        Section::Threads => view! { <threads::Threads/> }.into_any(),
        Section::ScheduledTasks => view! { <crate::schedules::Schedules/> }.into_any(),
        Section::Projects => view! { <projects::Projects/> }.into_any(),
        Section::SourceControl => view! { <git::SourceControl/> }.into_any(),
        Section::Worktrees => view! { <git::Worktrees/> }.into_any(),
        Section::Access => view! { <devices::Devices/> }.into_any(),
        Section::About => view! { <about::About/> }.into_any(),
        Section::Archive => view! { <archive::Archive/> }.into_any(),
    }
}

/// The window: navigation on the left, the section of the address on the right.
#[component]
pub fn Settings() -> impl IntoView {
    let app = use_app();
    provide_context(save::Saver::new(app));
    let section = Memo::new(move |_| {
        app.router.route.with(|route| match route {
            Route::Settings(section) => *section,
            _ => Section::General,
        })
    });
    let read_only = move || !app.shell.full_access() && changes_server(section.get());
    view! {
        <RouteModal label="Settings">
            <div class="settings">
                <Navigation section/>
                <div class="settings-main">
                    <div class="modal-bar">
                        <nav class="crumbs" aria-label="Breadcrumb">
                            <ol>
                                <Crumb href=app.router.href(Route::Settings(Section::General))>"Settings"</Crumb>
                                <Crumb>{move || section.get().label()}</Crumb>
                            </ol>
                        </nav>
                    </div>
                    <div class="page-scroll topbar-fade">
                        <div class="page settings-body">
                            <Show when=read_only>
                                <p class="settings-lock">
                                    "This device is read-only, so these settings can be read but not changed. Pair it again with full access to edit them."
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

#[component]
fn Navigation(section: Memo<Section>) -> impl IntoView {
    let app = use_app();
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
    let groups = GROUPS.map(|(title, shown, sections)| {
        view! {
            <section aria-label=title>
                {shown.then(|| view! { <h2>{title}</h2> })}
                {sections.iter().map(|&other| link(other)).collect_view()}
            </section>
        }
    });
    let on_key = move |event: web_sys::KeyboardEvent| {
        let step = match event.key().as_str() {
            "ArrowDown" => 1,
            "ArrowUp" => -1,
            _ => return,
        };
        event.prevent_default();
        crate::ui::step_focus("[data-settings-nav] a", step);
    };
    view! {
        <nav class="settings-nav" data-settings-nav="" aria-label="Settings" on:keydown=on_key>
            {groups.into_iter().collect_view()}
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
}
