//! Settings: the Connect server by which this machine is reached from anywhere.

use super::controls::{Block, Row};
use super::devices::{countdown, qr_path};
use super::index;
use crate::app::use_app;
use crate::clock;
use crate::ui::{
    Badge, BadgeKind, Button, Choice, Glyph, Icon, Kind, Question, Segmented, Size, Spinner, copy,
};
use gloo_timers::future::sleep;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{
    ConnectAnswer, ConnectBrowsers, ConnectStart, ConnectStatusGet, ConnectUnlink,
};
use rustycrew_proto::{
    Access, BrowserRule, ConnectLink, ConnectRequest, ConnectState, ConnectStatus, ConnectStep,
    Millis, RpcError,
};
use std::time::Duration;

/// The block, for the parts of the page that send people to it.
pub const BLOCK_ID: &str = "connect-block";
/// What the address field starts with. Nothing is sent to it until the button is pressed, and
/// any other server can be typed instead.
const DEFAULT_SERVER: &str = "rusty.sheephost.fr";
/// Margin around the code that scanners need, in modules.
const QUIET_ZONE: usize = 4;
/// While something is about to happen, and otherwise.
const OFTEN: Duration = Duration::from_secs(1);
const SELDOM: Duration = Duration::from_secs(5);

/// What the block shows.
#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Loading,
    Failed(String),
    Unlinked,
    Linked(ConnectLink),
    Request(ConnectRequest),
}

fn stage(status: Option<Result<ConnectStatus, String>>) -> Stage {
    match status {
        None => Stage::Loading,
        Some(Err(message)) => Stage::Failed(message),
        Some(Ok(status)) => match (status.request, status.link) {
            (Some(request), _) => Stage::Request(request),
            (None, Some(link)) => Stage::Linked(link),
            (None, None) => Stage::Unlinked,
        },
    }
}

fn pause(stage: &Stage) -> Duration {
    match stage {
        Stage::Request(request) if !matches!(request.step, ConnectStep::Ended { .. }) => OFTEN,
        Stage::Linked(link) if link.state == ConnectState::Connecting => OFTEN,
        _ => SELDOM,
    }
}

/// What the parts of the block act on.
#[derive(Clone, Copy)]
struct Control {
    app: crate::app::App,
    status: RwSignal<Option<Result<ConnectStatus, String>>>,
    /// Counts what was asked for here. An answer to an older question is out of date.
    turn: StoredValue<u32>,
    busy: RwSignal<bool>,
    problem: RwSignal<Option<String>>,
    /// The link was made while this page was open.
    fresh: RwSignal<bool>,
}

impl Control {
    fn new() -> Self {
        Self {
            app: use_app(),
            status: RwSignal::new(None),
            turn: StoredValue::new(0),
            busy: RwSignal::new(false),
            problem: RwSignal::new(None),
            fresh: RwSignal::new(false),
        }
    }

    /// Reads the state for as long as the page is open.
    fn follow(self) {
        spawn_local(async move {
            while let Some(turn) = self.turn.try_get_value() {
                let answer = self.app.net.call(ConnectStatusGet {}).await;
                if self.turn.try_get_value() == Some(turn) && !self.is_busy() {
                    self.show(answer);
                }
                let Some(stage) = self.status.try_with_untracked(|now| stage(now.clone())) else {
                    return;
                };
                sleep(pause(&stage)).await;
            }
        });
    }

    fn is_busy(self) -> bool {
        self.busy.try_get_untracked().unwrap_or_default()
    }

    fn show(self, answer: Result<ConnectStatus, RpcError>) {
        let _ = self
            .status
            .try_set(Some(answer.map_err(|error| error.message)));
    }

