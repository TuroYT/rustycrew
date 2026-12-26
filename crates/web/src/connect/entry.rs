//! What a browser without a session sees: setup, sign-in, new password of the owner.

use super::api::{self, Problem};
use super::field::{Field, Purpose};
use super::page::{Page, PageLink};
use super::{Connect, use_connect};
use crate::connection::Standalone;
use crate::net::http::device_name;
use crate::ui::{Button, Kind, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_connect_api::{self as wire, MIN_PASSWORD_CHARS, check_name, check_password};
use rustycrew_proto::PRODUCT;

/// What is wrong with a form: under one field, or under all of them.
#[derive(Clone, Copy)]
pub(super) struct Form {
    connect: Connect,
    pub(super) busy: RwSignal<bool>,
    problem: RwSignal<Option<(Place, String)>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Code,
    Name,
    Password,
    /// What the server answered.
    Whole,
}

impl Form {
    pub(super) fn new() -> Self {
        Self {
            connect: use_connect(),
            busy: RwSignal::new(false),
            problem: RwSignal::new(None),
        }
    }

    pub(super) fn error(self, place: Place) -> Signal<Option<String>> {
        Signal::derive(move || {
            let problem = self.problem.get();
            problem.filter(|(at, _)| *at == place).map(|(_, text)| text)
        })
    }

    /// Sends the form once its fields are right, then lets the page follow.
    pub(super) fn send(
        self,
        checks: Vec<(Place, Result<(), String>)>,
        call: impl Future<Output = Result<(), Problem>> + 'static,
    ) {
        if self.busy.get_untracked() {
            return;
        }
        let wrong = checks
            .into_iter()
            .find_map(|(place, check)| Some((place, check.err()?)));
        let is_right = wrong.is_none();
        self.problem.set(wrong);
        if !is_right {
            return;
        }
        self.busy.set(true);
        let connect = self.connect;
        spawn_local(async move {
            match call.await {
                Ok(()) => {
                    if matches!(connect.page.get_untracked(), Page::Reset | Page::Join) {
                        connect.go(Page::Machines);
                    }
                    connect.load();
                }
                Err(problem) => {
                    let _ = self.problem.try_set(Some((Place::Whole, problem.message)));
                    let _ = self.busy.try_set(false);
                }
            }
        });
    }
}

pub(super) fn given(text: &str, missing: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        Err(missing.to_owned())
    } else {
        Ok(())
    }
}

