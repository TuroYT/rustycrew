//! The legal pages of a server: who runs it, what it stores and the terms of use. In French,
//! and only when the owner has said who runs it. What they say of the data is what the code of
//! `crates/connect` does: change both together.

use super::page::Page;
use super::use_connect;
use crate::connection::Standalone;
use leptos::prelude::*;
use rustycrew_connect_api::Legal;

/// Links to the three pages, when the server has them. They open beside the form that is
/// being filled in.
#[component]
pub fn LegalLinks() -> impl IntoView {
    let public = use_connect().public;
    let shown = Memo::new(move |_| public.with(|public| public.legal.is_some()));
    view! {
        <Show when=move || shown.get()>
            <nav class="legal-links" aria-label="Informations légales" lang="fr">
                {[Page::Notice, Page::Privacy, Page::Terms].map(|page| view! {
                    <a href=page.path() target="_blank" rel="noopener">{page.title()}</a>
                })}
            </nav>
        </Show>
    }
}

#[component]
pub fn LegalPage(page: Page) -> impl IntoView {
    let public = use_connect().public;
    let legal = Memo::new(move |_| public.with(|public| public.legal.clone()));
    view! {
        <Standalone title=page.title().to_owned()>
            <article class="legal" lang="fr">
                {move || match legal.get() {
                    None => view! {
                        <p>"Le responsable de ce serveur n'a pas publié d'informations légales."</p>
                    }.into_any(),
                    Some(legal) => match page {
                        Page::Privacy => view! { <Privacy legal/> }.into_any(),
                        Page::Terms => view! { <Terms legal/> }.into_any(),
                        _ => view! { <Notice legal/> }.into_any(),
                    },
                }}
                <p><a class="connect-link" href="/">"Retour"</a></p>
            </article>
        </Standalone>
    }
}

/// Text of the owner, shown as text and with its line breaks.
fn written(text: &str) -> impl IntoView + use<> {
    let text = if text.is_empty() {
        "Non renseigné.".to_owned()
    } else {
        text.to_owned()
    };
    view! { <p class="legal-written">{text}</p> }
}

#[component]
fn Notice(legal: Legal) -> impl IntoView {
    view! {
        <h2>"Éditeur du service"</h2>
        {written(&legal.publisher)}
        <h2>"Contact"</h2>
        {written(&legal.contact)}
        <h2>"Hébergeur"</h2>
        {written(&legal.host)}
        <h2>"Logiciel"</h2>
        <p>"Ce service fonctionne avec RustyCrew Connect, un logiciel libre."</p>
    }
}

fn logs_kept(days: Option<u32>) -> String {
    match days {
        Some(1) => "Ils sont conservés 1 jour.".to_owned(),
        Some(days) => format!("Ils sont conservés {days} jours."),
        None => "Leur durée de conservation dépend de l'hébergement du serveur ; le logiciel \
                 ne les enregistre pas lui-même dans un fichier."
            .to_owned(),
    }
}

