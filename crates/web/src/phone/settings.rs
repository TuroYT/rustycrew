//! The settings of the app itself: they live in the phone, and the shell applies them.

use super::notices::{NoticeRows, Watching};
use super::{Phone, ToShell};
use crate::settings::controls::{Binding, Block, Ctx, Row, SwitchRow};
use crate::settings::index;
use crate::settings::save::Status;
use crate::ui::{Button, Size};
use leptos::prelude::*;
use rustycrew_i18n::t;
use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct AppState {
    pub version: String,
    pub lock: bool,
    /// A newer version, once one was found.
    pub update: Option<String>,
    pub step: Step,
    /// How the last check or update ended, in words to show.
    pub note: String,
    /// The notifications of the phone.
    #[serde(default)]
    pub watch: Watching,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    #[default]
    Idle,
    Checking,
    /// Percent of the download.
    Loading(u8),
    /// Android asks, or replaces the app.
    Installing,
}

impl AppState {
    /// What the button does, or what goes on.
    fn action(&self) -> String {
        match (self.step, &self.update) {
            (Step::Checking, _) => t!("Checking…", "Vérification…").into(),
            (Step::Loading(percent), _) => t!(
                format!("Downloading, {percent}%"),
                format!("Téléchargement, {percent} %")
            ),
            (Step::Installing, _) => t!("Installing…", "Installation…").into(),
            (Step::Idle, Some(version)) => t!(
                format!("Update to {version}"),
                format!("Passer à la {version}")
            ),
            (Step::Idle, None) => t!("Check now", "Vérifier").into(),
        }
    }
}

/// A switch that the shell keeps.
#[derive(Clone, Copy)]
pub(super) struct Kept {
    pub phone: Phone,
    pub initial: bool,
    pub field: fn(&mut AppState) -> &mut bool,
    pub message: fn(bool) -> ToShell<'static>,
}

impl Binding<bool> for Kept {
    const SHARED: bool = false;
    fn read(self, _: Ctx) -> bool {
        self.phone
            .app
            .get()
            .map_or(self.initial, |mut app| *(self.field)(&mut app))
    }
    fn default_value(self) -> bool {
        self.initial
    }
    fn write(self, _: Ctx, _: RwSignal<Status>, value: bool) {
        // Shown at once. The shell answers with what holds, also when the user refused.
        self.phone.app.update(|app| {
            if let Some(app) = app {
                *(self.field)(app) = value;
            }
        });
        self.phone.tell(&(self.message)(value));
    }
}

#[component]
pub fn AppRows(phone: Phone) -> impl IntoView {
    let state = move || phone.app.get().unwrap_or_default();
    let lock = Kept {
        phone,
        initial: false,
        field: |app| &mut app.lock,
        message: |on| ToShell::Lock { on },
    };
    let act = move |_| {
        let known = phone
            .app
            .with_untracked(|app| app.as_ref().is_some_and(|app| app.update.is_some()));
        phone.tell(if known {
            &ToShell::Update
        } else {
            &ToShell::Check
        });
    };
    let busy = Signal::derive(move || state().step != Step::Idle);
    view! {
        <Block title={t!("This phone", "Ce téléphone")}>
            <NoticeRows phone/>
            <SwitchRow entry=&index::APP_LOCK binding=lock/>
            <Row
                words=&index::APP_VERSION
                note=move || view! {
                    <span role="status">{move || {
                        let state = state();
                        if state.note.is_empty() {
                            state.version
                        } else {
                            format!("{}. {}", state.version, state.note)
                        }
                    }}</span>
                }
            >
                <Button size=Size::Sm disabled=busy on:click=act>{move || state().action()}</Button>
            </Row>
        </Block>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_says_what_goes_on() {
        let mut state = AppState::default();
        assert_eq!(state.action(), "Check now");
        state.update = Some("0.2.0".into());
        assert_eq!(state.action(), "Update to 0.2.0");
        state.step = Step::Loading(100);
        assert_eq!(state.action(), "Downloading, 100%");
    }

    #[test]
    fn the_state_is_what_the_shell_writes() {
        let read = |step: &str| {
            let json = format!(
                r#"{{"version":"0.1.0","lock":true,"update":null,"step":{step},"note":""}}"#
            );
            serde_json::from_str::<AppState>(&json).unwrap()
        };
        let idle = read(r#""idle""#);
        assert!(idle.lock && idle.update.is_none());
        assert_eq!(idle.step, Step::Idle);
        assert_eq!(read(r#"{"loading":40}"#).step, Step::Loading(40));
        assert_eq!(read(r#""installing""#).step, Step::Installing);
    }
}