/// The button at the end of a form, and what the server answered.
#[component]
pub(super) fn Submit(form: Form, label: &'static str, busy_label: &'static str) -> impl IntoView {
    let refused = form.error(Place::Whole);
    view! {
        {move || refused.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
        <div class="standalone-actions">
            <Button kind=Kind::Primary size=Size::Sm busy=form.busy attr:r#type="submit">
                {move || if form.busy.get() { busy_label } else { label }}
            </Button>
        </div>
    }
}

pub(super) fn password_rule() -> String {
    format!("{MIN_PASSWORD_CHARS} characters or more.")
}

/// The first start: whoever has the code of the log becomes the owner.
#[component]
pub fn SetUp() -> impl IntoView {
    let (code, name, password) = (text(), text(), text());
    let form = Form::new();
    let submit = move || {
        let filled = wire::SetUp {
            code: code.get_untracked(),
            name: name.get_untracked().trim().to_owned(),
            password: password.get_untracked(),
            browser: device_name(),
        };
        let checks = vec![
            (Place::Code, given(&filled.code, "Type the setup code.")),
            (Place::Name, check_name(&filled.name)),
            (Place::Password, check_password(&filled.password)),
        ];
        form.send(checks, async move { api::set_up(&filled).await });
    };
    view! {
        <Standalone title=format!("Set up {PRODUCT} Connect")>
            <p class="muted">
                "This server has no owner yet. Your account will manage it, and will list the machines you add."
            </p>
            <form class="standalone-form" novalidate on:submit=move |event| {
                event.prevent_default();
                submit();
            }>
                <Field
                    label="Setup code" purpose=Purpose::Code value=code autofocus=true disabled=form.busy
                    error=form.error(Place::Code) hint="It is in the log of the server, new at each start."
                />
                <Field
                    label="Name" purpose=Purpose::Name value=name disabled=form.busy
                    error=form.error(Place::Name) hint="Letters from A to Z, digits, dots, dashes and underscores."
                />
                <Field
                    label="Password" purpose=Purpose::NewPassword value=password disabled=form.busy
                    error=form.error(Place::Password) hint=password_rule()
                />
                <Submit form label="Create account" busy_label="Creating account"/>
            </form>
        </Standalone>
    }
}

#[component]
pub fn SignIn() -> impl IntoView {
    let (name, password) = (text(), text());
    let form = Form::new();
    let submit = move || {
        let filled = wire::SignIn {
            name: name.get_untracked().trim().to_owned(),
            password: password.get_untracked(),
            browser: device_name(),
        };
        let checks = vec![
            (Place::Name, given(&filled.name, "Type your name.")),
            (
                Place::Password,
                given(&filled.password, "Type your password."),
            ),
        ];
        form.send(checks, async move { api::sign_in(&filled).await });
    };
    view! {
        <Standalone title="Sign in">
            <p class="muted">"Sign in to reach your machines."</p>
            <form class="standalone-form" novalidate on:submit=move |event| {
                event.prevent_default();
                submit();
            }>
                <Field
                    label="Name" purpose=Purpose::Name value=name autofocus=true disabled=form.busy
                    error=form.error(Place::Name)
                />
                <Field
                    label="Password" purpose=Purpose::Password value=password disabled=form.busy
                    error=form.error(Place::Password)
                />
                <Submit form label="Sign in" busy_label="Signing in"/>
            </form>
            <p class="standalone-note">
                <span>
                    "Forgot the password of the owner? "
                    <PageLink to=Page::Reset class="connect-link">"Choose a new one"</PageLink>
                    ". A member asks the owner for a link."
                </span>
            </p>
        </Standalone>
    }
}

/// A new password for the owner, with the code that a command on the server prints.
#[component]
pub fn Reset() -> impl IntoView {
    let (code, password) = (text(), text());
    let form = Form::new();
    let submit = move || {
        let filled = wire::Reset {
            code: code.get_untracked(),
            password: password.get_untracked(),
            browser: device_name(),
        };
        let checks = vec![
            (Place::Code, given(&filled.code, "Type the reset code.")),
            (Place::Password, check_password(&filled.password)),
        ];
        form.send(checks, async move { api::reset(&filled).await });
    };
    view! {
        <Standalone title="Choose a new password">
            <p class="muted">
                "For the owner of this server. Run this on the computer that hosts it to get a code:"
            </p>
            <pre class="command">"docker exec CONTAINER /rustycrew-connect reset-owner"</pre>
            <form class="standalone-form" novalidate on:submit=move |event| {
                event.prevent_default();
                submit();
            }>
                <Field
                    label="Reset code" purpose=Purpose::Code value=code autofocus=true disabled=form.busy
                    error=form.error(Place::Code) hint="It works once, within an hour."
                />
                <Field
                    label="New password" purpose=Purpose::NewPassword value=password disabled=form.busy
                    error=form.error(Place::Password) hint=password_rule()
                />
                <Submit form label="Save password" busy_label="Saving password"/>
            </form>
            <p class="standalone-note">
                <span>
                    "Every browser signed in to this account is signed out. "
                    <PageLink to=Page::Machines class="connect-link">"Back to sign in"</PageLink>
                </span>
            </p>
        </Standalone>
    }
}

pub(super) fn text() -> RwSignal<String> {
    RwSignal::new(String::new())
}
