//! Settings: general.

use super::config::ConfigPicker;
use super::controls::{Group, Setting, SettingField, SwitchSetting, locked};
use super::projects::Projects;
use super::save::{Status, use_saver};
use crate::app::use_app;
use crate::notify;
use crate::prefs::SendKey;
use crate::ui::{Segmented, Switch};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::Delivery;
use rustycrew_proto::{RunConfig, Settings, WorkspaceKind};

/// Beyond ten years the number is a typo.
const MAX_SETTLE_DAYS: u32 = 3650;

/// Days of idleness before a thread is settled. 0 turns it off.
fn parse_days(text: &str) -> Result<u32, String> {
    let wrong =
        || format!("Enter a whole number of days from 0 to {MAX_SETTLE_DAYS}. 0 turns it off.");
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(wrong());
    }
    text.parse::<u32>()
        .ok()
        .filter(|days| *days <= MAX_SETTLE_DAYS)
        .ok_or_else(wrong)
}

fn set_days(text: &str, settings: &mut Settings) -> Result<(), String> {
    settings.settle_after_days = parse_days(text)?;
    Ok(())
}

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

/// Defaults of new threads, sending and follow-ups, notifications, settling, agent tools, shell.
#[component]
pub fn General() -> impl IntoView {
    let app = use_app();
    view! {
        <NewThreads/>
        <Sending/>
        <Notifications/>
        <Group title="Housekeeping">
            <SettingField
                label="Settle idle threads after (days)"
                hint="A settled thread leaves the list of active threads and comes back with its next message. 0 turns it off."
                read=|settings: &Settings| settings.settle_after_days.to_string()
                write=set_days
                mono=true
            />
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
        <Group title="Projects">
            <Projects/>
        </Group>
    }
}

#[component]
fn NewThreads() -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let locked = locked();
    let config_status = RwSignal::new(Status::Idle);
    let workspace_status = RwSignal::new(Status::Idle);
    let config = Signal::derive(move || app.shell.settings.with(|s| s.default_config.clone()));
    let workspace = Signal::derive(move || app.shell.settings.with(|s| s.default_workspace));
    view! {
        <Group title="New threads">
            <Setting label="Agent, model and permissions" status=config_status
                hint="Used when you start a thread. You can change them for each thread.">
                <ConfigPicker
                    value=config disabled=locked
                    on_change=move |next: RunConfig| {
                        saver.apply(config_status, move |settings| settings.default_config = next);
                    }
                />
            </Setting>
            <Setting label="Where threads work" status=workspace_status
                hint="A worktree gives the thread its own branch and folder, so threads do not step on each other.">
                <Segmented
                    label="Where threads work"
                    options=vec![(WorkspaceKind::Local, "Project folder"), (WorkspaceKind::Worktree, "Worktree")]
                    value=workspace disabled=locked
                    on_change=move |kind| {
                        saver.apply(workspace_status, move |settings| settings.default_workspace = kind);
                    }
                />
            </Setting>
        </Group>
    }
}

#[component]
fn Sending() -> impl IntoView {
    let app = use_app();
    let mod_enter = if app.commands.is_mac() {
        "Cmd+Enter"
    } else {
        "Ctrl+Enter"
    };
    let send_key = setting_status();
    let follow_up = setting_status();
    view! {
        <Group title="Sending messages">
            <Setting label="Send with" status=send_key hint="This device only.">
                <Segmented
                    label="Send with"
                    options=vec![(SendKey::Enter, "Enter"), (SendKey::ModEnter, mod_enter)]
                    value=app.prefs.memo(|p| p.send_key)
                    on_change=move |key| app.prefs.update(|p| p.send_key = key)
                />
            </Setting>
            <Setting
                label="Sending while the agent works" status=follow_up
                hint="What the send key does during a turn. Holding Alt does the other one. This device only."
            >
                <Segmented
                    label="Sending while the agent works"
                    options=vec![(Delivery::Queue, "Queue it"), (Delivery::Steer, "Send it now")]
                    value=app.prefs.memo(|p| p.follow_up)
                    on_change=move |delivery| app.prefs.update(|p| p.follow_up = delivery)
                />
            </Setting>
        </Group>
    }
}

/// A status for a setting that is stored on this device and so cannot fail.
fn setting_status() -> RwSignal<Status> {
    RwSignal::new(Status::Idle)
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
    fn days_are_whole_numbers_within_range() {
        for (text, expected) in [
            ("7", Some(7)),
            (" 14 ", Some(14)),
            ("0", Some(0)),
            ("007", Some(7)),
            ("3650", Some(3650)),
            ("3651", None),
            ("", None),
            ("  ", None),
            ("-1", None),
            ("+1", None),
            ("1.5", None),
            ("1e3", None),
            ("seven", None),
            ("99999999999999999999", None),
            ("\u{0663}", None),
        ] {
            assert_eq!(parse_days(text).ok(), expected, "{text:?}");
        }
    }

    #[test]
    fn a_wrong_number_names_the_range() {
        let error = parse_days("x").unwrap_err();
        assert!(error.contains("0 to 3650"), "{error}");
    }

    #[test]
    fn saving_days_changes_only_that_field() {
        let mut settings = Settings::default();
        let before = settings.clone();
        assert!(set_days("x", &mut settings).is_err());
        assert_eq!(settings, before);
        set_days("30", &mut settings).unwrap();
        assert_eq!(settings.settle_after_days, 30);
        settings.settle_after_days = before.settle_after_days;
        assert_eq!(settings, before);
    }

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
