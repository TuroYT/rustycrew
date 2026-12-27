//! Settings of a member: deleting the account.

use super::field::{Field, Purpose};
use super::page::Page;
use super::settings::words;
use super::{api, use_connect};
use crate::app::use_app;
use crate::prefs::storage;
use crate::remote::vault;
use crate::settings::controls::{Block, Row};
use crate::ui::{Button, Dialog, Kind, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;

#[component]
pub fn DeleteAccount() -> impl IntoView {
    let open = RwSignal::new(false);
    view! {
        <Block title="Leave this server">
            <Row words=words("Delete my account", "Removes your account, your machines from this list and your sessions. Nothing on your computers is touched.")>
                <Button kind=Kind::DestructiveOutline size=Size::Sm on:click=move |_| open.set(true)>
                    "Delete my account"
                </Button>
            </Row>
        </Block>
        <Show when=move || open.get()><Confirm on_close=move |()| open.set(false)/></Show>
    }
}

#[component]
fn Confirm(#[prop(into)] on_close: Callback<()>) -> impl IntoView {
    const FORM: &str = "connect-delete-form";
    let app = use_app();
    let connect = use_connect();
    let password = RwSignal::new(String::new());
    let problem = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let typed = password.get_untracked();
        if typed.is_empty() {
            problem.set(Some("Type your password.".into()));
            return;
        }
        problem.set(None);
        busy.set(true);
        spawn_local(async move {
            match api::delete_account(typed).await {
                Ok(()) => {
                    // The keys of this browser are of no use without the account.
                    storage::forget_machines();
                    if let Err(failed) = vault::forget_all().await {
                        app.ui.toasts.error(failed);
                    }
                    app.ui.toasts.info("Your account was deleted");
                    connect.go(Page::Machines);
                    connect.load();
                }
                Err(failed) => {
                    let _ = problem.try_set(Some(connect.explain(failed)));
                    let _ = busy.try_set(false);
                }
            }
        });
    };
    view! {
        <Dialog
            title="Delete your account?"
            description="This cannot be undone. Your machines stop being reachable through this server at once."
            size="small"
            on_close
            footer=Box::new(move || view! {
                <Button size=Size::Sm on:click=move |_| on_close.run(())>"Cancel"</Button>
                <Button kind=Kind::Destructive size=Size::Sm busy attr:r#type="submit" attr:form=FORM>
                    "Delete account"
                </Button>
            }.into_any())
        >
            <form id=FORM class="connect-form" novalidate on:submit=move |event| {
                event.prevent_default();
                submit();
            }>
                <Field
                    label="Password" purpose=Purpose::Password value=password autofocus=true
                    disabled=busy error=problem
                />
            </form>
        </Dialog>
    }
}
