//! Settings: leaves nothing of the account on this browser.

use super::page::Page;
use super::settings::words;
use super::{api, use_connect};
use crate::app::use_app;
use crate::prefs::storage;
use crate::remote::vault;
use crate::settings::controls::{Block, Row};
use crate::ui::{Button, Choice, Kind, Question, Size};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;

#[component]
pub fn ForgetBrowser() -> impl IntoView {
    let app = use_app();
    let connect = use_connect();
    let busy = RwSignal::new(false);
    let forget = move || {
        busy.set(true);
        spawn_local(async move {
            storage::forget_machines();
            let kept = vault::forget_all().await;
            let left = api::sign_out().await;
            if let Err(problem) = kept {
                app.ui.toasts.error(problem);
            }
            match left {
                Ok(()) => {
                    connect.go(Page::Machines);
                    connect.load();
                }
                Err(problem) => app.ui.toasts.error(connect.explain(problem)),
            }
            let _ = busy.try_set(false);
        });
    };
    let ask = move |_| {
        app.ui.ask(
            Question::new(
                t!("Sign out and forget this browser?", "Se déconnecter et oublier ce navigateur ?"),
                t!("Its keys and unsent drafts are deleted. Each machine then has to approve it again. The machines still list it among their devices until you revoke it there.", "Ses clés et ses brouillons non envoyés sont supprimés. Chaque machine devra ensuite l’autoriser à nouveau. Les machines le gardent dans leurs appareils tant que vous ne le révoquez pas là-bas."),
            ),
            vec![Choice::danger(t!("Sign out and forget", "Se déconnecter et oublier"), forget)],
        );
    };
    view! {
        <Block title={t!("This browser", "Ce navigateur")}>
            <Row words=words(t!("Forget this browser", "Oublier ce navigateur"), t!("For a computer that is not yours. Signing out alone keeps the keys that open your machines, for the next time you sign in.", "Pour un ordinateur qui n’est pas le vôtre. Une simple déconnexion garde les clés qui ouvrent vos machines, pour la prochaine connexion."))>
                <Button kind=Kind::DestructiveOutline size=Size::Sm busy on:click=ask>{t!("Sign out and forget", "Se déconnecter et oublier")}</Button>
            </Row>
        </Block>
    }
}
