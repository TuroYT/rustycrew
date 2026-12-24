//! What is said about sending, on a shelf tucked behind the top of the composer. Styles:
//! `styles/composer.css`.

use crate::ui::{Glyph, Icon, IconButton, Kind, Size, Spinner};
use leptos::children::ViewFn;
use leptos::prelude::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Info,
    Warning,
    Error,
}

/// One notice of the shelf. The next one, or the composer, covers its lower edge.
#[component]
pub fn Banner(
    #[prop(optional)] tone: Tone,
    /// `None` shows that something is going on.
    #[prop(into)]
    icon: Option<Icon>,
    #[prop(into)] title: Signal<String>,
    /// Cut when it does not fit, and then whole on hover.
    #[prop(optional, into)]
    about: MaybeProp<String>,
    #[prop(optional, into)] actions: Option<ViewFn>,
    /// The name of the cross, and what it does.
    #[prop(optional)]
    dismiss: Option<(&'static str, Callback<()>)>,
    /// More under the line.
    #[prop(optional, into)]
    more: Option<ViewFn>,
) -> impl IntoView {
    let (class, role) = match tone {
        Tone::Info => ("shelf-banner", "status"),
        Tone::Warning => ("shelf-banner shelf-warning", "alert"),
        Tone::Error => ("shelf-banner shelf-error", "alert"),
    };
    let whole = move || {
        about
            .get()
            .map(|about| format!("{}. {about}", title.get().trim_end_matches('.')))
    };
    view! {
        <div class=class role=role>
            <div class="banner-row">
                <span class="banner-icon">
                    {match icon {
                        Some(icon) => view! { <Glyph icon/> }.into_any(),
                        None => view! { <Spinner/> }.into_any(),
                    }}
                </span>
                <span class="banner-words" data-tip=whole>
                    <strong>{move || title.get()}</strong>
                    {move || about.get().map(|about| view! { <span>{about}</span> })}
                </span>
                <span class="banner-actions">
                    {actions.map(|actions| actions.run())}
                    {dismiss.map(|(label, run)| view! {
                        <IconButton
                            icon=Icon::X label kind=Kind::Ghost size=Size::Xs
                            on:click=move |_| run.run(())
                        />
                    })}
                </span>
            </div>
            {more.map(|more| move || more.run())}
        </div>
    }
}
