//! Settings: devices.

use super::controls::Group;
use crate::app::use_app;
use crate::clock::{self, Ago, full_date};
use crate::ui::{
    Badge, BadgeKind, Button, Choice, Icon, Kind, Question, Select, SelectOption, Switch, copy,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::{DeviceRevoke, DevicesList, PairingCreate, ServerAddresses};
use rustycrew_proto::{Access, Device, DeviceId, Millis, Pairing};
use std::time::Duration;

/// Margin around the code that scanners need, in modules.
const QUIET_ZONE: usize = 4;

/// The black modules of a QR matrix as one SVG path made of horizontal runs, and the
/// side of the matrix. Rows may be shorter than the widest one; missing modules are light.
pub fn qr_path(matrix: &[Vec<bool>]) -> (String, usize) {
    let side = matrix
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .max(matrix.len());
    let mut path = String::new();
    for (y, row) in matrix.iter().enumerate() {
        let mut x = 0;
        while x < row.len() {
            if !row[x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < row.len() && row[x] {
                x += 1;
            }
            path.push_str(&format!("M{start} {y}h{}v1h-{}z", x - start, x - start));
        }
    }
    (path, side)
}

/// `14:52` until the code stops working. `None` once it has.
pub fn countdown(now: Millis, expires_at: Millis) -> Option<String> {
    let left = expires_at.checked_sub(now).filter(|left| *left > 0)?;
    let seconds = left / 1000 + i64::from(left % 1000 != 0);
    Some(format!("{}:{:02}", seconds / 60, seconds % 60))
}

/// A phone cannot reach the server through its own loopback address.
fn is_local_only(address: &str) -> bool {
    let host = address
        .split_once("://")
        .map_or(address, |(_, rest)| rest)
        .split('/')
        .next()
        .unwrap_or_default();
    let host = host
        .rsplit_once(':')
        .filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit()))
        .map_or(host, |(h, _)| h);
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
}

/// Offered addresses: the ones the server lists, and the one this page was opened on.
fn address_choices(listed: Vec<String>, page: &str) -> Vec<String> {
    let mut all = Vec::with_capacity(listed.len() + 1);
    for address in listed
        .into_iter()
        .chain((!page.is_empty()).then(|| page.to_owned()))
    {
        if !all.contains(&address) {
            all.push(address);
        }
    }
    all
}

/// The first address a phone could use, else the first.
fn default_address(addresses: &[String]) -> Option<&String> {
    addresses
        .iter()
        .find(|a| !is_local_only(a))
        .or_else(|| addresses.first())
}

#[derive(Clone, Debug)]
enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

/// Paired devices and new pairing links. Data: `DevicesList`, `PairingCreate`, `ServerAddresses`.
#[component]
pub fn Devices() -> impl IntoView {
    let app = use_app();
    if !app.shell.full_access() {
        return view! {
            <p class="settings-empty">
                "A read-only device cannot list or pair devices. Use a device with full access."
            </p>
        }
        .into_any();
    }
    let devices = RwSignal::new(Load::<Vec<Device>>::Loading);
    // Only the newest request may fill the list: an older one may answer late.
    let latest = StoredValue::new(0u32);
    let load = move || {
        let ticket = latest.get_value() + 1;
        latest.set_value(ticket);
        let reply = app.net.call(DevicesList {});
        spawn_local(async move {
            let result = match reply.await {
                Ok(list) => Load::Ready(list),
                Err(error) => Load::Failed(error.message),
            };
            if latest.try_get_value() == Some(ticket) {
                let _ = devices.try_set(result);
            }
        });
    };
    load();
    let revoke = move |device: Device| {
        let text = if device.current {
            "This is the device you are using. It is signed out at once and needs a new pairing link to come back."
        } else {
            "It is signed out at once and needs a new pairing link to come back."
        };
        let id: DeviceId = device.id.clone();
        app.ui.ask(
            Question::new(format!("Revoke {}?", device.name), text),
            vec![Choice::danger("Revoke device", move || {
                let reply = app.net.call(DeviceRevoke { id: id.clone() });
                spawn_local(async move {
                    match reply.await {
                        Ok(()) => app.ui.toasts.info("Device revoked"),
                        Err(error) => app.ui.toasts.error(error.message),
                    }
                    load();
                });
            })],
        );
    };
    view! {
        <Group title="Paired devices">
            <div class="setting-actions">
                <Button icon=Icon::RefreshCw on:click=move |_| load()>"Refresh"</Button>
            </div>
            {move || match devices.get() {
                Load::Loading => view! { <p class="settings-empty" role="status">"Loading devices"</p> }.into_any(),
                Load::Failed(message) => view! {
                    <p class="form-error" role="alert">{message}</p>
                    <Button on:click=move |_| load()>"Try again"</Button>
                }.into_any(),
                Load::Ready(list) if list.is_empty() => {
                    view! { <p class="settings-empty">"No device is paired."</p> }.into_any()
                }
                Load::Ready(list) => view! {
                    <ul class="device-list">
                        {list.into_iter().map(|device| view! { <DeviceRow device revoke/> }).collect_view()}
                    </ul>
                }.into_any(),
            }}
        </Group>
        <Group title="Pair a phone or another computer">
            <Pair on_paired=load/>
        </Group>
    }
    .into_any()
}

