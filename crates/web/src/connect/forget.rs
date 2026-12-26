//! Settings: leaves nothing of the account on this browser.

use super::page::Page;
use super::settings::words;
use super::{api, use_connect};
use crate::app::use_app;
use crate::prefs::storage;
use crate::remote::vault;
use crate::settings::controls::{Block, Row};
use crate::ui::{Button, Choice, Kind, Question, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;

#[component]
pub fn ForgetBrowser() -> impl IntoView {
    let app = use_app();
    let connect = use_connect();
    let busy = RwSignal::new(false);
    let forget = move || {
        busy.set(true);
        spawn_local(async move {
            storage::forget_machines();
            let kept = vault::forget_all().await;
            let left = api::sign_out().await;
            if let Err(problem) = kept {
                app.ui.toasts.error(problem);
            }
            match left {
                Ok(()) => {
                    connect.go(Page::Machines);
                    connect.load();
                }
                Err(problem) => app.ui.toasts.error(connect.explain(problem)),
            }
            let _ = busy.try_set(false);
        });
    };
    let ask = move |_| {
        app.ui.ask(
            Question::new(
                "Sign out and forget this browser?",
                "Its keys and unsent drafts are deleted. Each machine then has to approve it again. The machines still list it among their devices until you revoke it there.",
            ),
            vec![Choice::danger("Sign out and forget", forget)],
        );
    };
    view! {
        <Block title="This browser">
            <Row words=words("Forget this browser", "For a computer that is not yours. Signing out alone keeps the keys that open your machines, for the next time you sign in.")>
                <Button kind=Kind::DestructiveOutline size=Size::Sm busy on:click=ask>"Sign out and forget"</Button>
            </Row>
        </Block>
    }
}
