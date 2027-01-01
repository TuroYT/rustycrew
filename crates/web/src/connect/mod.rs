//! The pages of a RustyCrew Connect server: setup, sign-in, machines and its settings. See
//! `docs/CONNECT.md`. Styles: `styles/connect.css`.

mod account;
mod add;
pub(crate) mod api;
mod approve;
mod entry;
mod field;
mod forget;
mod join;
mod leave;
mod legal;
pub(crate) mod list;
mod machines;
mod members;
mod owner;
mod page;
mod settings;

use crate::connection::{Late, Standalone};
use crate::ui::{Button, Kind, Size};
use api::Problem;
use leptos::prelude::*;
use leptos::task::spawn_local;
use page::Page;
use rustycrew_connect_api::{Me, PAGE_MARK, Public, State};
use rustycrew_i18n::{common, t};
use rustycrew_proto::PRODUCT;
use std::time::Duration;

/// How often a server that does not answer is asked again.
const RETRY: Duration = Duration::from_secs(5);

/// Whether a Connect server sent this page, and not a machine.
pub fn serves_this_page() -> bool {
    let tag = format!("meta[name='{PAGE_MARK}']");
    matches!(document().query_selector(&tag), Ok(Some(_)))
}

#[derive(Clone, PartialEq)]
enum Load {
    Loading,
    Failed(String),
    Ready(State),
}

/// What the pages share.
#[derive(Clone, Copy)]
struct Connect {
    state: RwSignal<Load>,
    page: RwSignal<Page>,
    /// Whether strangers may create an account, and who runs the server.
    public: RwSignal<Public>,
}

fn use_connect() -> Connect {
    expect_context::<Connect>()
}

impl Connect {
    /// Asks the server who is here, and shows what follows from it.
    fn load(self) {
        spawn_local(async move {
            // First, so that the page of a visitor is built once. An answer that fails leaves
            // what was known.
            if let Ok(public) = api::public().await
                && self
                    .public
                    .try_get_untracked()
                    .is_some_and(|now| now != public)
            {
                self.public.set(public);
            }
            let load = match api::state().await {
                Ok(state) => Load::Ready(state),
                Err(problem) => Load::Failed(problem.message),
            };
            // The same answer again must not build the page anew.
            if self
                .state
                .try_get_untracked()
                .is_some_and(|now| now != load)
            {
                self.state.set(load);
            }
        });
    }

    fn go(self, page: Page) {
        page::push(page);
        self.page.set(page);
    }

    /// The words of a problem. A session that ended also brings the sign-in page back.
    fn explain(self, problem: Problem) -> String {
        if problem.signed_out {
            self.load();
        }
        problem.message
    }
}

/// The whole page.
#[component]
pub fn Root() -> impl IntoView {
    let connect = Connect {
        state: RwSignal::new(Load::Loading),
        page: RwSignal::new(page::current()),
        public: RwSignal::new(Public::default()),
    };
    provide_context(connect);
    window_event_listener(leptos::ev::popstate, move |_| {
        connect.page.set(page::current());
    });
    connect.load();
    crate::clock::document_visible(move || connect.load());
    follow_title(connect);
    // Whoever signs in next must not find the titles of the last one.
    Effect::new(move || {
        if matches!(
            connect.state.get(),
            Load::Ready(State::SignIn | State::Setup)
        ) {
            crate::fleet::forget();
        }
    });
    // A page of the account is not built anew because the notice of a backup went away.
    let me = Memo::new(move |_| match connect.state.get() {
        Load::Ready(State::SignedIn(me)) => Some(me),
        _ => None,
    });
    let signed_in = Memo::new(move |_| me.with(Option::is_some));
    let legal = Memo::new(move |_| Some(connect.page.get()).filter(|page| page.is_legal()));
    move || {
        if let Some(page) = legal.get() {
            return view! { <legal::LegalPage page/> }.into_any();
        }
        if signed_in.get() && crate::remote::asked_for().is_some() {
            // The person was on the way to a machine.
            let _ = location().reload();
            return view! { <Loading/> }.into_any();
        }
        if signed_in.get() {
            let me = Signal::derive(move || me.get());
            return view! { <Inside me/> }.into_any();
        }
        match connect.state.get() {
            Load::Loading | Load::Ready(State::SignedIn(_)) => view! { <Loading/> }.into_any(),
            Load::Failed(message) => view! { <Down message/> }.into_any(),
            Load::Ready(State::Setup) => view! { <entry::SetUp/> }.into_any(),
            Load::Ready(State::SignIn) => view! { <Outside/> }.into_any(),
        }
    }
}

fn follow_title(connect: Connect) {
    Effect::new(move || {
        let title = match (connect.state.get(), connect.page.get()) {
            (_, page) if page.is_legal() => page.title(),
            (Load::Ready(State::SignedIn(_)), page) => page.title(),
            (Load::Ready(State::Setup), _) => t!("Set up", "Configuration"),
            (Load::Ready(State::SignIn), Page::Reset) => Page::Reset.title(),
            (Load::Ready(State::SignIn), Page::Join) => Page::Join.title(),
            (Load::Ready(State::SignIn), _) => t!("Sign in", "Connexion"),
            _ => "Connect", // not translated
        };
        document().set_title(&format!("{title} - {PRODUCT}"));
    });
}

/// For someone who is not signed in.
#[component]
fn Outside() -> impl IntoView {
    let connect = use_connect();
    move || match connect.page.get() {
        Page::Reset => view! { <entry::Reset/> }.into_any(),
        Page::Join => view! { <join::Join/> }.into_any(),
        page => view! { <entry::Door adding=page == Page::Add/> }.into_any(),
    }
}

/// For someone who is signed in.
#[component]
fn Inside(me: Signal<Option<Me>>) -> impl IntoView {
    let connect = use_connect();
    view! {
        <page::Frame>
            {move || match connect.page.get() {
                Page::Settings => view! { <settings::Settings me/> }.into_any(),
                Page::Add => view! { <add::Add/> }.into_any(),
                Page::Join => view! { <join::SignedInAlready me/> }.into_any(),
                _ => view! { <machines::Machines me/> }.into_any(),
            }}
        </page::Frame>
    }
}

#[component]
fn Loading() -> impl IntoView {
    view! { <Late>{t!("Connecting to the server", "Connexion au serveur")}</Late> }
}

/// The server cannot be reached. The page goes on by itself when it answers.
#[component]
fn Down(message: String) -> impl IntoView {
    let connect = use_connect();
    if let Ok(timer) = set_interval_with_handle(move || connect.load(), RETRY) {
        on_cleanup(move || timer.clear());
    }
    view! {
        <Standalone title={t!("Connect does not answer", "Connect ne répond pas")}>
            <p class="muted">{message}</p>
            <div class="standalone-actions">
                <Button kind=Kind::Primary size=Size::Sm on:click=move |_| connect.load()>{common::RETRY_NOW.get()}</Button>
            </div>
        </Standalone>
    }
}
