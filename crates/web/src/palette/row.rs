//! One entry of the palette.

use super::Palette;
use super::items::{Below, Item, Keys, Picture, Run};
use crate::app::use_app;
use crate::clock::Ago;
use crate::fuzzy;
use crate::prefs::Palette as Colours;
use crate::settings::swatches;
use crate::sidebar::icon::ProjectIcon;
use crate::sidebar::search::{excerpt, marked};
use crate::sidebar::status::StatusLabel;
use crate::state::sidebar::Label;
use crate::thread_actions::JUMPS;
use crate::ui::{AgentLogo, Glyph, Icon, Kbd, Logo};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::ThreadId;

/// Letters of a branch, whose end often tells it apart.
const BRANCH: usize = 28;
/// Letters of a message shown under a title.
const EXCERPT: usize = 90;

/// At most `most` characters, cut in the middle.
fn shorten_middle(text: &str, most: usize) -> String {
    let count = text.chars().count();
    if count <= most {
        return text.to_owned();
    }
    let kept = most.saturating_sub(1);
    let start: String = text.chars().take(kept.div_ceil(2)).collect();
    let end: String = text.chars().skip(count - kept / 2).collect();
    format!("{start}…{end}")
}

#[component]
pub(super) fn Row(palette: Palette, at: usize, item: Item) -> impl IntoView {
    let app = use_app();
    let cursor = palette.cursor;
    let picture = match item.picture {
        Picture::Icon(icon) => view! { <Glyph icon/> }.into_any(),
        Picture::Brand(brand) => view! { <Logo brand/> }.into_any(),
        Picture::Project(id) => view! { <ProjectIcon id/> }.into_any(),
    };
    let title = title(&item.title, &item.chars, item.name_from);
    let has_more = matches!(item.run, Run::Page(_));
    let keys = item.keys;
    let keys = move || {
        app.commands.shortcut(match keys? {
            Keys::Of(id) => id,
            Keys::Nth(at) => JUMPS.get(at)?,
        })
    };
    let end = move || match keys() {
        Some(keys) => Some(view! { <Kbd keys/> }.into_any()),
        None => has_more.then(|| view! { <Glyph icon=Icon::ChevronRight/> }.into_any()),
    };
    let (below, state) = match item.below {
        Below::None => (None, None),
        Below::Text(text) => (
            Some(
                view! { <span class="palette-below truncate" dir="auto">{text}</span> }.into_any(),
            ),
            None,
        ),
        Below::Excerpt(text) => {
            let text = excerpt(&text, EXCERPT);
            let chars = palette
                .text
                .with_untracked(|query| fuzzy::find(query, &text));
            let chars = chars.map(|found| found.chars).unwrap_or_default();
            let text = marked(&text, &chars);
            (
                Some(
                    view! { <span class="palette-below truncate" dir="auto">{text}</span> }
                        .into_any(),
                ),
                None,
            )
        }
        Below::Thread(id) => (
            Some(view! { <Place id=id.clone()/> }.into_any()),
            Some(view! { <State id/> }),
        ),
    };
    let swatches = match item.run {
        Run::Palette(colours) => Some(view! { <Swatches colours/> }),
        _ => None,
    };
    view! {
        <div
            class="palette-row" class:current=move || cursor.is_at(at)
            role="option" id=cursor.row_id(at)
            aria-selected=move || if cursor.is_at(at) { "true" } else { "false" }
            on:pointermove=move |_| cursor.go(at)
            // The field keeps the focus.
            on:mousedown=|event| event.prevent_default()
            on:click=move |_| palette.choose(at)
        >
            {picture}
            <span class="palette-text">
                <span class="palette-line">
                    <span class="palette-title truncate" dir="auto">{title}</span>
                    {(!item.detail.is_empty()).then(|| view! {
                        <span class="palette-detail truncate" dir="auto">{item.detail}</span>
                    })}
                </span>
                {below}
            </span>
            {state}
            {item.current.then(|| view! { <span class="palette-tag">{t!("Current", "Actuel")}</span> })}
            {swatches}
            {end}
        </div>
    }
}

/// The title with what matched marked. A name in it stands out.
fn title(text: &str, chars: &[usize], name_from: Option<usize>) -> impl IntoView + use<> {
    let Some(at) = name_from else {
        return marked(text, chars).into_any();
    };
    let start: String = text.chars().take(at).collect();
    let name: String = text.chars().skip(at).collect();
    let (before, after): (Vec<usize>, Vec<usize>) = chars.iter().partition(|&&char| char < at);
    let after: Vec<usize> = after.into_iter().map(|char| char - at).collect();
    view! {
        {marked(&start, &before)}
        <strong>{marked(&name, &after)}</strong>
    }
    .into_any()
}

/// Project, branch and agent of a thread.
#[component]
fn Place(id: ThreadId) -> impl IntoView {
    let app = use_app();
    let is_open = app.router.thread_untracked().as_ref() == Some(&id);
    let agent = Signal::derive({
        let id = id.clone();
        move || {
            app.shell
                .thread(&id)
                .and_then(|thread| app.shell.agent(&thread.config.agent))
        }
    });
    let thread = app.shell.thread_untracked(&id);
    thread.map(|thread| {
        let project = thread.project_id.clone();
        let name = untrack(|| app.shell.project(&project)).map(|project| project.name);
        let branch = thread
            .workspace
            .branch
            .as_deref()
            .map(|branch| shorten_middle(branch, BRANCH));
        view! {
            <span class="palette-below palette-place">
                <ProjectIcon id=project/>
                <span class="truncate" dir="auto">{name}</span>
                {branch.map(|branch| view! { <span class="truncate" dir="auto">{branch}</span> })}
                <AgentLogo agent/>
                {is_open.then(|| view! { <span>{t!("Current thread", "Fil actuel")}</span> })}
            </span>
        }
    })
}

/// How a thread goes, and when it was last active.
#[component]
fn State(id: ThreadId) -> impl IntoView {
    let app = use_app();
    let signal = app
        .shell
        .threads
        .with_untracked(|threads| threads.get(&id).cloned());
    signal.map(|thread| {
        let thread = RwSignal::from(thread);
        let has_label = Memo::new(move |_| thread.with(|thread| Label::of(thread).is_some()));
        let at = Signal::derive(move || thread.with(|thread| thread.last_activity_at));
        view! {
            {move || has_label.get().then(|| view! { <StatusLabel thread/> })}
            <span class="palette-time tabular"><Ago at/></span>
        }
    })
}

/// The colours of a theme in light and dark.
#[component]
fn Swatches(colours: Colours) -> impl IntoView {
    let swatch = |dark| {
        let colours = swatches::of(colours, dark);
        let fill = format!(
            "linear-gradient(135deg, {} 50%, {} 50%)",
            colours.background, colours.primary
        );
        view! { <span class="palette-swatch" style:background=fill></span> }
    };
    view! { <span class="palette-swatches" aria-hidden="true">{swatch(false)}{swatch(true)}</span> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_branches_keep_their_start_and_their_end() {
        assert_eq!(shorten_middle("main", 4), "main");
        assert_eq!(shorten_middle("trunk", 4), "tr…k");
        assert_eq!(shorten_middle("feat/été🦀", 5), "fe…é🦀");
        assert_eq!(shorten_middle("", 0), "");
        assert_eq!(shorten_middle("ab", 1), "…");
    }
}
