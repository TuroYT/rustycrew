//! Settings: devices.

use super::controls::{Block, Row, Words};
use crate::app::use_app;
use crate::clock::{self, AgoLong, full_date};
use crate::remote;
use crate::ui::{
    Badge, BadgeKind, Button, Choice, Glyph, Icon, Kind, Question, Segmented, Select, SelectOption,
    Size, copy,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{one, t};
use rustycrew_proto::rpc::{
    ConnectStatusGet, DeviceRevoke, DevicesList, DevicesStatus, PairingCreate, ServerAddresses,
};
use rustycrew_proto::{
    Access, BrowserRule, ClientKind, ConnectState, ConnectStatus, Device, DeviceId, DeviceKind,
    DeviceStatus, Millis, Pairing, approved_by, is_local_only,
};
use std::time::Duration;
use wasm_bindgen::JsCast;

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

/// The Connect server, when it lists this machine and browsers may come through it.
fn through_connect(status: ConnectStatus) -> Option<String> {
    let link = status.link?;
    (status.browsers != BrowserRule::Off && link.state != ConnectState::Removed).then_some(link.url)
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

/// What the server says about each device apart from its pairing: its kind, and whether it
/// is connected now.
type Statuses = std::collections::BTreeMap<DeviceId, DeviceStatus>;

fn kind_label(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Desktop => t!("Desktop", "Ordinateur"),
        DeviceKind::Tablet => t!("Tablet", "Tablette"),
        DeviceKind::Mobile => t!("Mobile", "Mobile"),
    }
}

fn access_label(access: Access) -> &'static str {
    match access {
        Access::Full => t!("Full access", "Accès complet"),
        Access::ReadOnly => "Read-only",
    }
}

/// How a device comes in, when that is not a browser on the machine's own page.
fn client_label(client: ClientKind) -> Option<&'static str> {
    match client {
        ClientKind::Browser | ClientKind::Unknown => None,
        ClientKind::App => Some(t!("App", "Application")),
        ClientKind::ConnectBrowser => Some(t!("Browser through Connect", "Navigateur via Connect")),
    }
}

/// The devices that were approved from this one, directly or through each other.
fn by_device(all: &[Device], device: &Device) -> Vec<Device> {
    approved_by(all, &[device]).into_iter().cloned().collect()
}

/// Losing the only device that can approve another means going to the machine itself.
fn only_one_can_approve(all: &[Device]) -> bool {
    all.iter().filter(|d| d.access == Access::Full).count() == 1
}

