//! The threads: pinned and active ones on top, shelves of the others at the bottom.

use super::drafts::Drafts;
use super::drag;
use super::folder::Folders;
use super::motion::Rows;
use super::row::ThreadRow;
use crate::app::use_app;
use crate::prefs::Shelf;
use crate::sessions::{Offer, Offers};
use crate::state::sidebar::{Place, SETTLED_MORE, filter_name, first, on_shelf};
use crate::ui::float::on_resize;
use crate::ui::{CollapsibleSectionHeader, Glyph, Icon, Overlay, ScrollFade};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use std::collections::BTreeSet;

#[component]
pub fn List() -> impl IntoView {
    let app = use_app();
    let state = app.sidebar;
    let rows = Rows::new();
    let inner = NodeRef::<html::Div>::new();
    let shelves = app
        .prefs
        .memo(|p| (p.shelves_open.clone(), p.collapsed.clone()));
    Effect::new(move |ran: Option<()>| {
        state.listed.track();
        state.folders.track();
        state.settled_shown.track();
        state.unfolded.track();
        shelves.track();
        // Once the page has the new rows.
        if ran.is_some() {
            request_animation_frame(move || rows.play());
        }
    });
    on_resize(inner, move || rows.settle());
    drag::cancel_on_escape(app);
    let dragging = Memo::new(move |_| state.drag.with(Option::is_some));
    let folders = Memo::new(move |_| state.folders.with(Option::is_some));
    let offers = crate::sessions::listed(app);
    let connected = Memo::new(move |_| app.shell.server.with(Option::is_some));
    view! {
        <ScrollFade class="sidebar-list">
            <nav
                class="sidebar-rows" aria-label=t!("Threads", "Fils") class:dragging=dragging
                on:focusin=move |event| rows.focus_in(&event)
                on:focusout=move |event| rows.focus_out(&event)
            >
                <div node_ref=inner>
                    <crate::t3_import::SidebarOffer/>
                    <Offers offers/>
                    <Drafts/>
                    <Zone place=Place::Pinned dragging/>
                    {move || if folders.get() {
                        view! { <Folders dragging/> }.into_any()
                    } else {
                        view! { <Zone place=Place::Active dragging/> }.into_any()
                    }}
                    <Show when=move || connected.get()><Empty offers/></Show>
                </div>
                <div class="shelves">
                    <ShelfOf place=Place::Working shelf=Shelf::Working dragging/>
                    <ShelfOf place=Place::Snoozed shelf=Shelf::Snoozed dragging/>
                    <ShelfOf place=Place::Settled shelf=Shelf::Settled dragging/>
                </div>
            </nav>
        </ScrollFade>
    }
}

/// While something is dragged: the name of a part, or a box to drop in when it is empty.
#[component]
pub fn Boundary(
    name: &'static str,
    place: Place,
    #[prop(into)] empty: Signal<bool>,
) -> impl IntoView {
    let app = use_app();
    let over = move || {
        app.sidebar
            .drag
            .with(|drag| drag.as_ref().is_some_and(|drag| drag.is_over(place)))
    };
    view! {
        <div class="boundary" class:drop-box=empty class:over=over aria-hidden="true">{name}</div>
    }
}

/// Pinned or active threads.
#[component]
fn Zone(place: Place, dragging: Memo<bool>) -> impl IntoView {
    let app = use_app();
    let ids = Memo::new(move |_| {
        app.sidebar
            .listed
            .with(|listed| listed.sections.of(place).to_vec())
    });
    let empty = Memo::new(move |_| ids.with(Vec::is_empty));
    let (name, label) = match place {
        Place::Pinned => (
            t!("Pinned", "Épinglés"),
            t!("Pinned threads", "Fils épinglés"),
        ),
        _ => (t!("Active", "Actifs"), t!("Active threads", "Fils actifs")),
    };
    let lands_last = move || {
        app.sidebar.drag.with(|drag| {
            drag.as_ref()
                .is_some_and(|drag| drag.is_over(place) && drag.above().is_none())
        })
    };
    view! {
        <section data-zone=drag::zone_name(place) aria-label=label>
            <Show when=move || dragging.get()><Boundary name place empty/></Show>
            <ul class="thread-list" class:lands-last=lands_last>
                <For each=move || ids.get() key=Clone::clone let:id>
                    <ThreadRow id place/>
                </For>
            </ul>
        </section>
    }
}