#[component]
fn DeviceRow(device: Device, revoke: impl Fn(Device) + Copy + 'static) -> impl IntoView {
    let seen = device.last_seen_at;
    let app = use_app();
    let current = device.current;
    let access = match device.access {
        Access::Full => "Full access",
        Access::ReadOnly => "Read-only",
    };
    let name = device.name.clone();
    view! {
        <li class="device-row">
            <div>
                <p class="device-name" dir="auto">
                    {name.clone()}
                    {current.then(|| view! { " " <Badge kind=BadgeKind::Outline small=true>"This device"</Badge> })}
                </p>
                <p class="note">
                    {access} " · paired " {move || full_date(device.created_at, app.prefs.with(|p| p.time_format))} " · seen " <Ago at=seen/>
                </p>
            </div>
            <Button kind=Kind::DestructiveOutline attr:aria-label=format!("Revoke {name}") on:click=move |_| revoke(device.clone())>
                "Revoke"
            </Button>
        </li>
    }
}

#[component]
fn Pair(#[prop(into)] on_paired: Callback<()>) -> impl IntoView {
    let app = use_app();
    let addresses = RwSignal::new(Load::<Vec<String>>::Loading);
    let address = RwSignal::new(String::new());
    let read_only = RwSignal::new(false);
    let creating = RwSignal::new(false);
    let pairing = RwSignal::new(None::<Pairing>);
    let problem = RwSignal::new(None::<String>);
    let reply = app.net.call(ServerAddresses {});
    spawn_local(async move {
        let page = window().location().origin().unwrap_or_default();
        match reply.await {
            Ok(listed) => {
                let all = address_choices(listed, &page);
                if let Some(first) = default_address(&all) {
                    let _ = address.try_set(first.clone());
                }
                let _ = addresses.try_set(Load::Ready(all));
            }
            Err(error) => {
                let _ = addresses.try_set(Load::Failed(error.message));
            }
        }
    });
    let create = move |_| {
        creating.set(true);
        problem.set(None);
        let access = if read_only.get_untracked() {
            Access::ReadOnly
        } else {
            Access::Full
        };
        let reply = app.net.call(PairingCreate {
            origin: address.get_untracked(),
            access,
        });
        spawn_local(async move {
            match reply.await {
                Ok(made) => {
                    let _ = pairing.try_set(Some(made));
                    on_paired.run(());
                }
                Err(error) => {
                    let _ = problem.try_set(Some(error.message));
                }
            }
            let _ = creating.try_set(false);
        });
    };
    view! {
        {move || match addresses.get() {
            Load::Loading => view! { <p class="settings-empty" role="status">"Looking for addresses"</p> }.into_any(),
            Load::Failed(message) => view! { <p class="form-error" role="alert">{message}</p> }.into_any(),
            Load::Ready(list) => {
                let options: Vec<SelectOption> = list
                    .iter()
                    .map(|a| {
                        let mut option = SelectOption::new(a.clone(), a.clone());
                        if is_local_only(a) {
                            option.hint = "Only this computer can use it".into();
                        }
                        option
                    })
                    .collect();
                view! {
                    <div class="field">
                        <span class="setting-label">"Address the new device will open"</span>
                        <Select options=options value=address on_change=move |a: String| address.set(a) label="Address"/>
                        {move || is_local_only(&address.get()).then(|| view! {
                            <p class="note">
                                "A phone cannot reach this address. Start RustyCrew on a network address, or use the address of a tunnel."
                            </p>
                        })}
                    </div>
                    <Switch
                        label="Read-only" checked=read_only on_change=move |on| read_only.set(on)
                        hint="The device can follow every thread but cannot change anything or open a terminal."
                    />
                    <div class="setting-actions">
                        <Button
                            kind=Kind::Primary busy=creating on:click=create
                            disabled=Signal::derive(move || address.with(String::is_empty))
                        >
                            "Create pairing link"
                        </Button>
                    </div>
                }.into_any()
            }
        }}
        {move || problem.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
        {move || pairing.get().map(|made| view! { <PairingCard made/> })}
    }
}

/// The link, its QR code and how long they work. The code itself is never shown apart.
#[component]
fn PairingCard(made: Pairing) -> impl IntoView {
    let app = use_app();
    let now = RwSignal::new(clock::now());
    Effect::new(move |_| {
        if let Ok(timer) =
            set_interval_with_handle(move || now.set(clock::now()), Duration::from_secs(1))
        {
            on_cleanup(move || timer.clear());
        }
    });
    let expires = made.expires_at;
    let left = Memo::new(move |_| countdown(now.get(), expires));
    let (path, side) = qr_path(&made.qr);
    let span = side + 2 * QUIET_ZONE;
    let view_box = format!("-{QUIET_ZONE} -{QUIET_ZONE} {span} {span}");
    let url = made.url;
    let to_copy = url.clone();
    view! {
        <div class="pairing" class:pairing-expired=move || left.get().is_none()>
            {(side > 0).then(|| view! {
                <div class="qr">
                    <svg viewBox=view_box role="img" aria-label="QR code of the pairing link" shape-rendering="crispEdges">
                        <path d=path/>
                    </svg>
                </div>
            })}
            <div class="pairing-text">
                <p role="status" aria-live="off">
                    {move || match left.get() {
                        Some(text) => format!("Works once, for {text} more."),
                        None => "This link expired. Create a new one.".to_owned(),
                    }}
                </p>
                <p class="note">"Scan the code with the camera of the other device, or open the link there."</p>
                <p class="mono pairing-url">{url}</p>
                <Button
                    icon=Icon::Copy
                    disabled=Signal::derive(move || left.get().is_none())
                    on:click=move |_| copy(app, to_copy.clone(), "Link")
                >
                    "Copy link"
                </Button>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_matrix_becomes_runs_of_black_modules() {
        let matrix = vec![
            vec![true, true, false, true],
            vec![false, false, false, false],
            vec![true, false, true, true],
        ];
        let (path, side) = qr_path(&matrix);
        assert_eq!(side, 4);
        assert_eq!(path, "M0 0h2v1h-2zM3 0h1v1h-1zM0 2h1v1h-1zM2 2h2v1h-2z");
    }

    #[test]
    fn odd_matrices_do_not_panic() {
        assert_eq!(qr_path(&[]), (String::new(), 0));
        assert_eq!(qr_path(&[vec![]]), (String::new(), 1));
        assert_eq!(qr_path(&[vec![true]]), ("M0 0h1v1h-1z".to_owned(), 1));
        let ragged = vec![vec![true, true, true], vec![true]];
        let (path, side) = qr_path(&ragged);
        assert_eq!((path.as_str(), side), ("M0 0h3v1h-3zM0 1h1v1h-1z", 3));
        let all = vec![vec![true; 3]; 3];
        assert_eq!(qr_path(&all).0.matches('M').count(), 3);
    }

    #[test]
    fn the_countdown_rounds_up_and_ends_exactly() {
        assert_eq!(countdown(0, 15 * 60_000).as_deref(), Some("15:00"));
        assert_eq!(countdown(0, 14 * 60_000 + 1).as_deref(), Some("14:01"));
        assert_eq!(countdown(0, 1).as_deref(), Some("0:01"));
        assert_eq!(countdown(0, 59_000).as_deref(), Some("0:59"));
        assert_eq!(countdown(0, 0), None);
        assert_eq!(countdown(5, 0), None);
        // A nonsense clock must not panic.
        assert_eq!(countdown(i64::MIN, i64::MAX), None);
    }

    #[test]
    fn loopback_addresses_are_for_this_computer_only() {
        for local in [
            "http://127.0.0.1:4577",
            "http://localhost:4577",
            "http://[::1]:4577/",
            "127.0.0.2",
            "http://0.0.0.0:80",
        ] {
            assert!(is_local_only(local), "{local}");
        }
        for remote in [
            "http://192.168.1.4:4577",
            "https://crew.example.com",
            "http://10.0.0.2",
            "http://127.example.com",
            "http://localhost.example.com",
        ] {
            assert!(!is_local_only(remote), "{remote}");
        }
    }

    #[test]
    fn the_default_address_is_one_a_phone_can_use() {
        let list = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let both = list(&["http://127.0.0.1:4577", "http://192.168.1.4:4577"]);
        assert_eq!(default_address(&both).unwrap(), "http://192.168.1.4:4577");
        let local = list(&["http://127.0.0.1:4577"]);
        assert_eq!(default_address(&local).unwrap(), "http://127.0.0.1:4577");
        assert!(default_address(&[]).is_none());
    }

    #[test]
    fn the_page_address_is_offered_once() {
        let listed = vec!["http://a".to_owned()];
        assert_eq!(address_choices(listed.clone(), "http://a"), listed);
        assert_eq!(
            address_choices(listed.clone(), "http://b"),
            ["http://a", "http://b"]
        );
        assert_eq!(address_choices(listed, ""), ["http://a"]);
        assert!(address_choices(vec![], "").is_empty());
    }
}
