//! Settings: general.

use super::controls::{Block, ChoiceRow, Pref, Row, Server, SwitchRow, TextRow, choices};
use super::index;
use crate::app::use_app;
use crate::notify;
use crate::prefs::{Language, LocalLinks, ProjectOrder, TimeFormat};
use crate::sound::{self, Cue};
use crate::ui::{Button, Select, SelectOption, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::BrowserHostGet;
use rustycrew_proto::{BrowserHost, BrowserSettings};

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

    /// Why the choice cannot be used, if it cannot.
    pub fn problem(self) -> Option<&'static str> {
        match self {
            Self::Unsupported => Some(t!(
                "This browser has no notifications.",
                "Ce navigateur n’a pas de notifications."
            )),
            Self::Insecure => Some(t!(
                "Browsers only allow notifications on HTTPS and on localhost. Open RustyCrew through one of them.",
                "Les navigateurs n’autorisent les notifications qu’en HTTPS et sur localhost. Ouvrez RustyCrew de cette façon."
            )),
            Self::Denied => Some(t!(
                "Notifications are blocked for this site. Allow them in the browser's site settings, then come back.",
                "Les notifications sont bloquées pour ce site. Autorisez-les dans les réglages du site du navigateur, puis revenez."
            )),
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

/// Notifications, the sidebar, confirmations, display, and what agents and terminals use.
#[component]
pub fn General() -> impl IntoView {
    let shell = match untrack(|| use_app().shell.is_on_windows()) {
        true => "pwsh",
        false => "/bin/zsh",
    };
    view! {
        {crate::phone::get().map(|phone| view! { <crate::phone::settings::AppRows phone/> })}
        <Block title={t!("Notifications", "Notifications")}>
            // The app has its own, which do not need an open page.
            {crate::phone::get().is_none().then(|| view! {
                <ThreadNotifications/>
                <SwitchRow entry=&index::NOTIFY_WAITING binding=Pref::new(|p| p.notify_only_waiting, |p, v| p.notify_only_waiting = v)/>
            })}
            <SwitchRow entry=&index::NOTIFY_IN_APP binding=Pref::new(|p| p.notify_in_app, |p, v| p.notify_in_app = v)/>
            <SwitchRow entry=&index::NOTIFY_SOUND binding=Pref::new(|p| p.notify_sound, |p, v| p.notify_sound = v)/>
            <Row words=&index::NOTIFY_SOUND_TRY>
                <Button size=Size::Sm on:click=|_| sound::play(Cue::Done)>{common::FINISHED.get()}</Button>
                <Button size=Size::Sm on:click=|_| sound::play(Cue::NeedsYou)>{t!("Needs you", "Action requise")}</Button>
            </Row>
        </Block>
        <Block title={t!("Sidebar", "Barre latérale")}>
            <ChoiceRow
                entry=&index::PROJECT_ORDER
                binding=Pref::new(|p| p.project_order, |p, v| p.project_order = v)
                options=choices(ProjectOrder::ALL, ProjectOrder::label)
            />
            <SwitchRow entry=&index::WORKING_SHELF binding=Pref::new(|p| p.working_shelf, |p, v| p.working_shelf = v)/>
        </Block>
        <Block title={t!("Confirmations", "Confirmations")}>
            <SwitchRow entry=&index::CONFIRM_UNPIN binding=Pref::new(|p| p.confirm_unpin, |p, v| p.confirm_unpin = v)/>
            <SwitchRow entry=&index::CONFIRM_ARCHIVE binding=Pref::new(|p| p.confirm_archive, |p, v| p.confirm_archive = v)/>
            <SwitchRow entry=&index::CONFIRM_DELETE binding=Pref::new(|p| p.confirm_delete, |p, v| p.confirm_delete = v)/>
            <SwitchRow entry=&index::CONFIRM_TERMINAL binding=Pref::new(|p| p.confirm_terminal_close, |p, v| p.confirm_terminal_close = v)/>
        </Block>
        <Block title={t!("Display", "Affichage")}>
            <ChoiceRow
                entry=&index::LANGUAGE
                binding=Pref::new(|p| p.language, |p, v| p.language = v)
                options=choices(Language::ALL, Language::label)
            />
            <SwitchRow entry=&index::USAGE_USED binding=Pref::new(|p| p.usage_show_used, |p, v| p.usage_show_used = v)/>
            <ChoiceRow
                entry=&index::TIME_FORMAT
                binding=Pref::new(|p| p.time_format, |p, v| p.time_format = v)
                options=choices(TimeFormat::ALL, TimeFormat::label)
            />
        </Block>
        <super::dictation::Dictation/>
        <Block title={common::BROWSER.get()}>
            <SwitchRow entry=&index::BROWSER_AGENTS binding=Server::new(|s| s.browser.agents, |s, v| s.browser.agents = v)/>
            <ChoiceRow
                entry=&index::BROWSER_LINKS
                binding=Pref::new(|p| p.local_links, |p, v| p.local_links = v)
                options=choices(LocalLinks::ALL, LocalLinks::label)
            />
            <ChoiceRow
                entry=&index::BROWSER_SEARCH
                binding=Server::new(|s| search_of(&s.browser), |s, v| set_search(&mut s.browser, v))
                options=searches()
            />
            <BrowserProgram/>
        </Block>
        <Block title={t!("Agents and terminals", "Agents et terminaux")}>
            <crate::host::KeepAwakeRow/>
            <SwitchRow entry=&index::AGENT_TOOLS binding=Server::new(|s| s.agent_tools, |s, v| s.agent_tools = v)/>
            <TextRow
                words=&index::SHELL
                binding=Server::new(|s| s.shell.clone(), |s, v| s.shell = v)
                mono=true placeholder=shell
            />
        </Block>
        <Block title={t!("Import", "Importation")}>
            <crate::t3_import::ImportRow/>
        </Block>
    }
}

/// Which of the known searches is chosen.
fn search_of(browser: &BrowserSettings) -> usize {
    BrowserSettings::SEARCHES
        .iter()
        .position(|(_, address)| *address == browser.search)
        .unwrap_or(0)
}

fn set_search(browser: &mut BrowserSettings, choice: usize) {
    if let Some((_, address)) = BrowserSettings::SEARCHES.get(choice) {
        browser.search = (*address).to_owned();
    }
}

fn searches() -> Vec<(usize, &'static str)> {
    let known = BrowserSettings::SEARCHES.iter().enumerate();
    known.map(|(at, (name, _))| (at, *name)).collect()
}

/// The program to show pages with, and which one that is now.
#[component]
fn BrowserProgram() -> impl IntoView {
    let app = use_app();
    let path = Memo::new(move |_| app.shell.settings.with(|s| s.browser.path.clone()));
    let host = RwSignal::new(None::<BrowserHost>);
    Effect::new(move || {
        path.track();
        if !app.shell.full_access() {
            return;
        }
        app.net.call_then(BrowserHostGet {}, move |reply| {
            let _ = host.try_set(reply.ok());
        });
    });
    let state = move || {
        let host = host.get()?;
        host.problem.or_else(|| {
            Some(tf!(
                "Uses {} at {}",
                "Utilise {} à {}",
                host.name?,
                host.path?
            ))
        })
    };
    view! {
        <TextRow
            words=&index::BROWSER_PATH
            binding=Server::new(|s| s.browser.path.clone(), |s, v| s.browser.path = v)
            mono=true placeholder="/usr/bin/chromium"
        />
        {move || state().map(|text| view! { <p class="srow-plain" role="status">{text}</p> })}
    }
}

/// The choice for system notifications, which also needs the browser's permission.
#[component]
fn ThreadNotifications() -> impl IntoView {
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
        <Row
            words=&index::NOTIFICATIONS
            changed=wanted
            on_reset=move |()| app.prefs.update(|p| p.notifications = false)
            note=move || permission.get().problem().map(|text| view! { <span role="status">{text}</span> })
        >
            <Select
                options=vec![SelectOption::new("off", t!("Off", "Désactivées")), SelectOption::new("on", t!("Notifications", "Notifications"))]
                value=Signal::derive(move || if on.get() { "on" } else { "off" }.to_owned())
                on_change=move |choice: String| set(choice == "on")
                label=index::NOTIFICATIONS.title.get() size=Size::Sm disabled=blocked
            />
        </Row>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_is_kept_as_its_address() {
        let mut browser = BrowserSettings::default();
        for (at, (_, address)) in BrowserSettings::SEARCHES.iter().enumerate() {
            set_search(&mut browser, at);
            assert_eq!(browser.search, *address);
            assert_eq!(search_of(&browser), at);
        }
        set_search(&mut browser, 99);
        assert_eq!(search_of(&browser), searches().len() - 1);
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