    /// Runs one action at a time.
    fn run(self, action: impl Future<Output = Result<ConnectStatus, RpcError>> + 'static) {
        if self.is_busy() {
            return;
        }
        self.busy.set(true);
        self.problem.set(None);
        spawn_local(async move {
            let result = action.await;
            let _ = self.turn.try_update_value(|turn| *turn += 1);
            match result {
                Ok(status) => self.show(Ok(status)),
                Err(error) => {
                    let _ = self.problem.try_set(Some(error.message));
                }
            }
            let _ = self.busy.try_set(false);
        });
    }

    fn start(self, url: String) {
        self.fresh.set(false);
        self.run(self.app.net.call(ConnectStart { url }));
    }

    fn answer(self, code: String, accept: bool) {
        self.fresh.set(accept);
        self.run(self.app.net.call(ConnectAnswer { code, accept }));
    }

    fn rule(self) -> Option<BrowserRule> {
        self.status
            .try_with_untracked(|status| Some(status.as_ref()?.as_ref().ok()?.browsers))
            .flatten()
    }

    fn limit(self, rule: BrowserRule) {
        let net = self.app.net;
        self.run(async move {
            let changed = net.call(ConnectBrowsers { rule }).await;
            let Err(error) = changed else {
                return changed;
            };
            // A page that comes through Connect is cut off by its own change, before the answer.
            match net.call(ConnectStatusGet {}).await {
                Ok(status) if status.browsers == rule => Ok(status),
                _ => Err(error),
            }
        });
    }

    fn unlink(self) {
        let app = self.app;
        self.run(async move {
            let gone = app.net.call(ConnectUnlink {}).await?;
            if let Some(gone) = gone.filter(|gone| !gone.told) {
                app.ui.toasts.info(t!(format!(
                    "Unlinked. {} could not be told: remove the machine from its list there.",
                    gone.url
                ), format!(
                    "Dissocié. {} n’a pas pu être prévenu : retirez la machine de sa liste là-bas.",
                    gone.url
                )));
            }
            app.net.call(ConnectStatusGet {}).await
        });
    }
}

/// Links this machine and shows how it stands. Data: `ConnectStatusGet`, `ConnectStart`,
/// `ConnectAnswer`, `ConnectUnlink`.
#[component]
pub fn Connect() -> impl IntoView {
    let control = Control::new();
    control.follow();
    let stage = Memo::new(move |_| stage(control.status.get()));
    let rule = Memo::new(move |_| {
        let known = |status: &Option<Result<ConnectStatus, String>>| {
            Some(status.as_ref()?.as_ref().ok()?.browsers)
        };
        control.status.with(known)
    });
    // Kept here, so that an answer of the server does not empty the field.
    let url = RwSignal::new(DEFAULT_SERVER.to_owned());
    view! {
        <div id=BLOCK_ID>
        <Block
            title={t!("Connect", "Connect")}
            description={t!("Reach this machine from your phone, anywhere, through a Connect server: the one below or your own. What you do stays encrypted between your devices and this machine.", "Accédez à cette machine depuis votre téléphone, n’importe où, via un serveur Connect : celui ci-dessous ou le vôtre. Ce que vous faites reste chiffré entre vos appareils et cette machine.")}
        >
            {move || match stage.get() {
                Stage::Loading => view! { <p class="srow-plain" role="status">{t!("Loading", "Chargement")}</p> }.into_any(),
                Stage::Failed(message) => view! {
                    <p class="srow-plain" role="alert"><span class="form-error">{message}</span></p>
                }.into_any(),
                Stage::Unlinked => view! { <Unlinked control url/> }.into_any(),
                Stage::Linked(link) => view! { <Linked control link/> }.into_any(),
                Stage::Request(request) => view! { <Request control request/> }.into_any(),
            }}
            {move || rule.get().map(|rule| view! { <Browsers control rule/> })}
            {move || control.problem.get().map(|text| view! {
                <p class="srow-plain" role="alert"><span class="form-error">{text}</span></p>
            })}
        </Block>
        </div>
    }
}

