//! The machine of the server: kept awake while agents work, and whether a newer RustyCrew
//! is out.

use crate::app::use_app;
use crate::settings::controls::{Row, Server, SwitchRow, Words};
use crate::settings::index;
use crate::ui::{Button, Size, Toast};
use leptos::leptos_dom::helpers::set_interval_with_handle;
use leptos::prelude::*;
use rustycrew_i18n::{t, tf};
use rustycrew_proto::rpc::{AwakeGet, UpdateCheck, UpdateGet};
use rustycrew_proto::{Awake, AwakeProblem, UpdateStatus};
use std::time::Duration;

/// How often the row asks again while it is on screen.
const AWAKE_EVERY: Duration = Duration::from_secs(5);
/// The server itself looks once a day.
const NOTICE_EVERY: Duration = Duration::from_secs(10 * 60);

/// What the row says besides its switch. Nothing while there is nothing to tell.
fn awake_line(enabled: bool, awake: Awake) -> Option<&'static str> {
    if !enabled {
        return None;
    }
    match awake.problem {
        Some(AwakeProblem::Missing) => Some(t!(
            "This machine has no program to stay awake (systemd-inhibit on Linux). It may fall asleep while agents work.",
            "Cette machine n’a pas de programme pour rester éveillée (systemd-inhibit sous Linux). Elle peut s’endormir pendant que les agents travaillent."
        )),
        Some(_) => Some(t!(
            "The system refused to stay awake, so the machine may fall asleep while agents work. The log of the server says why.",
            "Le système a refusé de rester éveillé : la machine peut s’endormir pendant que les agents travaillent. Le journal du serveur dit pourquoi."
        )),
        None if awake.held => Some(t!(
            "The machine is kept awake right now.",
            "La machine est maintenue éveillée en ce moment."
        )),
        None => None,
    }
}

/// Calls `ask` now and then again and again, for as long as the view that asks is shown.
fn repeat(every: Duration, ask: impl Fn() + Copy + 'static) {
    ask();
    if let Ok(timer) = set_interval_with_handle(ask, every) {
        on_cleanup(move || timer.clear());
    }
}

/// The switch, and how it goes.
#[component]
pub fn KeepAwakeRow() -> impl IntoView {
    let app = use_app();
    let awake = RwSignal::new(Awake::default());
    repeat(AWAKE_EVERY, move || {
        app.net.call_then(AwakeGet {}, move |reply| {
            // An older server does not know the call.
            if let Ok(found) = reply {
                let _ = awake.try_set(found);
            }
        });
    });
    let line = move || {
        let enabled = app.shell.settings.with(|s| s.keep_awake);
        awake_line(enabled, awake.get())
    };
    view! {
        <SwitchRow entry=&index::KEEP_AWAKE binding=Server::new(|s| s.keep_awake, |s, v| s.keep_awake = v)/>
        {move || line().map(|text| view! { <p class="srow-plain" role="status">{text}</p> })}
    }
}

/// The title of a newer release.
fn newer_title(version: &str) -> String {
    tf!(
        "RustyCrew {version} is available",
        "RustyCrew {version} est disponible"
    )
}

fn open(url: &str) {
    let _ = window().open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer");
}

/// The switch, what the last look found, and a button to look now.
#[component]
pub fn UpdateRows() -> impl IntoView {
    let app = use_app();
    let status = RwSignal::new(None::<UpdateStatus>);
    let busy = RwSignal::new(false);
    let failed = RwSignal::new(None::<String>);
    let enabled = Memo::new(move |_| app.shell.settings.with(|s| s.check_updates));
    // What is shown follows the switch.
    Effect::new(move || {
        enabled.track();
        app.net.call_then(UpdateGet {}, move |reply| {
            let _ = status.try_set(reply.ok());
        });
    });
    let check = move |_| {
        busy.set(true);
        failed.set(None);
        app.net.call_then(UpdateCheck {}, move |reply| {
            let _ = busy.try_set(false);
            match reply {
                Ok(found) => {
                    let _ = status.try_set(Some(found));
                }
                Err(error) => {
                    let _ = failed.try_set(Some(error.message));
                }
            }
        });
    };
    let line = move || {
        if let Some(why) = failed.get() {
            return Some(why);
        }
        let status = status.get()?;
        if let Some(newer) = status.newer {
            return Some(newer_title(&newer.version));
        }
        status.checked_at?;
        enabled
            .get()
            .then(|| t!("RustyCrew is up to date.", "RustyCrew est à jour.").to_owned())
    };
    let newer = move || status.get().and_then(|status| status.newer);
    let words = Words::Text {
        title: Signal::stored(t!("Latest release", "Dernière version").to_owned()),
        hint: Signal::derive(move || line().unwrap_or_default()),
    };
    view! {
        <SwitchRow entry=&index::CHECK_UPDATES binding=Server::new(|s| s.check_updates, |s, v| s.check_updates = v)/>
        <Row words=words>
            <Show when=move || app.shell.full_access()>
                <Button size=Size::Sm disabled=busy on:click=check>
                    {move || match busy.get() {
                        true => t!("Checking…", "Vérification…"),
                        false => t!("Check now", "Vérifier maintenant"),
                    }}
                </Button>
            </Show>
            {move || newer().map(|newer| view! {
                <Button size=Size::Sm on:click=move |_| open(&newer.url)>
                    {t!("See the release", "Voir la version")}
                </Button>
            })}
        </Row>
    }
}

/// Tells once about each newer release, wherever the user is.
#[component]
pub fn UpdateNotice() -> impl IntoView {
    let app = use_app();
    repeat(NOTICE_EVERY, move || {
        app.net.call_then(UpdateGet {}, move |reply| {
            let Some(newer) = reply.ok().and_then(|status| status.newer) else {
                return;
            };
            if app.prefs.with_untracked(|p| p.update_seen == newer.version) {
                return;
            }
            let version = newer.version.clone();
            app.prefs.update(|p| p.update_seen = version);
            let url = newer.url;
            app.ui.toasts.show(
                Toast::info(newer_title(&newer.version))
                    .action(t!("See", "Voir"), move || open(&url))
                    .stay(),
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_says_only_what_there_is_to_say() {
        let held = Awake {
            held: true,
            problem: None,
        };
        let refused = Awake {
            held: false,
            problem: Some(AwakeProblem::Refused),
        };
        let missing = Awake {
            held: false,
            problem: Some(AwakeProblem::Missing),
        };
        assert_eq!(awake_line(true, Awake::default()), None);
        assert!(awake_line(true, held).is_some());
        assert_ne!(awake_line(true, refused), awake_line(true, missing));
        assert_eq!(awake_line(false, refused), None);
    }
}
