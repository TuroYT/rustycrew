//! Buttons.

use super::icon::{Glyph, Icon};
use crate::app::use_app;
use leptos::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Text with a line around it.
    #[default]
    Secondary,
    /// The one main action of a view, in ink.
    Primary,
    /// No line until hovered, for toolbars.
    Quiet,
    /// Destroys something.
    Danger,
}

impl Kind {
    fn class(self) -> &'static str {
        match self {
            Self::Secondary => "button",
            Self::Primary => "button button-primary",
            Self::Quiet => "button button-quiet",
            Self::Danger => "button button-danger",
        }
    }
}

/// A button with text. Handlers and attributes go on it directly:
/// `<Button kind=Kind::Primary on:click=move |_| save()>"Save"</Button>`.
#[component]
pub fn Button(
    #[prop(optional)] kind: Kind,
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
            class=kind.class()
            disabled=move || disabled.get() || busy.get()
            aria-busy=move || busy.get().then_some("true")
        >
            {icon.map(|icon| view! { <Glyph icon/> })}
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
            class="icon-button"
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