#[component]
fn Unlinked(control: Control, url: RwSignal<String>) -> impl IntoView {
    let submit = move |event: web_sys::SubmitEvent| {
        event.prevent_default();
        let typed = url.get_untracked();
        if !typed.trim().is_empty() {
            control.start(typed);
        }
    };
    view! {
        <Row words=&index::CONNECT>
            <form class="connect-start" on:submit=submit>
                <input
                    type="text" inputmode="url" class="input input-sm" placeholder="connect.example.com"
                    aria-label={t!("Address of your Connect server", "Adresse de votre serveur Connect")} autocomplete="off"
                    autocapitalize="none" spellcheck="false" bind:value=url
                />
                <Button
                    size=Size::Sm busy=control.busy attr:r#type="submit"
                    disabled=Signal::derive(move || url.with(|url| url.trim().is_empty()))
                >
                    {t!("Show QR code", "Afficher le QR code")}
                </Button>
            </form>
        </Row>
        <p class="srow-plain note">{t!("Nothing is sent to that server until you press the button.", "Rien n’est envoyé à ce serveur tant que vous n’appuyez pas sur le bouton.")}</p>
    }
}

fn state_badge(state: ConnectState) -> (BadgeKind, &'static str) {
    match state {
        ConnectState::Online => (BadgeKind::Success, t!("Online", "En ligne")),
        ConnectState::Connecting => (BadgeKind::Secondary, t!("Connecting", "Connexion")),
        ConnectState::Offline => (BadgeKind::Warning, t!("Offline", "Hors ligne")),
        ConnectState::Removed => (BadgeKind::Error, t!("Removed", "Retirée")),
        ConnectState::Unknown => (BadgeKind::Outline, t!("Unknown", "Inconnu")),
    }
}

#[component]
fn Linked(control: Control, link: ConnectLink) -> impl IntoView {
    let ConnectLink {
        url,
        account,
        state,
        problem,
    } = link;
    let (kind, label) = state_badge(state);
    let again = (state == ConnectState::Removed).then(|| url.clone());
    let shown = url.clone();
    let note = move || {
        view! {
            <Badge kind small=true>{label}</Badge>
            " " <span class="mono">{shown.clone()}</span> {t!(" as ", " en tant que ")} <bdi>{account.clone()}</bdi>
            {problem.clone().map(|text| view! { <p>{text}</p> })}
        }
    };
    let ask = move |_| {
        control.app.ui.ask(
            Question::new(
                t!("Unlink this machine?", "Dissocier cette machine ?"),
                t!(format!("It leaves the list at {url}, and nobody can reach it there any more. Paired devices still work on your network."), format!("Elle quitte la liste de {url}, et plus personne ne peut l’y joindre. Les appareils appairés fonctionnent toujours sur votre réseau.")),
            ),
            vec![Choice::danger(t!("Unlink", "Dissocier"), move || control.unlink())],
        );
    };
    view! {
        {move || (control.fresh.get() && state != ConnectState::Removed).then(|| view! {
            <p class="srow-plain connect-success" role="status">
                <Glyph icon=Icon::Check/>
                <span>{t!("This computer is linked. You can open it from your phone now.", "Cet ordinateur est associé. Vous pouvez maintenant l’ouvrir depuis votre téléphone.")}</span>
            </p>
        })}
        <Row words=&index::CONNECT note>
            {again.map(|url| view! {
                <Button size=Size::Sm busy=control.busy on:click=move |_| control.start(url.clone())>
                    {t!("Link again", "Associer à nouveau")}
                </Button>
            })}
            <Button kind=Kind::DestructiveOutline size=Size::Sm disabled=control.busy on:click=ask>
                {t!("Unlink", "Dissocier")}
            </Button>
        </Row>
    }
}

