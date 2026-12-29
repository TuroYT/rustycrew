//! The fields of the sign-in forms, written so that password managers know them.

use crate::ui::{InlineButton, InlineTone, unique};
use leptos::prelude::*;
use rustycrew_i18n::t;

/// What a field is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Name,
    Password,
    NewPassword,
    Code,
}

impl Purpose {
    fn autocomplete(self) -> &'static str {
        match self {
            Self::Name => "username",
            Self::Password => "current-password",
            Self::NewPassword => "new-password",
            Self::Code => "one-time-code",
        }
    }

    fn is_secret(self) -> bool {
        matches!(self, Self::Password | Self::NewPassword)
    }
}

/// A labelled field. A password can be shown, since it is typed only once.
#[component]
pub fn Field(
    label: &'static str,
    purpose: Purpose,
    value: RwSignal<String>,
    /// Below the field, unless there is an error.
    #[prop(optional, into)]
    hint: String,
    #[prop(into)] error: Signal<Option<String>>,
    #[prop(optional)] autofocus: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let id = format!("connect-field-{}", unique());
    let note = format!("{id}-note");
    let shown = RwSignal::new(false);
    let hidden = move || purpose.is_secret() && !shown.get();
    view! {
        <div class="field">
            <div class="connect-label">
                <label for=id.clone()>{label}</label>
                {purpose.is_secret().then(|| view! {
                    <InlineButton
                        tone=InlineTone::Muted
                        attr:aria-label=move || if shown.get() { t!("Hide password", "Masquer le mot de passe") } else { t!("Show password", "Afficher le mot de passe") }
                        on:click=move |_| shown.update(|shown| *shown = !*shown)
                    >
                        {move || if shown.get() { t!("Hide", "Masquer") } else { t!("Show", "Afficher") }}
                    </InlineButton>
                })}
            </div>
            <input
                id=id class="input" class:mono=purpose == Purpose::Code
                type=move || if hidden() { "password" } else { "text" }
                autocomplete=purpose.autocomplete() autocapitalize="none" spellcheck="false"
                autofocus=autofocus disabled=disabled
                aria-invalid=move || error.get().map(|_| "true")
                aria-describedby=note.clone()
                bind:value=value
            />
            <p id=note class="note" class:note-error=move || error.get().is_some()>
                {move || error.get().unwrap_or_else(|| hint.clone())}
            </p>
        </div>
    }
}