/// Threads put aside behind a header. The open one stays in sight.
#[component]
fn ShelfOf(place: Place, shelf: Shelf, dragging: Memo<bool>) -> impl IntoView {
    let app = use_app();
    let ids = Memo::new(move |_| {
        app.sidebar
            .listed
            .with(|listed| listed.sections.of(place).to_vec())
    });
    let count = Memo::new(move |_| ids.with(Vec::len));
    let open = app.prefs.memo(move |p| p.shelves_open.contains(&shelf));
    let settled = place == Place::Settled;
    let shown = Memo::new(move |_| {
        let current = app.router.thread();
        let listed = ids.with(|ids| on_shelf(ids, open.get(), current.as_ref()));
        if settled {
            first(&listed, app.sidebar.settled_shown.get(), current.as_ref())
        } else {
            listed
        }
    });
    let more = Memo::new(move |_| {
        let hidden = count.get().saturating_sub(app.sidebar.settled_shown.get());
        if settled && open.get() {
            hidden.min(SETTLED_MORE)
        } else {
            0
        }
    });
    let toggle = move |()| {
        app.prefs.update(|prefs| {
            if !prefs.shelves_open.remove(&shelf) {
                prefs.shelves_open.insert(shelf);
            }
        });
    };
    let (name, label) = match place {
        Place::Working => (
            t!("Working", "En cours"),
            t!("Working threads", "Fils en cours"),
        ),
        Place::Snoozed => (
            t!("Snoozed", "En pause"),
            t!("Snoozed threads", "Fils en pause"),
        ),
        _ => (
            t!("Settled", "Classés"),
            t!("Settled threads", "Fils classés"),
        ),
    };
    let has_threads = Memo::new(move |_| {
        app.sidebar
            .listed
            .with(|listed| !listed.sections.is_empty())
    });
    // Always there to settle into, once there is something to settle.
    let listed = Memo::new(move |_| count.get() != 0 || settled && has_threads.get());
    let over = move || {
        app.sidebar
            .drag
            .with(|drag| drag.as_ref().is_some_and(|drag| drag.is_over(place)))
    };
    view! {
        <Show when=move || listed.get()>
            <section
                class="shelf" class:over=over data-zone=drag::zone_name(place)
                aria-label=label
            >
                {move || if settled && dragging.get() && count.get() == 0 {
                    view! { <Boundary name place empty=true/> }.into_any()
                } else {
                    view! {
                        <CollapsibleSectionHeader label=name count open on_toggle=toggle/>
                    }.into_any()
                }}
                <ul class="thread-list">
                    <For each=move || shown.get() key=Clone::clone let:id>
                        <ThreadRow id place/>
                    </For>
                </ul>
                <Show when=move || more.get() != 0>
                    <button
                        type="button" class="show-more"
                        on:click=move |_| {
                            app.sidebar.settled_shown.update(|shown| *shown += SETTLED_MORE);
                        }
                    >
                        <Glyph icon=Icon::ChevronDown/>
                        {move || t!(format!("Show {} more", more.get()), format!("Afficher {} de plus", more.get()))}
                    </button>
                </Show>
            </section>
        </Show>
    }
}

/// Why there is nothing to see, and the way out.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Nothing {
    NoProject,
    NoThread,
    /// The filter leaves nothing. `aside` when shelves still hold some.
    Filtered {
        projects: String,
        aside: bool,
    },
}

impl Nothing {
    fn text(&self) -> String {
        match self {
            Self::NoProject => t!("No projects yet", "Aucun projet pour l’instant").into(),
            Self::NoThread => t!("No threads yet", "Aucun fil pour l’instant").into(),
            Self::Filtered {
                projects,
                aside: true,
            } => t!(
                format!("No active threads in {projects}"),
                format!("Aucun fil actif dans {projects}")
            ),
            Self::Filtered {
                projects,
                aside: false,
            } => t!(
                format!("No threads in {projects} yet"),
                format!("Aucun fil dans {projects} pour l’instant")
            ),
        }
    }
}

#[component]
fn Empty(offers: Memo<Vec<Offer>>) -> impl IntoView {
    let app = use_app();
    let drafts = crate::composer::draft::unsent(app);
    let has_drafts = Memo::new(move |_| {
        app.sidebar.filter.with(|filter| {
            drafts.with(|all| {
                all.iter()
                    .any(|d| filter.is_empty() || filter.contains(&d.project))
            })
        })
    });
    let nothing = Memo::new(move |_| {
        if app.shell.projects.with(Vec::is_empty) && app.shell.scratch.with(Option::is_none) {
            return Some(Nothing::NoProject);
        }
        let (cards, all) = app
            .sidebar
            .listed
            .with(|listed| (!listed.sections.has_no_cards(), !listed.sections.is_empty()));
        if cards || has_drafts.get() {
            return None;
        }
        let filter = app.sidebar.filter.get();
        if filter.is_empty() {
            // With shelves alone, the free space says enough.
            let offered = offers.with(|offers| !offers.is_empty());
            return (!all && !offered).then_some(Nothing::NoThread);
        }
        let names: Vec<String> = app.shell.projects.with(|projects| {
            let chosen = projects
                .iter()
                .filter(|project| filter.contains(&project.id));
            chosen.map(|project| project.name.clone()).collect()
        });
        Some(Nothing::Filtered {
            projects: filter_name(&names),
            aside: all,
        })
    });
    let button = move |nothing: &Nothing| {
        match nothing {
        Nothing::NoProject if app.shell.full_access() => view! {
            <button type="button" class="empty-button" on:click=move |_| app.ui.show(Overlay::AddProject)>
                <Glyph icon=Icon::Plus/>
                {t!("Add project", "Ajouter un projet")}
            </button>
        }
        .into_any(),
        Nothing::NoThread if app.shell.full_access() => view! {
            <button
                type="button" class="empty-button"
                on:click=move |_| app.ui.show(Overlay::PastSessions(None))
            >
                <Glyph icon=Icon::History/>
                {t!("Import past sessions", "Importer d’anciennes sessions")}
            </button>
        }
        .into_any(),
        Nothing::Filtered { .. } => view! {
            <button
                type="button" class="empty-button"
                on:click=move |_| app.prefs.update(|prefs| prefs.project_filter = BTreeSet::new())
            >{t!("Show all projects", "Afficher tous les projets")}</button>
        }
        .into_any(),
        _ => ().into_any(),
    }
    };
    move || {
        nothing.get().map(|nothing| {
            view! {
                <div class="sidebar-empty">
                    <p>{nothing.text()}</p>
                    {button(&nothing)}
                </div>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_list_says_why() {
        let filtered = |aside| Nothing::Filtered {
            projects: "Shop".into(),
            aside,
        };
        assert_eq!(filtered(true).text(), "No active threads in Shop");
        assert_eq!(filtered(false).text(), "No threads in Shop yet");
        assert_eq!(Nothing::NoThread.text(), "No threads yet");
    }
}