/// Paired devices and new pairing links. Data: `DevicesList`, `DevicesStatus`, `PairingCreate`, `ServerAddresses`.
#[component]
pub fn Devices() -> impl IntoView {
    let app = use_app();
    if !untrack(|| app.shell.full_access()) {
        return view! {
            <ThisServer/>
            <p class="settings-empty">
                {t!("A read-only device cannot list or pair devices. Use a device with full access.", "Un appareil en lecture seule ne peut pas lister ni appairer des appareils. Utilisez un appareil avec accès complet.")}
            </p>
        }
        .into_any();
    }
    let devices = RwSignal::new(Load::<Vec<Device>>::Loading);
    let statuses = RwSignal::new(Statuses::new());
    let linked = RwSignal::new(false);
    // Only the newest request may fill the list: an older one may answer late.
    let latest = StoredValue::new(0u32);
    let load = move || {
        let ticket = latest.get_value() + 1;
        latest.set_value(ticket);
        let reply = app.net.call(DevicesList {});
        let status = app.net.call(DevicesStatus {});
        let connect = app.net.call(ConnectStatusGet {});
        spawn_local(async move {
            let connect = connect.await.unwrap_or_default();
            let _ = linked.try_set(connect.link.is_some());
        });
        spawn_local(async move {
            let result = match reply.await {
                Ok(list) => Load::Ready(list),
                Err(error) => Load::Failed(error.message),
            };
            // The kind and the connection are a bonus: the list stands without them.
            let known = status.await.unwrap_or_default();
            if latest.try_get_value() == Some(ticket) {
                let _ = devices.try_set(result);
                let _ = statuses.try_set(known.into_iter().map(|s| (s.id.clone(), s)).collect());
            }
        });
    };
    load();
    let revoke = move |ids: Vec<DeviceId>, done: &'static str| {
        spawn_local(async move {
            let mut failed = None;
            for id in ids {
                if let Err(error) = app.net.call(DeviceRevoke { id }).await {
                    failed = Some(error.message);
                }
            }
            match failed {
                None => app.ui.toasts.info(done),
                Some(message) => app.ui.toasts.error(message),
            }
            load();
        });
    };
    let revoke_one = move |device: Device| {
        let mut text = if device.current {
            t!("This is the device you are using. It is signed out at once and needs a new pairing link to come back.", "C’est l’appareil que vous utilisez. Il est déconnecté immédiatement et aura besoin d’un nouveau lien d’appairage pour revenir.")
        } else {
            t!("It is signed out at once and needs a new pairing link to come back.", "Il est déconnecté immédiatement et aura besoin d’un nouveau lien d’appairage pour revenir.")
        }
        .to_owned();
        let approved = devices.with_untracked(|devices| match devices {
            Load::Ready(all) => by_device(all, &device),
            _ => Vec::new(),
        });
        let alone = vec![device.id.clone()];
        let mut choices = vec![Choice::danger(
            t!("Revoke device", "Révoquer l’appareil"),
            move || {
                revoke(alone.clone(), t!("Device revoked", "Appareil révoqué"));
            },
        )];
        if !approved.is_empty() {
            let names: Vec<_> = approved.iter().map(|d| d.name.as_str()).collect();
            text.push_str(&t!(
                format!(
                    " Devices that were approved from it can still connect: {}.",
                    names.join(", ")
                ),
                format!(
                    " Les appareils approuvés depuis celui-ci peuvent toujours se connecter : {}.",
                    names.join(", ")
                )
            ));
            let mut all = approved;
            all.push(device.clone());
            // The device of this page last: it can do nothing more afterwards.
            all.sort_by_key(|device| device.current);
            let ids: Vec<DeviceId> = all.into_iter().map(|device| device.id).collect();
            choices.push(Choice::quiet_danger(
                t!("Revoke them too", "Les révoquer aussi"),
                move || {
                    revoke(ids.clone(), t!("Devices revoked", "Appareils révoqués"));
                },
            ));
        }
        let title = format!("Revoke {}?", device.name);
        app.ui.ask(Question::new(title, text), choices);
    };
    let revoke_others = move |_| {
        let others: Vec<DeviceId> = match devices.get_untracked() {
            Load::Ready(list) => list
                .into_iter()
                .filter(|device| !device.current)
                .map(|device| device.id)
                .collect(),
            _ => Vec::new(),
        };
        let count = others.len();
        app.ui.ask(
            Question::new(
                if one(count) {
                    t!(
                        format!("Revoke {count} other device?"),
                        format!("Révoquer {count} autre appareil ?")
                    )
                } else {
                    t!(
                        format!("Revoke {count} other devices?"),
                        format!("Révoquer {count} autres appareils ?")
                    )
                },
                t!(
                    "They are signed out at once and need a new pairing link to come back. This device stays signed in.",
                    "Ils sont déconnectés immédiatement et auront besoin d’un nouveau lien d’association. Cet appareil reste connecté."
                ),
            ),
            vec![Choice::danger(t!("Revoke others", "Révoquer les autres"), move || {
                revoke(others.clone(), t!("Other devices revoked", "Autres appareils révoqués"));
            })],
        );
    };
    let has_others = Signal::derive(
        move || matches!(devices.get(), Load::Ready(list) if list.iter().any(|device| !device.current)),
    );
    view! {
        <ThisServer/>
        <Block
            title={t!("Authorized devices", "Appareils autorisés")}
            description={t!("Devices that were paired with this server, and what each may do.", "Les appareils appairés avec ce serveur, et ce que chacun peut faire.")}
            actions=move || view! {
                <Button kind=Kind::Ghost size=Size::Xs on:click=move |_| load()>
                    <Glyph icon=Icon::RefreshCw/>
                    {t!("Refresh", "Actualiser")}
                </Button>
                <Show when=move || has_others.get()>
                    <Button kind=Kind::DestructiveOutline size=Size::Xs on:click=revoke_others>
                        {t!("Revoke others", "Révoquer les autres")}
                    </Button>
                </Show>
            }
        >
            {move || match devices.get() {
                Load::Loading => view! { <p class="srow-plain" role="status">{t!("Loading devices", "Chargement des appareils")}</p> }.into_any(),
                Load::Failed(message) => view! {
                    <div class="srow-plain">
                        <p class="form-error" role="alert">{message}</p>
                        <Button on:click=move |_| load()>{t!("Try again", "Réessayer")}</Button>
                    </div>
                }.into_any(),
                Load::Ready(list) if list.is_empty() => {
                    view! { <p class="srow-plain">{t!("No pairing links or client sessions.", "Aucun lien d’appairage ni session cliente.")}</p> }.into_any()
                }
                Load::Ready(list) => {
                    let alone = only_one_can_approve(&list);
                    view! {
                        {move || (alone && linked.get()).then(|| view! {
                            <p class="srow-plain note">
                                {t!("Only one device has full access. Pair a second one, or losing it means going to this machine to let another in.", "Un seul appareil a l’accès complet. Appairez-en un second : sans cela, sa perte obligerait à passer par cette machine pour en autoriser un autre.")}
                            </p>
                        })}
                        {list
                            .into_iter()
                            .map(|device| view! { <DeviceRow device statuses revoke=revoke_one/> })
                            .collect_view()}
                    }
                    .into_any()
                }
            }}
        </Block>
        <Block title={t!("Pair a phone or another computer", "Appairer un téléphone ou un autre ordinateur")}>
            <Pair on_paired=load/>
        </Block>
    }
    .into_any()
}

