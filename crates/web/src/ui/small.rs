//! Small pieces: keys, badges, placeholders, section headers.

use super::icon::{Glyph, Icon};
use leptos::html;
use leptos::prelude::*;
use leptos::text_prop::TextProp;

/// The keys of a shortcut as `Commands::shortcut` writes it: `Ctrl+K`.
#[component]
pub fn Kbd(#[prop(into)] keys: TextProp) -> impl IntoView {
    view! { <kbd class="kbd">{move || keys.get()}</kbd> }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeKind {
    #[default]
    Primary,
    Secondary,
    Outline,
    Destructive,
    Error,
    Info,
    Success,
    Warning,
}

/// A word or a number that qualifies what it follows.
#[component]
pub fn Badge(
    #[prop(optional)] kind: BadgeKind,
    /// 20, then 16 from 640px on, instead of 22 and 18.
    #[prop(optional)]
    small: bool,
    children: Children,
) -> impl IntoView {
    let class = match kind {
        BadgeKind::Primary => "badge",
        BadgeKind::Secondary => "badge badge-secondary",
        BadgeKind::Outline => "badge badge-outline",
        BadgeKind::Destructive => "badge badge-destructive",
        BadgeKind::Error => "badge badge-error",
        BadgeKind::Info => "badge badge-info",
        BadgeKind::Success => "badge badge-success",
        BadgeKind::Warning => "badge badge-warning",
    };
    view! { <span class=class class:badge-sm=small>{children()}</span> }
}

/// The place of something that is loading. Sizes are CSS lengths.
#[component]
pub fn Skeleton(
    #[prop(default = "100%")] width: &'static str,
    #[prop(default = "1rem")] height: &'static str,
) -> impl IntoView {
    view! { <span class="skeleton" aria-hidden="true" style:width=width style:height=height></span> }
}

/// Something is running. It takes the size of icons around it.
#[component]
pub fn Spinner(#[prop(default = "Loading")] label: &'static str) -> impl IntoView {
    view! {
        <span class="spinner" role="status" aria-label=label>
            <Glyph icon=Icon::LoaderCircle/>
        </span>
    }
}

/// How far from an end a scrolled box still counts as being there, in pixels.
const SLACK: i32 = 1;

/// Whether there is more above and below.
fn overflow(top: i32, shown: i32, total: i32) -> (bool, bool) {
    (top > SLACK, top + shown + SLACK < total)
}

/// A scrolling box whose ends fade while there is more to see.
#[component]
pub fn ScrollFade(
    #[prop(optional, into)] class: String,
    #[prop(optional)] node: NodeRef<html::Div>,
    children: Children,
) -> impl IntoView {
    let more = RwSignal::new((false, false));
    let look = move || {
        if let Some(Some(node)) = node.try_get_untracked() {
            let now = overflow(
                node.scroll_top(),
                node.client_height(),
                node.scroll_height(),
            );
            if more.try_get_untracked().is_some_and(|before| before != now) {
                more.set(now);
            }
        }
    };
    let inner = NodeRef::<html::Div>::new();
    super::float::on_resize(node, look);
    super::float::on_resize(inner, look);
    view! {
        <div
            class=format!("scroll-fade {class}")
            class:more-above=move || more.get().0
            class:more-below=move || more.get().1
            node_ref=node
            on:scroll=move |_| look()
        >
            <div node_ref=inner>{children()}</div>
        </div>
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HeaderTone {
    #[default]
    Muted,
    Emphasized,
    Accent,
}

/// The line that opens and closes a group: name, rule, count, arrow. With nothing in the
/// group it is plain text.
#[component]
pub fn CollapsibleSectionHeader(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] count: Signal<usize>,
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] on_toggle: Callback<()>,
    #[prop(optional)] tone: HeaderTone,
) -> impl IntoView {
    let empty = Memo::new(move |_| count.get() == 0);
    let class = match tone {
        HeaderTone::Muted => "section-header",
        HeaderTone::Emphasized => "section-header emphasized",
        HeaderTone::Accent => "section-header accent",
    };
    let content = move || {
        view! {
            <span class="truncate">{label}</span>
            <span class="section-count tabular">{count}</span>
        }
    };
    move || {
        if empty.get() {
            view! { <div class=class>{content()}</div> }.into_any()
        } else {
            view! {
                <button
                    type="button"
                    class=class
                    aria-expanded=move || if open.get() { "true" } else { "false" }
                    on:click=move |_| on_toggle.run(())
                >
                    {content()}
                    <Glyph icon=Icon::ChevronDown/>
                </button>
            }
            .into_any()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_fades_only_where_there_is_more() {
        assert_eq!(overflow(0, 100, 100), (false, false));
        assert_eq!(overflow(0, 100, 101), (false, false));
        assert_eq!(overflow(0, 100, 102), (false, true));
        assert_eq!(overflow(1, 100, 300), (false, true));
        assert_eq!(overflow(2, 100, 300), (true, true));
        assert_eq!(overflow(200, 100, 300), (true, false));
        // Pulled past the top on a touch screen.
        assert_eq!(overflow(-20, 100, 300), (false, true));
    }
}
