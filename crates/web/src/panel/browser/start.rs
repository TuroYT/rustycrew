//! A page that has not been anywhere yet: the servers that run in the thread, or why there is
//! no browser.

use super::Page;
use crate::ui::{Button, Glyph, Icon, Size};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{BrowserHostGet, DevServersList};
use rustycrew_proto::{BrowserHost, BrowserMove, DevServer};
use std::time::Duration;

/// How often it looks for servers while it shows.
const LOOKS: Duration = Duration::from_secs(3);

#[component]
pub fn Start(page: Page) -> impl IntoView {
    let app = page.app;
    let host = RwSignal::new(None::<BrowserHost>);
    let servers = RwSignal::new(None::<Vec<DevServer>>);
    app.net.call_then(BrowserHostGet {}, move |reply| {
        if let Ok(found) = reply {
            host.try_set(Some(found));
        }
    });
    let thread = page
        .tab
        .with_untracked(|tab| tab.as_ref().map(|tab| tab.thread_id.clone()));
    let thread = StoredValue::new(thread);
    let ask = move || {
        let thread = thread.try_get_value().flatten();
        let Some(thread_id) = thread.filter(|_| app.net.is_live() && !document().hidden()) else {
            return;
        };
        app.net
            .call_then(DevServersList { thread_id }, move |reply| {
                // Once it failed, there are none to show until it works again.
                let found = reply.unwrap_or_default();
                if servers.try_with_untracked(|now| now.as_ref() != Some(&found)) == Some(true) {
                    servers.set(Some(found));
                }
            });
    };
    ask();
    if let Ok(timer) = set_interval_with_handle(ask, LOOKS) {
        on_cleanup(move || timer.clear());
    }
    let problem = Memo::new(move |_| host.with(|host| host.as_ref()?.problem.clone()));
    view! {
        {move || match problem.get() {
            Some(problem) => view! {
                <div class="empty browser-problem" role="status">
                    <h2>{t!("No browser to show pages with", "Aucun navigateur pour afficher les pages")}</h2>
                    <p>{problem}</p>
                    <Button size=Size::Sm on:click=move |_| crate::settings::open_row(app, "browser-path")>
                        {t!("Choose a browser", "Choisir un navigateur")}
                    </Button>
                </div>
            }.into_any(),
            None => view! {
                <div class="launcher">
                    <div>
                        <h3 class="cut">{t!("Servers of this thread", "Serveurs de ce fil")}</h3>
                        {move || servers.get().map(|found| view! { <Servers page found/> })}
                    </div>
                </div>
            }.into_any(),
        }}
    }
}

#[component]
fn Servers(page: Page, found: Vec<DevServer>) -> impl IntoView {
    if found.is_empty() {
        return view! {
            <p class="browser-none">
                {t!("None is running. Start one in a terminal of this thread and it shows here, or type an address above.", "Aucun n’est lancé. Démarrez-en un dans un terminal de ce fil et il apparaîtra ici, ou saisissez une adresse ci-dessus.")}
            </p>
        }
        .into_any();
    }
    let row = |server: DevServer| {
        let address = format!("localhost:{}", server.port);
        let text = format!("http://{address}");
        let go = move |_| page.go(BrowserMove::To { text: text.clone() });
        view! {
            <button type="button" class="launcher-row" on:click=go>
                <Glyph icon=Icon::Server/>
                <span class="truncate">{address}</span>
                <span class="browser-program truncate">{server.program}</span>
            </button>
        }
    };
    found.into_iter().map(row).collect_view().into_any()
}