/// The server this page talks to.
#[component]
fn ThisServer() -> impl IntoView {
    let app = use_app();
    let server = Memo::new(move |_| app.shell.server.get());
    view! {
        <Block title={t!("This server", "Ce serveur")}>
            <div class="srow-plain server-row">
                <Glyph icon=Icon::Server/>
                <div>
                    <p class="device-name" dir="auto">
                        {move || server.get().map(|server| server.name).unwrap_or_default()}
                    </p>
                    <p class="note">
                        {move || server.get().map(|server| t!(format!("Version {}", server.version), format!("Version {}", server.version)))}
                        " · "
                        <span class="mono">{move || app.address()}</span>
                    </p>
                </div>
            </div>
        </Block>
    }
}

#[component]
fn DeviceRow(
    device: Device,
    statuses: RwSignal<Statuses>,
    revoke: impl Fn(Device) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let app = use_app();
    let current = device.current;
    let name = device.name.clone();
    let id = device.id.clone();
    let status = Memo::new(move |_| statuses.with(|all| all.get(&id).cloned()));
    let fallback_kind = DeviceKind::from_name(&device.name);
    let kind = move || {
        let kind = status.get().map_or(fallback_kind, |s| s.kind);
        kind_label(kind)
    };
    let connected = move || status.with(|s| s.as_ref().is_some_and(|s| s.connected));
    let seen = device.last_seen_at;
    let created = device.created_at;
    let access = access_label(device.access);
    let client = client_label(device.client);
    let words = Words::Text {
        title: Signal::stored(name.clone()),
        hint: Signal::stored(String::new()),
    };
    let revoke_device = device.clone();
    let line = move || {
        view! {
            {kind} " · " {client.map(|client| format!("{client} · "))} {access}
            {current.then(|| view! { " · " <Badge kind=BadgeKind::Outline small=true>{t!("This device", "Cet appareil")}</Badge> })}
            " · paired " {move || full_date(created, app.prefs.with(|p| p.time_format))}
            " · "
            {move || if connected() {
                view! { <span class="connected">{t!("Connected now", "Connecté")}</span> }.into_any()
            } else {
                view! { {t!("last connected ", "dernière connexion ")} <AgoLong at=seen/> }.into_any()
            }}
        }
    };
    view! {
        <Row words note=line>
            <div class="device-control">
                <Button
                    kind=Kind::DestructiveOutline size=Size::Xs
                    attr:aria-label={t!(format!("Revoke {name}"), format!("Révoquer {name}"))}
                    on:click=move |_| revoke(revoke_device.clone())
                >
                    {t!("Revoke", "Révoquer")}
                </Button>
            </div>
        </Row>
    }
}