#[component]
fn Privacy(legal: Legal) -> impl IntoView {
    view! {
        <p>"Cette page décrit les données que ce serveur enregistre, pourquoi et combien de temps."</p>

        <h2>"Responsable du traitement"</h2>
        {written(&legal.publisher)}
        {written(&legal.contact)}

        <h2>"Ce que le serveur enregistre"</h2>
        <ul>
            <li>"Votre compte : le nom choisi, une empreinte du mot de passe (Argon2id, le mot de passe lui-même n'est pas gardé), la date de création, la date de dernière utilisation et, le cas échéant, la désactivation. Gardé jusqu'à la suppression du compte."</li>
            <li>"Vos machines : leur nom, la version de RustyCrew, leur clé publique, une empreinte de leur jeton, la date d'ajout et de dernière connexion. Gardé jusqu'au retrait de la machine ou à la suppression du compte."</li>
            <li>"Vos sessions : une empreinte du jeton, le nom du navigateur (par exemple « Firefox on Linux ») et les dates. Une session est effacée après 30 jours sans utilisation. Un compte en garde 20 au plus."</li>
            <li>"Les navigateurs déjà utilisés : une empreinte d'un jeton aléatoire et la date, pendant 180 jours."</li>
            <li>"Les jours où le compte a servi, pendant 30 jours, pour compter les comptes actifs."</li>
            <li>"Les liens d'invitation et de nouveau mot de passe : une empreinte de leur code, jusqu'à leur utilisation ou leur expiration (24 heures ou 1 heure)."</li>
        </ul>
        <p>"Ce qui a expiré (sessions, navigateurs, liens, jours d'activité) est effacé par un ménage qui passe toutes les heures. Un compte ne s'efface pas tout seul. Aucune adresse e-mail n'est demandée."</p>

        <h2>"Ce qui ne reste qu'en mémoire"</h2>
        <p>"Une demande d'ajout de machine (nom, système, version et adresse IP) disparaît au bout de 20 minutes au plus. Les compteurs qui freinent les essais de mot de passe et les créations de comptes (par adresse IP et par nom) sont perdus au redémarrage du serveur."</p>

        <h2>"Le contenu de votre travail"</h2>
        <p>"Ce qui passe entre votre navigateur et vos machines est chiffré de bout en bout. Le serveur le transmet sans pouvoir le lire et ne l'enregistre pas. Il fournit cependant la page web elle-même : la personne qui contrôle le serveur pourrait la modifier."</p>

        <h2>"Journaux"</h2>
        <p>"Les journaux du serveur notent les connexions, les refus, les ajouts de machines et les créations et suppressions de comptes, avec l'adresse IP et le nom du compte. Le serveur mandataire placé devant lui peut aussi noter les requêtes (adresse IP, page demandée, navigateur). "{logs_kept(legal.log_days)}</p>

        <h2>"Pourquoi ces données"</h2>
        <p>"Le compte, les machines et les sessions servent à fournir le service que vous demandez (exécution du contrat). Les journaux, les compteurs et les jours d'activité servent à protéger le service et à savoir s'il est utilisé (intérêt légitime)."</p>

        <h2>"Qui y a accès"</h2>
        <p>"La personne qui administre le serveur, et son hébergeur. Les autres membres ne voient rien de vous. Les données ne sont ni vendues ni transmises à des tiers. La page ne charge aucun script, police, traceur ou outil de mesure venant d'un autre site."</p>

        <h2>"Cookies et stockage du navigateur"</h2>
        <ul>
            <li>"__Host-rustycrew_connect : vous garde connecté, 30 jours après la dernière visite."</li>
            <li>"__Host-rustycrew_browser : reconnaît un navigateur déjà utilisé, pour que les essais d'une autre personne sur votre nom ne vous bloquent pas, 180 jours."</li>
        </ul>
        <p>"Ces deux cookies sont nécessaires au service, il n'y a donc pas de bandeau de consentement. Les clés qui ouvrent vos machines, vos réglages d'affichage et vos brouillons restent dans le stockage de votre navigateur ; « Sign out and forget » les efface."</p>

        <h2>"Supprimer votre compte"</h2>
        <p>"Connectez-vous, ouvrez Settings, puis « Delete my account ». Le compte, ses machines, ses sessions et son activité sont effacés tout de suite de la base. Les journaux et les sauvegardes faites avant la suppression les contiennent encore tant qu'ils sont conservés. Si votre compte est désactivé, écrivez au contact ci-dessus."</p>

        <h2>"Vos droits"</h2>
        <p>"Vous pouvez demander l'accès à vos données, leur correction, leur effacement, leur portabilité ou la limitation de leur traitement, et vous opposer à un traitement, en écrivant au contact ci-dessus. Vous pouvez aussi saisir la CNIL (cnil.fr)."</p>
    }
}

#[component]
fn Terms(legal: Legal) -> impl IntoView {
    view! {
        <p>"Ce serveur relaie la connexion entre vos appareils et vos machines RustyCrew. En créant un compte ou en l'utilisant, vous acceptez ces conditions."</p>
        <h2>"Usage accepté"</h2>
        <ul>
            <li>"N'ajoutez que des machines qui sont à vous ou que vous avez le droit d'utiliser."</li>
            <li>"N'utilisez pas le service pour une activité illégale."</li>
            <li>"N'essayez pas d'accéder au compte ou aux machines d'une autre personne, ni de gêner le serveur."</li>
            <li>"Ne créez pas de comptes en série et ne vous servez pas du relais pour autre chose que RustyCrew."</li>
        </ul>
        <h2>"Votre compte"</h2>
        <p>"Gardez votre mot de passe pour vous. Ce qui est fait sur vos machines avec votre compte et vos appareils approuvés est de votre responsabilité."</p>
        <h2>"Pas de garantie"</h2>
        <p>"Le service est fourni tel quel. Il peut être lent, interrompu ou arrêté, sans engagement de disponibilité. Gardez vos données importantes sur vos machines et sauvegardées."</p>
        <h2>"Désactivation"</h2>
        <p>"Le responsable peut désactiver un compte qui ne respecte pas ces conditions ou qui met le service en danger. Vous pouvez supprimer votre compte à tout moment."</p>
        <h2>"Contact"</h2>
        {written(&legal.contact)}
    }
}
