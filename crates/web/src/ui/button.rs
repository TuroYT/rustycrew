//! Buttons.

use super::icon::{Glyph, Icon};
use super::small::Spinner;
use crate::app::use_app;
use leptos::prelude::*;

/// What a button looks like. One [`Kind::Primary`] per view at most.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// The main action, in the colour of the palette.
    Primary,
    /// Text with a line around it.
    #[default]
    Outline,
    Secondary,
    /// Nothing around it until hovered, for toolbars.
    Ghost,
    /// Same, with quieter text.
    GhostMuted,
    /// Destroys something, in a dialog that asks about it.
    Destructive,
    DestructiveOutline,
    GhostDestructive,
    GhostWarning,
    WarningOutline,
    /// A pill floating over content.
    Glass,
    Link,
}

/// Height below 640px, then from there on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    /// 36, 32
    #[default]
    Normal,
    /// 32, 28
    Sm,
    /// 28, 24
    Xs,
    /// 40, 36
    Lg,
    /// 44, 40
    Xl,
    /// 28 everywhere, small text
    Compact,
    /// 20 everywhere
    Micro,
    /// 16 everywhere, for an icon alone
    Tiny,
    /// 44, 28
    SmTouch,
    /// 32, 28, round ends
    SmPill,
    /// 24, 20, round ends
    XsPill,
}

/// The classes of a button, for the elements that look like one: links, menu triggers.
pub const fn button_class(kind: Kind, size: Size) -> [&'static str; 3] {
    let kind = match kind {
        Kind::Primary => "button-primary",
        Kind::Outline => "button-outline",
        Kind::Secondary => "button-secondary",
        Kind::Ghost => "button-ghost",
        Kind::GhostMuted => "button-ghost-muted",
        Kind::Destructive => "button-destructive",
        Kind::DestructiveOutline => "button-destructive-outline",
        Kind::GhostDestructive => "button-ghost-destructive",
        Kind::GhostWarning => "button-ghost-warning",
        Kind::WarningOutline => "button-warning-outline",
        Kind::Glass => "button-glass",
        Kind::Link => "button-link",
    };
    let size = match size {
        Size::Normal => "",
        Size::Sm => "button-sm",
        Size::Xs => "button-xs",
        Size::Lg => "button-lg",
        Size::Xl => "button-xl",
        Size::Compact => "button-compact",
        Size::Micro => "button-micro",
        Size::Tiny => "button-tiny",
        Size::SmTouch => "button-sm-touch",
        Size::SmPill => "button-sm-pill",
        Size::XsPill => "button-xs-pill",
    };
    ["button", kind, size]
}

/// [`button_class`] as the value of a `class` attribute.
pub fn button_classes(kind: Kind, size: Size) -> String {
    button_class(kind, size).join(" ").trim_end().to_owned()
}

/// A button with text. Handlers and attributes go on it directly:
/// `<Button kind=Kind::Primary on:click=move |_| save()>"Save"</Button>`.
#[component]
pub fn Button(
    #[prop(optional)] kind: Kind,
    #[prop(optional)] size: Size,
    /// Shown before the text.
    #[prop(optional, into)]
    icon: Option<Icon>,
    #[prop(optional, into)] disabled: Signal<bool>,
    /// The action is running: the button is disabled and shows it.
    #[prop(optional, into)]
    busy: Signal<bool>,
    children: Children,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class=button_classes(kind, size)
            disabled=move || disabled.get() || busy.get()
            aria-busy=move || busy.get().then_some("true")
        >
            {move || {
                if busy.get() {
                    Some(view! { <Spinner/> }.into_any())
                } else {
                    icon.map(|icon| view! { <Glyph icon/> }.into_any())
                }
            }}
            {children()}
        </button>
    }
}

/// A square button with an icon only. `label` names it for screen readers and shows
/// as a tooltip, next to the shortcut of `command`.
#[component]
pub fn IconButton(
    #[prop(into)] icon: Signal<Icon>,
    #[prop(into)] label: Signal<String>,
    #[prop(default = Kind::Ghost)] kind: Kind,
    #[prop(default = Size::Sm)] size: Size,
    /// Id in the command catalog whose shortcut the tooltip shows.
    #[prop(optional)]
    command: Option<&'static str>,
    #[prop(optional, into)] disabled: Signal<bool>,
    /// For toggles: whether what it controls is on.
    #[prop(optional, into)]
    pressed: Option<Signal<bool>>,
) -> impl IntoView {
    let commands = use_app().commands;
    view! {
        <button
            type="button"
            class=format!("{} button-icon", button_classes(kind, size))
            disabled=disabled
            aria-label=label
            aria-pressed=move || pressed.map(|on| if on.get() { "true" } else { "false" })
            data-tip=label
            data-tip-keys=move || command.and_then(|id| commands.shortcut(id))
        >
            <Glyph icon/>
        </button>
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InlineTone {
    #[default]
    Normal,
    Muted,
    Destructive,
}

/// An action in the middle of a text, underlined when hovered.
#[component]
pub fn InlineButton(
    #[prop(optional)] tone: InlineTone,
    #[prop(optional, into)] disabled: Signal<bool>,
    children: Children,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="inline-button"
            class:muted=tone == InlineTone::Muted
            class:destructive=tone == InlineTone::Destructive
            disabled=disabled
        >
            {children()}
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_have_no_trailing_space() {
        assert_eq!(
            button_classes(Kind::Outline, Size::Normal),
            "button button-outline"
        );
        assert_eq!(
            button_classes(Kind::Ghost, Size::Xs),
            "button button-ghost button-xs"
        );
    }
}