/// What a change of the rule does at once, when it needs a question.
fn consequence(rule: BrowserRule, here: bool) -> Option<String> {
    let text = match rule {
        BrowserRule::Full => return None,
        BrowserRule::Watch => t!(
            "Browsers that are connected through Connect can then only watch.",
            "Les navigateurs connectés via Connect ne pourront alors que regarder."
        ),
        BrowserRule::Off => t!(
            "Browsers that are connected through Connect are cut off at once.",
            "Les navigateurs connectés via Connect sont coupés immédiatement."
        ),
    };
    let here = match (here, rule) {
        (false, _) => "",
        (true, BrowserRule::Off) => {
            t!(
                " So is this page: only the app, or a browser on your network, can allow it again.",
                " Cette page aussi : seuls l’application ou un navigateur de votre réseau peuvent l’autoriser à nouveau."
            )
        }
        (true, _) => {
            t!(
                " So can this page: only the app, or a browser on your network, can allow more again.",
                " Cette page aussi : seuls l’application ou un navigateur de votre réseau peuvent en autoriser davantage."
            )
        }
    };
    Some(format!("{text}{here}"))
}

#[component]
fn Browsers(control: Control, rule: BrowserRule) -> impl IntoView {
    // Back to what the machine says when the question is cancelled.
    let shown = RwSignal::new(rule);
    let change = move |rule: BrowserRule| {
        let Some(text) = consequence(rule, crate::remote::get().is_some()) else {
            return control.limit(rule);
        };
        shown.set(rule);
        // On the next frame: a control is only drawn again when its value was another one.
        request_animation_frame(move || {
            if let Some(kept) = control.rule() {
                let _ = shown.try_set(kept);
            }
        });
        let title = match rule {
            BrowserRule::Off => t!(
                "Block browsers through Connect?",
                "Bloquer les navigateurs via Connect ?"
            ),
            _ => t!(
                "Only let browsers through Connect watch?",
                "Limiter les navigateurs via Connect à l’observation ?"
            ),
        };
        let choice = Choice::danger(t!("Change", "Changer"), move || control.limit(rule));
        control.app.ui.ask(Question::new(title, text), vec![choice]);
    };
    view! {
        <Row words=&index::CONNECT_BROWSERS>
            <Segmented
                label={t!("Browsers through Connect", "Navigateurs via Connect")} disabled=control.busy value=shown on_change=change
                options=vec![
                    (BrowserRule::Full, t!("Full access", "Accès complet")),
                    (BrowserRule::Watch, t!("Watch only", "Observation seule")),
                    (BrowserRule::Off, t!("Blocked", "Bloqués")),
                ]
            />
        </Row>
    }
}

#[component]
fn Request(control: Control, request: ConnectRequest) -> impl IntoView {
    let code = request.code.clone();
    let answer = move |accept| control.answer(code.clone(), accept);
    let refuse = answer.clone();
    let give_up = move |label: &'static str| {
        let refuse = refuse.clone();
        view! {
            <Button size=Size::Sm disabled=control.busy on:click=move |_| refuse(false)>{label}</Button>
        }
    };
    let also = request.approves.map(|access| match access {
        Access::Full => t!(
            "The browser that opened the link can then use this machine as you.",
            "Le navigateur qui a ouvert le lien pourra alors utiliser cette machine en votre nom."
        ),
        Access::ReadOnly => t!(
            "The browser that opened the link can then watch this machine.",
            "Le navigateur qui a ouvert le lien pourra alors observer cette machine."
        ),
    });
    let server = request.url.clone();
    let again = move |label: &'static str| {
        let server = server.clone();
        view! {
            <Button
                kind=Kind::Primary size=Size::Sm busy=control.busy
                on:click=move |_| control.start(server.clone())
            >
                {label}
            </Button>
        }
    };
    match request.step.clone() {
        ConnectStep::Waiting | ConnectStep::Unknown => {
            let again = again.clone();
            let renew = ViewFn::from(move || again(t!("New code", "Nouveau code")));
            view! {
                <div class="srow-plain"><Invitation request renew>{give_up(t!("Cancel", "Annuler"))}</Invitation></div>
            }
        }
        .into_any(),
        ConnectStep::Asked {
            account,
            browser,
            address,
        } => view! {
            <div class="srow-plain connect-question" role="alert" node_ref=in_sight()>
                <p class="connect-title">{t!("Link this machine to account ", "Associer cette machine au compte ")}<bdi>{account}</bdi>"?"</p>
                <p>
                    {t!("Asked by ", "Demandé par ")}<bdi>{browser}</bdi>" ("<span class="mono">{address}</span>{t!(") at ", ") à ")}
                    <span class="mono">{request.url}</span>
                    {t!(". Accept only if that was you.", ". N’acceptez que si c’était vous.")}
                </p>
                {also.map(|text| view! { <p>{text}</p> })}
                <div class="connect-actions">
                    <Button
                        kind=Kind::Primary size=Size::Sm busy=control.busy
                        on:click=move |_| answer(true)
                    >
                        {t!("Link machine", "Associer la machine")}
                    </Button>
                    {give_up(t!("Refuse", "Refuser"))}
                </div>
            </div>
        }
        .into_any(),
        ConnectStep::Adding => view! {
            <p class="srow-plain connect-progress" role="status"><Spinner/>{t!("Linking this machine", "Association de la machine")}</p>
        }
        .into_any(),
        ConnectStep::Ended { message } => view! {
            <div class="srow-plain connect-question">
                <p class="form-error" role="alert">{message}</p>
                <div class="connect-actions">{again(t!("Try again", "Réessayer"))}{give_up(t!("Close", "Fermer"))}</div>
            </div>
        }
        .into_any(),
    }
}

