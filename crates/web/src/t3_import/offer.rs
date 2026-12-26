//! Says once that T3 Code is on this machine, as long as there is no project.

use crate::app::{App, use_app};
use crate::prefs::storage;
use crate::ui::{Button, Glyph, Icon, Kind, Overlay, Size};
use crate::welcome::Part;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::ImportFind;

/// Set once somebody answered, on this device.
const SEEN: &str = "rustycrew.import-t3";

pub(super) fn remember() {
    storage::set(SEEN, &true);
}

const WORDS: &str = "T3 Code is on this computer. RustyCrew can take over its projects, agents, settings and shortcuts.";

#[derive(Clone, Copy)]
struct Offer {
    shown: Memo<bool>,
    found: RwSignal<bool>,
}

impl Offer {
    fn dismiss(self) {
        remember();
        self.found.set(false);
    }
}

/// Asks the server once, and only when nothing is there yet.
fn offer(app: App) -> Offer {
    let found = RwSignal::new(false);
    let asked = StoredValue::new(false);
    let is_empty = Memo::new(move |_| {
        app.shell.server.with(Option::is_some)
            && app.shell.full_access()
            && app.shell.projects.with(Vec::is_empty)
    });
    Effect::new(move || {
        if !is_empty.get() {
            found.set(false);
            return;
        }
        if asked.get_value() || storage::get(SEEN).is_some() {
            return;
        }
        asked.set_value(true);
        let reply = app.net.call(ImportFind {});
        spawn_local(async move {
            // Not worth a message: the settings have the same with its errors.
            let Ok(source) = reply.await else { return };
            if is_empty.try_get_untracked() == Some(true) {
                let _ = found.try_set(source.folder.is_some());
            }
        });
    });
    Offer {
        shown: Memo::new(move |_| {
            // An import answers too, in a dialog that closes.
            app.ui.overlay.track();
            found.get() && storage::get(SEEN).is_none()
        }),
        found,
    }
}

/// The line at the top of an empty sidebar.
#[component]
pub fn SidebarOffer() -> impl IntoView {
    let app = use_app();
    let offer = offer(app);
    view! {
        <Show when=move || offer.shown.get()>
            <div class="sidebar-offer" role="status">
                <Glyph icon=Icon::FolderSearch/>
                <p>{WORDS}</p>
                <button
                    type="button" class="corner-button" aria-label="Not now" data-tip="Not now"
                    on:click=move |_| offer.dismiss()
                >
                    <Glyph icon=Icon::X/>
                </button>
                <div class="sidebar-offer-actions">
                    <button
                        type="button" class="empty-button"
                        on:click=move |_| app.ui.show(Overlay::ImportT3(None))
                    >
                        "Import from T3 Code…"
                    </button>
                </div>
            </div>
        </Show>
    }
}

/// The same as a part of the welcome.
#[component]
pub fn WelcomeOffer() -> impl IntoView {
    let app = use_app();
    let offer = offer(app);
    view! {
        <Show when=move || offer.shown.get()>
            <Part title="T3 Code">
                <div class="welcome-find">
                    <Glyph icon=Icon::FolderSearch/>
                    <span class="welcome-words">
                        <strong>"Bring in your setup"</strong>
                        <small>{WORDS}</small>
                    </span>
                    <Button kind=Kind::Ghost size=Size::Sm on:click=move |_| offer.dismiss()>
                        "Not now"
                    </Button>
                    <Button size=Size::Sm on:click=move |_| app.ui.show(Overlay::ImportT3(None))>
                        "See what it brings…"
                    </Button>
                </div>
            </Part>
        </Show>
    }
}
