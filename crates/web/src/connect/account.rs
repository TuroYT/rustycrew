//! Settings: who is signed in, and the password.

use super::api;
use super::field::{Field, Purpose};
use super::settings::words;
use super::use_connect;
use crate::app::use_app;
use crate::settings::controls::{Block, Row};
use crate::ui::{Button, Dialog, Kind, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::{ChangePassword, MIN_PASSWORD_CHARS, Me, Role, check_password};

#[component]
pub fn Account(me: Signal<Option<Me>>, #[prop(into)] on_password: Callback<()>) -> impl IntoView {
    let changing = RwSignal::new(false);
    let name = Memo::new(move |_| me.get().map(|me| me.name).unwrap_or_default());
    let role = move || match me.get().map(|me| me.role) {
        Some(Role::Owner) => "Owner of this server",
        _ => "Member",
    };
    view! {
        <Block title="Account">
            <Row words=words("Name", "")>
                <span class="connect-value">{name}<span class="muted">{role}</span></span>
            </Row>
            <Row words=words("Password", "It gives the list of your machines. Each machine approves its devices itself.")>
                <Button size=Size::Sm on:click=move |_| changing.set(true)>"Change password"</Button>
            </Row>
        </Block>
        <Show when=move || changing.get()>
            <PasswordDialog
                name on_close=move |()| changing.set(false) on_change=on_password
            />
        </Show>
    }
}

#[component]
fn PasswordDialog(
    name: Memo<String>,
    #[prop(into)] on_close: Callback<()>,
    on_change: Callback<()>,
) -> impl IntoView {
    const FORM: &str = "connect-password-form";
    let app = use_app();
    let connect = use_connect();
    let (current, new) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let new_problem = RwSignal::new(None::<String>);
    let problem = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let form = ChangePassword {
            current: current.get_untracked(),
            new: new.get_untracked(),
        };
        let missing = form.current.is_empty();
        problem.set(missing.then(|| "Type your current password.".to_owned()));
        new_problem.set(check_password(&form.new).err());
        if missing || new_problem.with_untracked(Option::is_some) {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            match api::change_password(&form).await {
                Ok(()) => {
                    app.ui
                        .toasts
                        .success("Password changed. Other browsers are signed out.");
                    on_close.run(());
                    on_change.run(());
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
            title="Change password"
            description="Every other browser signed in to this account is signed out."
            size="small"
            on_close
            footer=Box::new(move || view! {
                <Button size=Size::Sm on:click=move |_| on_close.run(())>"Cancel"</Button>
                <Button kind=Kind::Primary size=Size::Sm busy attr:r#type="submit" attr:form=FORM>
                    "Change password"
                </Button>
            }.into_any())
        >
            <form id=FORM class="connect-form" novalidate on:submit=move |event| {
                event.prevent_default();
                submit();
            }>
                // Tells a password manager which entry to change.
                <input type="text" autocomplete="username" hidden prop:value=name/>
                <Field
                    label="Current password" purpose=Purpose::Password value=current autofocus=true
                    disabled=busy error=problem
                />
                <Field
                    label="New password" purpose=Purpose::NewPassword value=new disabled=busy
                    error=new_problem hint=format!("{MIN_PASSWORD_CHARS} characters or more.")
                />
            </form>
        </Dialog>
    }
}