/// An element that is brought into view when it appears: the question must not be missed.
fn in_sight() -> NodeRef<leptos::html::Div> {
    let node = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |_| {
        if let Some(element) = node.get() {
            element.scroll_into_view();
        }
    });
    node
}

/// The QR code to scan with a phone, the link, and the code to type instead.
#[component]
fn Invitation(
    request: ConnectRequest,
    /// Offered once the code has expired.
    renew: ViewFn,
    children: ChildrenFn,
) -> impl IntoView {
    let app = use_app();
    let now = RwSignal::new(clock::now());
    Effect::new(move |_| {
        let tick = move || now.set(clock::now());
        if let Ok(timer) = set_interval_with_handle(tick, Duration::from_secs(1)) {
            on_cleanup(move || timer.clear());
        }
    });
    let ConnectRequest {
        url,
        code,
        link,
        qr,
        expires_at,
        ..
    } = request;
    let expired = Memo::new(move |_| countdown(now.get(), expires_at).is_none());
    let left = Memo::new(move |_| time_left(now.get(), expires_at));
    let (path, side) = qr_path(&qr);
    let span = side + 2 * QUIET_ZONE;
    let view_box = format!("-{QUIET_ZONE} -{QUIET_ZONE} {span} {span}");
    move || {
        if expired.get() {
            return view! {
                <div class="connect-question">
                    <p class="form-error" role="alert">{t!("This code expired before it was used.", "Ce code a expiré avant d’être utilisé.")}</p>
                    <div class="connect-actions">{renew.run()}{children()}</div>
                </div>
            }
            .into_any();
        }
        let (path, view_box, link, to_copy) =
            (path.clone(), view_box.clone(), link.clone(), link.clone());
        let (code, typed_at) = (code.clone(), format!("{url}/add"));
        view! {
            <div class="pairing pairing-large">
                {(side > 0).then(|| view! {
                    <div class="qr">
                        <svg viewBox=view_box role="img" aria-label={t!("QR code of the link", "QR code du lien")} shape-rendering="crispEdges">
                            <path d=path/>
                        </svg>
                    </div>
                })}
                <div class="pairing-text">
                    <p class="connect-title">
                        {if side > 0 {
                            t!("Scan with your phone", "Scannez avec votre téléphone")
                        } else {
                            t!("No phone can open a server on this computer", "Aucun téléphone ne peut ouvrir un serveur sur cet ordinateur")
                        }}
                    </p>
                    <p>{t!("Sign in or create an account there, then press Add machine. This computer then asks you to confirm.", "Connectez-vous ou créez un compte là-bas, puis appuyez sur Add machine. Cet ordinateur vous demandera de confirmer.")}</p>
                    <p class="connect-progress" role="status"><Spinner/>{t!("Waiting for your phone", "En attente de votre téléphone")}</p>
                    <p class="mono pairing-url">{link}</p>
                    <p class="note">
                        {t!("Or type ", "Ou saisissez ")}<span class="mono">{code}</span>{t!(" at ", " sur ")}
                        <span class="mono pairing-url">{typed_at}</span>"."
                    </p>
                    <p class="note">{move || left.get()}</p>
                    <div class="connect-actions">
                        <Button size=Size::Sm icon=Icon::Copy on:click=move |_| copy(app, to_copy.clone(), t!("Link", "Lien"))>
                            {t!("Copy link", "Copier le lien")}
                        </Button>
                        {children()}
                    </div>
                </div>
            </div>
        }
        .into_any()
    }
}

