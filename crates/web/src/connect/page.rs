//! Addresses of the Connect pages, and the frame around them.

use super::use_connect;
use crate::app::use_app;
use crate::ui::{Button, Glyph, Icon, Kind, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::PRODUCT;
use wasm_bindgen::JsValue;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// `/`, and any address that is not known.
    Machines,
    /// `/settings`
    Settings,
    /// `/add`, where the link of a new machine leads.
    Add,
    /// `/reset`, where the owner types the code of `reset-owner`.
    Reset,
    /// `/join#CODE`, where a link from the owner makes an account or gives a new password.
    Join,
    /// `/mentions-legales`: who runs the server.
    Notice,
    /// `/confidentialite`: what the server stores.
    Privacy,
    /// `/conditions`: the terms of use.
    Terms,
}

impl Page {
    pub fn parse(path: &str) -> Self {
        match path.trim_end_matches('/') {
            "/settings" => Self::Settings,
            "/reset" => Self::Reset,
            "/add" => Self::Add,
            "/join" => Self::Join,
            "/mentions-legales" => Self::Notice,
            "/confidentialite" => Self::Privacy,
            "/conditions" => Self::Terms,
            _ => Self::Machines,
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Self::Machines => "/",
            Self::Settings => "/settings",
            Self::Reset => "/reset",
            Self::Add => "/add",
            Self::Join => "/join",
            Self::Notice => "/mentions-legales",
            Self::Privacy => "/confidentialite",
            Self::Terms => "/conditions",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Machines => t!("Machines", "Machines"),
            Self::Settings => t!("Settings", "Réglages"),
            Self::Reset => t!("New password", "Nouveau mot de passe"),
            Self::Add => t!("Add a machine", "Ajouter une machine"),
            Self::Join => t!("Join", "Rejoindre"),
            Self::Notice => t!("Legal notice", "Mentions légales"),
            Self::Privacy => t!("Privacy", "Confidentialité"),
            Self::Terms => t!("Terms of use", "Conditions d’utilisation"),
        }
    }

    /// Read by anyone, signed in or not.
    pub fn is_legal(self) -> bool {
        matches!(self, Self::Notice | Self::Privacy | Self::Terms)
    }
}

/// The page of the address bar.
pub fn current() -> Page {
    Page::parse(&location().pathname().unwrap_or_default())
}

/// Puts a page in the address bar.
pub fn push(page: Page) {
    if page != current()
        && let Ok(history) = window().history()
    {
        // Browsers throttle runaway navigation by throwing; the screen still changes.
        let _ = history.push_state_with_url(&JsValue::NULL, "", Some(page.path()));
    }
}

/// Takes a code that was used out of the address bar and the history.
pub fn forget_code(page: Page) {
    if let Ok(history) = window().history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(page.path()));
    }
}

/// A link to a page, followed without loading the document again.
#[component]
pub fn PageLink(
    to: Page,
    #[prop(default = "")] class: &'static str,
    children: Children,
) -> impl IntoView {
    let connect = use_connect();
    view! {
        <a
            href=to.path() class=class
            aria-current=move || (connect.page.get() == to).then_some("page")
            on:click=move |event| {
                let elsewhere =
                    event.ctrl_key() || event.meta_key() || event.shift_key() || event.alt_key();
                if !elsewhere {
                    event.prevent_default();
                    connect.go(to);
                }
            }
        >
            {children()}
        </a>
    }
}

/// The bar at the top, and the page under it.
#[component]
pub fn Frame(children: Children) -> impl IntoView {
    let app = use_app();
    let connect = use_connect();
    let busy = RwSignal::new(false);
    let sign_out = move |_| {
        busy.set(true);
        spawn_local(async move {
            match super::api::sign_out().await {
                Ok(()) => {
                    // The next one to sign in starts from the machines. A link stays open: that
                    // is why the person signed out.
                    if connect.page.get_untracked() != Page::Join {
                        connect.go(Page::Machines);
                    }
                    connect.load();
                }
                Err(problem) => app.ui.toasts.error(problem.message),
            }
            let _ = busy.try_set(false);
        });
    };
    view! {
        <div class="connect">
            <header class="connect-bar">
                <PageLink to=Page::Machines class="connect-brand">
                    <img src="/icon.svg" alt="" width="20" height="20"/>
                    <span class="cut">{PRODUCT}</span>
                </PageLink>
                <nav class="connect-nav" aria-label={t!("Pages", "Pages")}>
                    <PageLink to=Page::Machines>
                        <Glyph icon=Icon::Server/>
                        <span>{t!("Machines", "Machines")}</span>
                    </PageLink>
                    <PageLink to=Page::Settings>
                        <Glyph icon=Icon::Settings2/>
                        <span>{t!("Settings", "Réglages")}</span>
                    </PageLink>
                </nav>
                <Button kind=Kind::Ghost size=Size::Sm busy on:click=sign_out>{t!("Sign out", "Se déconnecter")}</Button>
            </header>
            <main class="page-scroll topbar-fade">
                <div class="page settings-body">{children()}</div>
            </main>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_round_trip() {
        for page in [
            Page::Machines,
            Page::Settings,
            Page::Reset,
            Page::Add,
            Page::Join,
            Page::Notice,
            Page::Privacy,
            Page::Terms,
        ] {
            assert_eq!(Page::parse(page.path()), page);
        }
        assert_eq!(Page::parse("/settings/"), Page::Settings);
        for unknown in ["", "/nothing", "/settings/more", "/m/mac_1"] {
            assert_eq!(Page::parse(unknown), Page::Machines, "{unknown}");
        }
    }
}
