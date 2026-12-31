//! The bar at the top of a screen.

use leptos::prelude::*;
use rustycrew_i18n::t;

/// Where the screen is, and what it puts on the right. The fixed buttons of the window have
/// their room kept at both ends.
#[component]
pub fn WorkspaceHeader(
    /// [`Crumb`]s from the outermost to the screen itself.
    #[prop(into)]
    crumbs: ViewFn,
    /// Buttons on the right.
    #[prop(optional, into)]
    actions: ViewFn,
) -> impl IntoView {
    view! {
        <header class="topbar">
            <nav class="crumbs" aria-label={t!("Breadcrumb", "Fil d’Ariane")}><ol>{crumbs.run()}</ol></nav>
            <div class="topbar-actions">{actions.run()}</div>
        </header>
    }
}

/// One step of the way to a screen. The last one is the title of the page.
#[component]
pub fn Crumb(
    /// Where it leads. None for the screen itself.
    #[prop(optional, into)]
    href: Option<String>,
    children: Children,
) -> impl IntoView {
    match href {
        Some(href) => view! { <li><a class="truncate" href=href>{children()}</a></li> }.into_any(),
        None => {
            view! { <li aria-current="page"><h1 class="truncate" dir="auto">{children()}</h1></li> }
                .into_any()
        }
    }
}