fn time_left(now: Millis, expires_at: Millis) -> String {
    match countdown(now, expires_at) {
        Some(left) => t!(
            format!("Works once, for {left} more."),
            format!("Utilisable une fois, encore {left}.")
        ),
        None => t!("This link expired.", "Ce lien a expiré.").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(state: ConnectState) -> ConnectLink {
        ConnectLink {
            url: "https://c.example".into(),
            account: "ada".into(),
            state,
            problem: None,
        }
    }

    fn request(step: ConnectStep) -> ConnectRequest {
        ConnectRequest {
            url: "https://c.example".into(),
            code: "7K2M-9QXD".into(),
            link: String::new(),
            approves: None,
            qr: Vec::new(),
            expires_at: 0,
            step,
        }
    }

    #[test]
    fn a_request_is_shown_before_the_link_that_it_replaces() {
        let of = |link, request| {
            stage(Some(Ok(ConnectStatus {
                link,
                request,
                ..ConnectStatus::default()
            })))
        };
        assert_eq!(stage(None), Stage::Loading);
        assert_eq!(stage(Some(Err("x".into()))), Stage::Failed("x".into()));
        assert_eq!(of(None, None), Stage::Unlinked);
        let removed = link(ConnectState::Removed);
        assert_eq!(
            of(Some(removed.clone()), None),
            Stage::Linked(removed.clone())
        );
        let waiting = request(ConnectStep::Waiting);
        assert_eq!(
            of(Some(removed), Some(waiting.clone())),
            Stage::Request(waiting)
        );
    }

    #[test]
    fn the_state_is_read_often_only_while_it_moves() {
        assert_eq!(pause(&Stage::Request(request(ConnectStep::Waiting))), OFTEN);
        assert_eq!(pause(&Stage::Linked(link(ConnectState::Connecting))), OFTEN);
        assert_eq!(pause(&Stage::Linked(link(ConnectState::Online))), SELDOM);
        let ended = ConnectStep::Ended {
            message: String::new(),
        };
        assert_eq!(pause(&Stage::Request(request(ended))), SELDOM);
        assert_eq!(pause(&Stage::Unlinked), SELDOM);
    }

    #[test]
    fn only_a_rule_that_takes_away_needs_a_question() {
        assert_eq!(consequence(BrowserRule::Full, true), None);
        let elsewhere = consequence(BrowserRule::Off, false).unwrap();
        assert!(elsewhere.ends_with("at once."), "{elsewhere}");
        for rule in [BrowserRule::Watch, BrowserRule::Off] {
            let here = consequence(rule, true).unwrap();
            assert!(here.contains("this page"), "{here}");
        }
    }

    #[test]
    fn the_time_left_ends() {
        assert_eq!(time_left(0, 1000), "Works once, for 0:01 more.");
        assert_eq!(time_left(1000, 1000), "This link expired.");
    }
}
