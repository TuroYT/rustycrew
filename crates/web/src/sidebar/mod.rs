//! The list of threads, and the way to everything else.

pub mod add_project;
mod folders;
mod footer;
mod project;
pub mod project_actions;
mod rename;
mod row;

use crate::app::use_app;
use crate::ui::{Button, Glyph, Icon, IconButton, Overlay};
use leptos::html;
use leptos::prelude::*;
use project::ProjectSection;
use row::ThreadRow;
use rustycrew_proto::{PRODUCT, ThreadId};
use wasm_bindgen::JsCast;

#[component]
pub fn Sidebar() -> impl IntoView {
    let app = use_app();
    let list = NodeRef::<html::Nav>::new();
    let search = NodeRef::<html::Input>::new();
    let filtering = Memo::new(move |_| app.filter.with(|filter| !filter.trim().is_empty()));
    let needs_you = Memo::new(move |_| app.groups.with(|groups| groups.needs_you.clone()));
    let pinned = Memo::new(move |_| app.groups.with(|groups| groups.pinned.clone()));
    let projects = Memo::new(move |_| {
        app.groups.with(|groups| {
            groups
                .projects
                .iter()
                .map(|p| p.id.clone())
                .collect::<Vec<_>>()
        })
    });
    let has_projects = Memo::new(move |_| app.shell.projects.with(|list| !list.is_empty()));
    let nothing_found = move || {
        filtering.get()
            && needs_you.with(Vec::is_empty)
            && pinned.with(Vec::is_empty)
            && projects.with(Vec::is_empty)
    };

    app.commands.on("sidebar.filter", move || {
        app.prefs.update(|prefs| prefs.sidebar_open = true);
        app.ui.nav_open.set(true);
        request_animation_frame(move || {
            if let Some(input) = search.get_untracked() {
                let _ = input.focus();
                input.select();
            }
        });
    });

    view! {
        <aside class="sidebar" aria-label="Threads">
            <header class="sidebar-head">
                <a class="wordmark" href="/" on:click=move |_| app.ui.nav_open.set(false)>{PRODUCT}</a>
                <span class="only-wide">
                    <IconButton
                        icon=Icon::PanelLeft label="Hide the sidebar" command="sidebar.toggle"
                        on:click=move |_| app.prefs.update(|prefs| prefs.sidebar_open = false)
                    />
                </span>
                <IconButton
                    icon=Icon::Search label="Search everything" command="palette.open"
                    on:click=move |_| app.ui.show(Overlay::Palette)
                />
            </header>
            <div class="sidebar-tools">
                <input
                    type="search" class="input" placeholder="Filter threads" aria-label="Filter threads"
                    autocomplete="off" spellcheck="false"
                    node_ref=search
                    bind:value=app.filter
                    on:keydown=move |event| match event.key().as_str() {
                        "ArrowDown" => {
                            event.prevent_default();
                            focus_row(list, Step::First);
                        }
                        "Escape" => app.filter.set(String::new()),
                        _ => {}
                    }
                />
                <Show when=move || app.shell.full_access()>
                    <IconButton
                        icon=Icon::Plus label="New thread" command="thread.new"
                        on:click=move |_| { app.commands.run("thread.new"); }
                    />
                </Show>
            </div>
            <nav class="threads" node_ref=list on:keydown=move |event| on_list_key(list, &event)>
                <Section title="Needs you" class="section-needs-you" threads=needs_you/>
                <Section title="Pinned" class="" threads=pinned/>
                <For each=move || projects.get() key=Clone::clone let:id>
                    <ProjectSection id filtering/>
                </For>
                <Show when=nothing_found>
                    <div class="sidebar-empty">
                        <p>"No thread matches"</p>
                        <Button on:click=move |_| app.filter.set(String::new())>"Clear the filter"</Button>
                    </div>
                </Show>
                <Show when=move || !has_projects.get() && !filtering.get()>
                    <div class="sidebar-empty">
                        <p>"A project is a folder on the server where agents work."</p>
                    </div>
                </Show>
                <Show when=move || app.shell.full_access() && !filtering.get()>
                    <button
                        type="button" class="row-link row-add" data-row=""
                        on:click=move |_| app.ui.show(Overlay::AddProject)
                    >
                        <Glyph icon=Icon::Plus/>
                        <span>"Add a project"</span>
                    </button>
                </Show>
            </nav>
            <footer::Footer/>
        </aside>
    }
}

/// Threads gathered from every project. Hidden when there are none.
#[component]
fn Section(
    title: &'static str,
    class: &'static str,
    threads: Memo<Vec<ThreadId>>,
) -> impl IntoView {
    view! {
        <Show when=move || threads.with(|threads| !threads.is_empty())>
            <section class=format!("section {class}") aria-label=title>
                <h2 class="section-title">{title}</h2>
                <For each=move || threads.get() key=Clone::clone let:id>
                    <ThreadRow id show_project=true/>
                </For>
            </section>
        </Show>
    }
}

/// A project heading or fold: the row above a thread that Left goes to.
const HEADINGS: &str = "[data-row][aria-expanded]";

enum Step {
    First,
    Last,
    By(isize),
    /// Up to the closest heading.
    Heading,
}

fn on_list_key(list: NodeRef<html::Nav>, event: &web_sys::KeyboardEvent) {
    let Some(row) = event
        .target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return;
    };
    // Not from the name being edited, nor from the buttons beside a row.
    if !row.has_attribute("data-row") || event.ctrl_key() || event.alt_key() || event.meta_key() {
        return;
    }
    let expanded = row.get_attribute("aria-expanded");
    match (event.key().as_str(), expanded.as_deref()) {
        ("ArrowDown", _) => focus_row(list, Step::By(1)),
        ("ArrowUp", _) => focus_row(list, Step::By(-1)),
        ("Home", _) => focus_row(list, Step::First),
        ("End", _) => focus_row(list, Step::Last),
        ("ArrowRight", Some("false")) | ("ArrowLeft", Some("true")) => row.click(),
        ("ArrowRight", Some(_)) => focus_row(list, Step::By(1)),
        ("ArrowLeft", _) => focus_row(list, Step::Heading),
        _ => return,
    }
    event.prevent_default();
}

fn focus_row(list: NodeRef<html::Nav>, step: Step) {
    let Some(found) = list
        .get_untracked()
        .and_then(|list| list.query_selector_all("[data-row]").ok())
    else {
        return;
    };
    let rows: Vec<web_sys::HtmlElement> = (0..found.length())
        .filter_map(|at| found.item(at)?.dyn_into().ok())
        .collect();
    let focused = crate::ui::focused();
    let at = rows.iter().position(|row| Some(row) == focused.as_ref());
    let to = match (step, at) {
        (Step::First, _) => Some(0),
        (Step::Last, _) => rows.len().checked_sub(1),
        (Step::By(step), Some(at)) => at.checked_add_signed(step),
        (Step::Heading, Some(at)) => rows[..at]
            .iter()
            .rposition(|row| row.matches(HEADINGS).unwrap_or(false)),
        (_, None) => None,
    };
    if let Some(row) = to.and_then(|to| rows.get(to)) {
        let _ = row.focus();
    }
}
