//! The notifications of the phone: the app watches every machine while no page is open. What is
//! chosen here lives in the shell.

use super::settings::{AppState, Kept};
use super::{Phone, ToShell, get};
use crate::app::App;
use crate::router::Route;
use crate::settings::controls::{Row, SwitchRow};
use crate::settings::index;
use crate::ui::{Button, Size};
use leptos::prelude::*;
use rustycrew_i18n::t;
use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Watching {
    pub on: bool,
    /// Finished turns stay quiet.
    pub only_waiting: bool,
    /// Android shows notifications of this app.
    pub allowed: bool,
    /// Android does not limit the battery use of this app.
    pub unlimited: bool,
    pub machines: Vec<Watched>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
pub struct Watched {
    pub id: String,
    pub name: String,
    pub state: Watch,
    /// Why it is not watched now, and what the user can change to spare the battery.
    pub note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Watch {
    Connecting,
    Watching,
    /// Tries again by itself.
    Waiting,
    Ended,
}

impl Watch {
    fn label(self) -> &'static str {
        match self {
            Self::Connecting => t!("Connecting…", "Connexion…"),
            Self::Watching => t!("Watching", "Surveillée"),
            Self::Waiting => t!("Not reached", "Injoignable"),
            Self::Ended => t!("Not approved", "Non autorisée"),
        }
    }
}

#[component]
pub fn NoticeRows(phone: Phone) -> impl IntoView {
    let now = Memo::new(move |_| {
        let app = phone.app.get();
        app.map(|app| app.watch).unwrap_or_default()
    });
    let on = Memo::new(move |_| now.with(|now| now.on));
    let blocked = move || now.with(|now| now.on && !now.allowed);
    let watch = Kept {
        phone,
        initial: false,
        field: |app: &mut AppState| &mut app.watch.on,
        message: |on| ToShell::Watch { on },
    };
    let only_waiting = Kept {
        phone,
        initial: false,
        field: |app| &mut app.watch.only_waiting,
        message: |on| ToShell::WatchOnlyWaiting { on },
    };
    view! {
        <SwitchRow entry=&index::APP_NOTICES binding=watch/>
        <Show when=blocked>
            <Row words=&index::APP_NOTICES_BLOCKED>
                <Button size=Size::Sm on:click=move |_| phone.tell(&ToShell::NoticeSettings)>
                    {t!("Open settings", "Ouvrir les réglages")}
                </Button>
            </Row>
        </Show>
        <Show when=move || on.get()>
            <SwitchRow entry=&index::APP_NOTICES_WAITING binding=only_waiting/>
            <Row
                words=&index::APP_BATTERY
                note=move || {
                    let unlimited = now.with(|now| now.unlimited);
                    let text = if unlimited {
                        t!("Exempt.", "Exemptée.")
                    } else {
                        t!(
                            "Not exempt. On some phones, news may come late or only when you open the app.",
                            "Non exemptée. Sur certains téléphones, les nouvelles arrivent tard, ou seulement à l’ouverture de l’appli."
                        )
                    };
                    view! { <span role="status">{text}</span> }
                }
            >
                <Show when=move || !now.with(|now| now.unlimited)>
                    <Button size=Size::Sm on:click=move |_| phone.tell(&ToShell::Battery)>{t!("Allow", "Autoriser")}</Button>
                </Show>
            </Row>
            <Row words=&index::APP_WATCHED wide=true>
                <ul class="phone-watched">
                    <For each=move || now.with(|now| now.machines.clone()) key=|m| m.clone() let:machine>
                        <li>
                            <strong>{machine.name}</strong>
                            " "
                            <span role="status">{machine.state.label()}</span>
                            {(!machine.note.is_empty()).then(|| view! { <p class="srow-hint">{machine.note}</p> })}
                        </li>
                    </For>
                </ul>
            </Row>
        </Show>
    }
}

/// Opens the thread of a notification that was tapped.
pub fn follow(app: App) {
    let Some(phone) = get() else {
        return;
    };
    Effect::new(move || {
        if let Some(thread) = phone.wanted.get() {
            phone.wanted.set(None);
            app.router.go(Route::Thread(thread));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_shell_says_of_the_watch_is_read() {
        let json = r#"{"on":true,"only_waiting":false,"allowed":true,"unlimited":false,"machines":[
            {"id":"a","name":"é","state":"waiting","note":"é does not answer."}]}"#;
        let read: Watching = serde_json::from_str(json).unwrap();
        assert_eq!(read.machines[0].state.label(), "Not reached");
        assert!(read.on && read.allowed && !read.unlimited);
    }
}