#[component]
fn Pair(#[prop(into)] on_paired: Callback<()>) -> impl IntoView {
    let app = use_app();
    let addresses = RwSignal::new(Load::<Vec<String>>::Loading);
    let address = RwSignal::new(String::new());
    let through = RwSignal::new(None::<String>);
    let read_only = RwSignal::new(false);
    let creating = RwSignal::new(false);
    let pairing = RwSignal::new(None::<Pairing>);
    let problem = RwSignal::new(None::<String>);
    let reply = app.net.call(ServerAddresses {});
    let status = app.net.call(ConnectStatusGet {});
    // The page of the machine at its Connect server is not an address of the machine.
    let remote = remote::get().is_some();
    let page = (!remote).then(|| untrack(|| app.address()));
    spawn_local(async move {
        match reply.await {
            Ok(listed) => {
                let mut all = address_choices(listed, &page.unwrap_or_default());
                // An older server does not know Connect, and the list stands without it.
                let connect = status.await.ok().and_then(through_connect);
                let first = match &connect {
                    Some(url) if remote => Some(url),
                    _ => default_address(&all).or(connect.as_ref()),
                };
                if let Some(first) = first {
                    let _ = address.try_set(first.clone());
                }
                all.extend(connect.clone());
                let _ = through.try_set(connect);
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
    let read_only_row = Words::Text {
        title: Signal::stored(t!("Permissions", "Autorisations").to_owned()),
        hint: Signal::stored(t!("Limit what the paired device can do. Read-only can follow every thread but cannot change anything or open a terminal.", "Limitez ce que peut faire l’appareil appairé. En lecture seule, il suit tous les fils mais ne peut rien changer ni ouvrir de terminal.").to_owned()),
    };
    let address_row = Words::Text {
        title: Signal::stored(t!("Reach this machine via", "Joindre cette machine via").to_owned()),
        hint: Signal::stored(
            t!(
                "The address the new device will open.",
                "L’adresse que le nouvel appareil ouvrira."
            )
            .to_owned(),
        ),
    };
    view! {
        {move || match addresses.get() {
            Load::Loading => view! { <p class="srow-plain" role="status">{t!("Looking for addresses", "Recherche d’adresses")}</p> }.into_any(),
            Load::Failed(message) => view! { <p class="srow-plain form-error" role="alert">{message}</p> }.into_any(),
            Load::Ready(list) => {
                let options: Vec<SelectOption> = list
                    .iter()
                    .map(|a| {
                        let mut option = SelectOption::new(a.clone(), a.clone());
                        if is_local_only(a) {
                            option.hint = t!("Only this computer can use it", "Seul cet ordinateur peut l’utiliser").into();
                        } else if through.get_untracked().as_ref() == Some(a) {
                            option.hint = t!("Through Connect, from anywhere", "Via Connect, de n’importe où").into();
                        }
                        option
                    })
                    .collect();
                let address_row = address_row.clone();
                let read_only_row = read_only_row.clone();
                view! {
                    <Row words=address_row>
                        <Select options=options value=address on_change=move |a: String| address.set(a) label={t!("Address", "Adresse")} size=Size::Sm/>
                    </Row>
                    {move || if address.with(|a| is_local_only(a)) {
                        view! {
                            <div class="srow-plain pairing-local">
                                <p>{t!("This address only works on this computer, so no phone can open it: use Connect, or start RustyCrew on a network address.", "Cette adresse ne fonctionne que sur cet ordinateur, aucun téléphone ne peut donc l’ouvrir : utilisez Connect, ou démarrez RustyCrew sur une adresse réseau.")}</p>
                                <Button kind=Kind::Primary size=Size::Sm on:click=move |_| show_connect()>{t!("Use Connect", "Utiliser Connect")}</Button>
                            </div>
                        }.into_any()
                    } else {
                        let read_only_row = read_only_row.clone();
                        view! {
                    <Row words=read_only_row>
                        <Segmented
                            label={t!("Permissions", "Autorisations")} options=vec![(false, t!("Full access", "Accès complet")), (true, t!("Read only", "Lecture seule"))]
                            value=read_only on_change=move |on| read_only.set(on)
                        />
                    </Row>
                    <div class="srow-plain">
                        <Button
                            kind=Kind::Primary busy=creating on:click=create
                            disabled=Signal::derive(move || address.with(String::is_empty))
                        >
                            {t!("Create link", "Créer le lien")}
                        </Button>
                    </div>
                        }.into_any()
                    }}
                }.into_any()
            }
        }}
        {move || problem.get().map(|text| view! { <p class="srow-plain form-error" role="alert">{text}</p> })}
        {move || pairing.get().map(|made| view! { <div class="srow-plain"><PairingCard made/></div> })}
    }
}

/// Brings the Connect block of this page into view, and its field to the keyboard.
fn show_connect() {
    let Some(block) = document().get_element_by_id(super::connect::BLOCK_ID) else {
        return;
    };
    block.scroll_into_view();
    if let Ok(Some(field)) = block.query_selector("input, button")
        && let Ok(field) = field.dyn_into::<web_sys::HtmlElement>()
    {
        let _ = field.focus();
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
                    <svg viewBox=view_box role="img" aria-label={t!("QR code of the pairing link", "QR code du lien d’appairage")} shape-rendering="crispEdges">
                        <path d=path/>
                    </svg>
                </div>
            })}
            <div class="pairing-text">
                <p role="status" aria-live="off">
                    {move || match left.get() {
                        Some(text) => t!(format!("Works once, for {text} more."), format!("Utilisable une fois, encore {text}.")),
                        None => t!("This link expired. Create a new one.", "Ce lien a expiré. Créez-en un nouveau.").to_owned(),
                    }}
                </p>
                <p class="note">{t!("Scan the code with the camera of the other device, or open the link there.", "Scannez le code avec l’appareil photo de l’autre appareil, ou ouvrez-y le lien.")}</p>
                <p class="mono pairing-url">{url}</p>
                <Button
                    icon=Icon::Copy
                    disabled=Signal::derive(move || left.get().is_none())
                    on:click=move |_| copy(app, to_copy.clone(), t!("Link", "Lien"))
                >
                    {t!("Copy link", "Copier le lien")}
                </Button>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::ConnectLink;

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
    fn the_default_address_is_one_a_phone_can_use() {
        let list = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let both = list(&["http://127.0.0.1:4577", "http://192.168.1.4:4577"]);
        assert_eq!(default_address(&both).unwrap(), "http://192.168.1.4:4577");
        let local = list(&["http://127.0.0.1:4577"]);
        assert_eq!(default_address(&local).unwrap(), "http://127.0.0.1:4577");
        assert!(default_address(&[]).is_none());
    }

    #[test]
    fn connect_is_offered_while_browsers_may_come_through_it() {
        let link = |state| ConnectLink {
            url: "https://c.example".into(),
            account: "ada".into(),
            state,
            problem: None,
        };
        let of = |state, browsers| {
            through_connect(ConnectStatus {
                link: Some(link(state)),
                request: None,
                browsers,
            })
        };
        let url = Some("https://c.example".to_owned());
        assert_eq!(of(ConnectState::Offline, BrowserRule::Watch), url);
        assert_eq!(of(ConnectState::Online, BrowserRule::Off), None);
        assert_eq!(of(ConnectState::Removed, BrowserRule::Full), None);
        assert_eq!(through_connect(ConnectStatus::default()), None);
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
