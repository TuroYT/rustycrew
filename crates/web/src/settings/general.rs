//! Settings: general.

use super::controls::{Group, SettingField, SwitchSetting};
use crate::app::use_app;
use crate::notify;
use crate::ui::Switch;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::Settings;

/// What the browser lets this page do about notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Unsupported,
    /// Browsers only offer notifications on HTTPS and on localhost.
    Insecure,
    Ask,
    Granted,
    Denied,
}

impl Permission {
    /// `state` is the browser's `Notification.permission`.
    pub fn from_browser(supported: bool, secure: bool, state: &str) -> Self {
        match (supported, secure, state) {
            (false, _, _) => Self::Unsupported,
            (_, false, _) => Self::Insecure,
            (_, _, "granted") => Self::Granted,
            (_, _, "denied") => Self::Denied,
            _ => Self::Ask,
        }
    }

    /// Why the switch cannot be used, if it cannot.
    pub fn problem(self) -> Option<&'static str> {
        match self {
            Self::Unsupported => Some("This browser has no notifications."),
            Self::Insecure => Some(
                "Browsers only allow notifications on HTTPS and on localhost. Open RustyCrew through one of them.",
            ),
            Self::Denied => Some(
                "Notifications are blocked for this site. Allow them in the browser's site settings, then come back.",
            ),
            Self::Ask | Self::Granted => None,
        }
    }
}

fn permission_now() -> Permission {
    let window = window();
    let has = |name: &str| js_sys::Reflect::has(&window, &name.into()).unwrap_or(false);
    let secure = js_sys::Reflect::get(&window, &"isSecureContext".into())
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let supported = has("Notification");
    let state = if supported {
        match web_sys::Notification::permission() {
            web_sys::NotificationPermission::Granted => "granted",
            web_sys::NotificationPermission::Denied => "denied",
            _ => "default",
        }
    } else {
        ""
    };
    Permission::from_browser(supported, secure, state)
}

/// Notifications, what agents may use, and the shell of the terminals.
#[component]
pub fn General() -> impl IntoView {
    let app = use_app();
    view! {
        <Notifications/>
        <Group title="Agents and terminals">
            <SwitchSetting
                label="Give agents the RustyCrew tools"
                hint="Lets an agent list threads, hand work to another thread and schedule prompts."
                checked=Signal::derive(move || app.shell.settings.with(|s| s.agent_tools))
                change=|settings: &mut Settings, on| settings.agent_tools = on
            />
            <SettingField
                label="Shell for terminals"
                hint="A path or a command name. Empty uses your login shell."
                read=|settings: &Settings| settings.shell.clone()
                write=|text: &str, settings: &mut Settings| {
                    settings.shell = text.trim().to_owned();
                    Ok(())
                }
                mono=true placeholder="/bin/zsh"
            />
        </Group>
    }
}

#[component]
fn Notifications() -> impl IntoView {
    let app = use_app();
    let permission = RwSignal::new(permission_now());
    // The user may change the browser's setting while this page is open.
    crate::clock::document_visible(move || permission.set(permission_now()));
    let wanted = app.prefs.memo(|p| p.notifications);
    let on = Signal::derive(move || wanted.get() && permission.get() == Permission::Granted);
    let blocked = Signal::derive(move || permission.get().problem().is_some());
    let set = move |enable: bool| {
        if !enable {
            return app.prefs.update(|p| p.notifications = false);
        }
        spawn_local(async move {
            let granted = notify::ask_permission().await;
            let _ = permission.try_set(permission_now());
            if granted {
                app.prefs.update(|p| p.notifications = true);
            }
        });
    };
    view! {
        <Group title="Notifications">
            <Switch
                label="Notify me when the page is hidden"
                hint="A notification says which thread wants an approval or an answer, failed, or finished. This device only."
                checked=on on_change=set disabled=blocked
            />
            {move || permission.get().problem().map(|text| view! { <p class="note" role="status">{text}</p> })}
        </Group>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_follows_the_browser() {
        use Permission::*;
        for (supported, secure, state, expected) in [
            (false, true, "", Unsupported),
            (false, false, "granted", Unsupported),
            (true, false, "granted", Insecure),
            (true, true, "default", Ask),
            (true, true, "granted", Granted),
            (true, true, "denied", Denied),
            (true, true, "something new", Ask),
        ] {
            assert_eq!(Permission::from_browser(supported, secure, state), expected);
        }
        assert!(Granted.problem().is_none() && Ask.problem().is_none());
        assert!(Denied.problem().is_some() && Insecure.problem().is_some());
    }
}
